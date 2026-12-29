//! mDNS-SD advertisement and browsing for `_aetherion._tcp`.
//!
//! Discovery only produces *candidates*. A candidate becomes useful after its
//! signed descriptor verifies, and trusted only after pairing.

use crate::protocol::SERVICE_TYPE;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

pub struct Found {
    pub fullname: String,
    pub node_id_hint: String,
    pub name_hint: String,
    /// `ip:port` strings, IPv4 only.
    pub addrs: Vec<String>,
    /// List it only once its signed descriptor has been checked.
    pub must_verify: bool,
}

pub fn start(
    my_id: &str,
    name: &str,
    port: u16,
    on_found: impl Fn(Found) + Send + 'static,
    on_lost: impl Fn(String) + Send + 'static,
) -> Result<ServiceDaemon, String> {
    let daemon = ServiceDaemon::new().map_err(|e| format!("mDNS daemon: {e}"))?;

    let instance = format!("aetherion-{}", &my_id[..12]);
    let host = format!("{instance}.local.");
    let props = [("v", "1"), ("id", my_id), ("name", name)];
    let info = ServiceInfo::new(SERVICE_TYPE, &instance, &host, "", port, &props[..])
        .map_err(|e| format!("mDNS service info: {e}"))?
        .enable_addr_auto();
    daemon.register(info).map_err(|e| format!("mDNS register: {e}"))?;

    let receiver = daemon.browse(SERVICE_TYPE).map_err(|e| format!("mDNS browse: {e}"))?;
    std::thread::Builder::new()
        .name("amp-mdns-browse".into())
        .spawn(move || {
            while let Ok(event) = receiver.recv() {
                match event {
                    ServiceEvent::ServiceResolved(resolved) => {
                        let id = resolved.get_property_val_str("id").unwrap_or("").to_string();
                        if id.len() != 64 {
                            continue;
                        }
                        let name = resolved.get_property_val_str("name").unwrap_or("").to_string();
                        let addrs: Vec<String> = resolved
                            .get_addresses_v4()
                            .into_iter()
                            .map(|ip| format!("{ip}:{}", resolved.port))
                            .collect();
                        if !addrs.is_empty() {
                            on_found(Found {
                                fullname: resolved.fullname.clone(),
                                node_id_hint: id,
                                name_hint: name,
                                addrs,
                                must_verify: false,
                            });
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => on_lost(fullname),
                    _ => {}
                }
            }
        })
        .map_err(|e| format!("mDNS thread: {e}"))?;
    Ok(daemon)
}
