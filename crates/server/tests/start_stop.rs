//! The desktop app switches the cell on and off; both ports must be released
//! on stop so it can be switched on again.

use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn get(addr: std::net::SocketAddr, path: &str) -> Option<String> {
    let mut stream = tokio::net::TcpStream::connect(addr).await.ok()?;
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes()).await.ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.ok()?;
    Some(reply)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cell_starts_stops_and_starts_again() {
    let dir = std::env::temp_dir().join(format!("aetherion-cell-{}", std::process::id()));
    let mut config = aetherion_server::CellConfig::new(&dir);
    config.addr = "127.0.0.1:0".into();

    let cell = aetherion_server::start(config.clone()).await.expect("first start");
    let (addr, mesh_port, id) = (cell.addr, cell.node.port(), cell.node.id().to_string());
    assert!(get(addr, "/health").await.unwrap().contains("\"ok\""));
    cell.stop();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(get(addr, "/health").await.is_none(), "cell port still answers after stop");
    assert!(tokio::net::TcpListener::bind(("0.0.0.0", mesh_port)).await.is_ok(), "mesh port not released");

    // Same data folder: same identity, so pairings survive a restart.
    let again = aetherion_server::start(config.clone()).await.expect("second start");
    assert_eq!(again.node.id(), id);
    assert!(get(again.addr, "/health").await.is_some());

    // A second cell on a taken port fails cleanly instead of panicking.
    let mut clash = config;
    clash.addr = again.addr.to_string();
    let error = aetherion_server::start(clash).await.err().expect("port clash is an error");
    assert!(error.contains("already in use"), "{error}");
    again.stop();
}
