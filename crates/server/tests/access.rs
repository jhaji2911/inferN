//! The controls have no login, so who can reach them is the protection.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn status(addr: SocketAddr, method: &str, path: &str, headers: &str) -> u16 {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let head = format!("{method} {path} HTTP/1.1\r\n{headers}Content-Length: 0\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    reply.split(' ').nth(1).unwrap().parse().unwrap()
}

/// This machine's address on its network, if it has one. Sends nothing.
fn lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

#[tokio::test(flavor = "multi_thread")]
async fn controls_answer_only_to_this_device_and_its_own_window() {
    let dir = std::env::temp_dir().join(format!("aetherion-access-{}", std::process::id()));
    let mut config = aetherion_server::CellConfig::new(&dir);
    assert!(config.addr.starts_with("127.0.0.1:"), "the default must not be open to the network");
    config.addr = "127.0.0.1:0".into();
    let cell = aetherion_server::start(config).await.expect("start");
    let mesh = SocketAddr::from(([127, 0, 0, 1], cell.node.port()));

    for (addr, state, open) in [(cell.addr, "/mesh/state", "/mesh/pairing/open"), (mesh, "/state", "/pairing/open")] {
        assert_eq!(status(addr, "GET", state, "Host: localhost\r\n").await, 200);
        for origin in ["tauri://localhost", "http://tauri.localhost", "http://localhost:5173"] {
            let headers = format!("Host: localhost\r\nOrigin: {origin}\r\n");
            assert_eq!(status(addr, "GET", state, &headers).await, 200, "{origin}");
        }
        // Another website, a rebound DNS name, and an image tag.
        for headers in [
            "Host: localhost\r\nOrigin: https://evil.example\r\n",
            "Host: evil.example\r\n",
            "Host: localhost\r\nSec-Fetch-Site: cross-site\r\n",
        ] {
            assert_eq!(status(addr, "GET", state, headers).await, 403, "{headers}");
            assert_eq!(status(addr, "POST", open, headers).await, 403, "{headers}");
        }
    }

    // From the network: the peer routes answer, the controls do not.
    if let Some(ip) = lan_ip() {
        let lan = SocketAddr::new(ip, mesh.port());
        assert_eq!(status(lan, "GET", "/amp/v1/node", &format!("Host: {lan}\r\n")).await, 200);
        for host in [lan.to_string(), "localhost".into()] {
            let headers = format!("Host: {host}\r\n");
            assert_eq!(status(lan, "GET", "/state", &headers).await, 403);
            assert_eq!(status(lan, "POST", "/pairing/open", &headers).await, 403);
        }
    }
    cell.stop();
    let _ = std::fs::remove_dir_all(dir);
}
