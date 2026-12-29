//! A broadcast "hello" that runs next to mDNS.
//!
//! Some networks and phones drop packets to the mDNS group (224.0.0.251) while
//! ordinary broadcast gets through, and then neither device ever sees the
//! other. Every node therefore also broadcasts a small hello, and answers one
//! directly, so a single working direction is enough for both to be listed.
//!
//! A hello is only a hint, like an mDNS record. The address is taken from the
//! packet's source, never from its contents, and the node must still answer
//! there with a descriptor signed by the id it claims.

use crate::discovery::Found;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};

/// UDP port for hellos. The same number as the default peer port, which is TCP.
pub const PORT: u16 = 7777;
const MAX_BYTES: usize = 512;
/// A few quick hellos at the start, then a steady one.
const FIRST: [Duration; 3] = [Duration::ZERO, Duration::from_secs(1), Duration::from_secs(3)];
const EVERY: Duration = Duration::from_secs(10);
/// Answer the same sender at most this often.
const ANSWER_EVERY: Duration = Duration::from_millis(900);
const MAX_SENDERS: usize = 256;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Hello {
    amp: u8,
    id: String,
    name: String,
    port: u16,
    /// Set on broadcasts. Direct answers leave it out, so they are never answered.
    #[serde(default)]
    ask: bool,
}

fn encode(id: &str, name: &str, port: u16, ask: bool) -> Vec<u8> {
    serde_json::to_vec(&Hello { amp: 1, id: id.into(), name: name.into(), port, ask }).unwrap_or_default()
}

/// Only devices on a local network count. This also keeps a stray packet from
/// making the node connect to an address on the internet.
fn local(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local() || ip.is_loopback()
}

fn read(packet: &[u8], from: SocketAddr, my_id: &str) -> Option<(Hello, Found)> {
    let IpAddr::V4(ip) = from.ip() else { return None };
    if packet.len() > MAX_BYTES || !local(ip) {
        return None;
    }
    let hello: Hello = serde_json::from_slice(packet).ok()?;
    let id_ok = hello.id.len() == 64 && hello.id.bytes().all(|b| b.is_ascii_hexdigit());
    if hello.amp != 1 || !id_ok || hello.port == 0 || hello.id == my_id {
        return None;
    }
    let found = Found {
        fullname: String::new(),
        node_id_hint: hello.id.clone(),
        name_hint: hello.name.clone(),
        addrs: vec![format!("{ip}:{}", hello.port)],
        must_verify: true,
    };
    Some((hello, found))
}

/// The broadcast address of every network this device is on now. Looked up for
/// each hello, so a new Wi-Fi network or hotspot is picked up without a restart.
pub fn broadcast_targets() -> Vec<SocketAddr> {
    let mut targets: Vec<SocketAddr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.is_oper_up() && !i.is_p2p() && !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => v4.broadcast,
            if_addrs::IfAddr::V6(_) => None,
        })
        .map(|ip| SocketAddr::from((ip, PORT)))
        .collect();
    targets.sort();
    targets.dedup();
    targets
}

pub fn bind(ip: Ipv4Addr, port: u16) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Two nodes on one machine, and a node restarted quickly, share the port.
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.set_broadcast(true)?;
    socket.bind(&SocketAddrV4::new(ip, port).into())?;
    socket.set_read_timeout(Some(Duration::from_millis(400)))?;
    Ok(socket.into())
}

/// Say hello and listen until `alive` returns false. `on_hello` runs on this thread.
pub fn start(
    socket: UdpSocket,
    my_id: &str,
    name: &str,
    port: u16,
    targets: impl Fn() -> Vec<SocketAddr> + Send + 'static,
    alive: impl Fn() -> bool + Send + 'static,
    on_hello: impl Fn(Found) + Send + 'static,
) -> std::io::Result<()> {
    let my_id = my_id.to_string();
    let ask = encode(&my_id, name, port, true);
    let answer = encode(&my_id, name, port, false);
    std::thread::Builder::new().name("amp-beacon".into()).spawn(move || {
        let started = Instant::now();
        let mut sent = 0usize;
        let mut next = started;
        let mut answered: HashMap<SocketAddr, Instant> = HashMap::new();
        // One byte over the limit, so an oversized packet is seen as oversized.
        let mut buffer = [0u8; MAX_BYTES + 1];
        while alive() {
            if Instant::now() >= next {
                for target in targets() {
                    // A network can vanish between the lookup and the send.
                    let _ = socket.send_to(&ask, target);
                }
                sent += 1;
                next = FIRST.get(sent).map_or_else(|| Instant::now() + EVERY, |after| started + *after);
            }
            let Ok((size, from)) = socket.recv_from(&mut buffer) else { continue };
            let Some((hello, found)) = read(&buffer[..size], from, &my_id) else { continue };
            if hello.ask {
                answered.retain(|_, at| at.elapsed() < ANSWER_EVERY);
                if answered.len() < MAX_SENDERS && !answered.contains_key(&from) {
                    answered.insert(from, Instant::now());
                    let _ = socket.send_to(&answer, from);
                }
            }
            on_hello(found);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    };

    fn from(ip: &str) -> SocketAddr {
        format!("{ip}:7777").parse().unwrap()
    }

    #[test]
    fn address_comes_from_the_packet_source() {
        let id = "a".repeat(64);
        let (hello, found) = read(&encode(&id, "phone", 7780, true), from("192.168.1.20"), "me").unwrap();
        assert!(hello.ask && found.must_verify);
        assert_eq!(found.addrs, vec!["192.168.1.20:7780"]);
        assert_eq!((found.node_id_hint, found.name_hint), (id, "phone".to_string()));
    }

    #[test]
    fn bad_hellos_are_ignored() {
        let id = "a".repeat(64);
        let good = encode(&id, "phone", 7777, true);
        assert!(read(&good, from("192.168.1.20"), &id).is_none(), "own hello");
        assert!(read(&good, from("8.8.8.8"), "me").is_none(), "not on a local network");
        assert!(read(&encode("abc", "x", 7777, true), from("10.0.0.2"), "me").is_none(), "short id");
        assert!(read(&encode(&"z".repeat(64), "x", 7777, true), from("10.0.0.2"), "me").is_none(), "id is not hex");
        assert!(read(&encode(&id, "x", 0, true), from("10.0.0.2"), "me").is_none(), "no port");
        assert!(read(&encode(&id, &"x".repeat(600), 7777, true), from("10.0.0.2"), "me").is_none(), "too long");
        assert!(read(b"not json", from("10.0.0.2"), "me").is_none());
    }

    /// Only one side can reach the other, as when a network drops one direction.
    #[test]
    fn one_working_direction_is_enough_for_both() {
        let (a, b) = (bind(Ipv4Addr::LOCALHOST, 0).unwrap(), bind(Ipv4Addr::LOCALHOST, 0).unwrap());
        let b_addr = b.local_addr().unwrap();
        let alive = Arc::new(AtomicBool::new(true));
        let (seen_by_a, a_found) = mpsc::channel();
        let (seen_by_b, b_found) = mpsc::channel();
        let (alive_a, alive_b) = (alive.clone(), alive.clone());
        let (id_a, id_b) = ("a".repeat(64), "b".repeat(64));
        start(a, &id_a, "a", 1001, move || vec![b_addr], move || alive_a.load(Ordering::SeqCst), move |f| drop(seen_by_a.send(f))).unwrap();
        start(b, &id_b, "b", 1002, Vec::new, move || alive_b.load(Ordering::SeqCst), move |f| drop(seen_by_b.send(f))).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(b_found.recv_timeout(wait).unwrap().addrs, vec!["127.0.0.1:1001"]);
        assert_eq!(a_found.recv_timeout(wait).unwrap().addrs, vec!["127.0.0.1:1002"]);
        alive.store(false, Ordering::SeqCst);
        // Both threads end, which drops their senders. Answers are never answered.
        while let Ok(found) = a_found.recv_timeout(wait) {
            assert_eq!(found.node_id_hint, id_b);
        }
        assert!(matches!(a_found.recv_timeout(wait), Err(mpsc::RecvTimeoutError::Disconnected)));
    }
}
