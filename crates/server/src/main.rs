//! `aetherion-server`: run the cell from a terminal. The desktop app embeds the
//! same cell and starts it with a switch instead.

#[tokio::main]
async fn main() {
    let mut config = aetherion_server::CellConfig::new(aetherion_server::data_dir_from_env());
    if let Ok(addr) = std::env::var("AETHERION_ADDR") {
        config.addr = addr;
    }
    let cell = match aetherion_server::start(config).await {
        Ok(cell) => cell,
        Err(e) => {
            eprintln!("Aetherion cell failed to start: {e}");
            std::process::exit(1);
        }
    };
    println!("Aetherion cell listening on http://{} (data dir: {})", cell.addr, cell.data_dir.display());
    tokio::signal::ctrl_c().await.ok();
    cell.stop();
}
