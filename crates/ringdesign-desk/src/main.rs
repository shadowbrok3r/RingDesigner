//! `quote-desk`: the designer page and its quote form on one port, the private quote inbox on another.
//!
//! Both listen on this machine only; whatever publishes the page forwards to the first port alone.

mod inbox;
mod public;
mod store;

use std::path::PathBuf;
use std::sync::Arc;

fn setting(name: &str, usual: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| usual.into())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let web = PathBuf::from(setting("QUOTE_DESK_WEB", concat!(env!("CARGO_MANIFEST_DIR"), "/../ringdesign-web/dist")));
    let data = PathBuf::from(setting("QUOTE_DESK_DATA", &format!("{home}/.local/share/ring-quotes")));
    let page_port: u16 = setting("QUOTE_DESK_PAGE_PORT", "8941").parse()?;
    let inbox_port: u16 = setting("QUOTE_DESK_INBOX_PORT", "8942").parse()?;

    let store = Arc::new(store::Store::open(data, setting("QUOTE_DESK_KEEP_FREE_MB", "3000").parse::<u64>()? << 20)?);
    let builder = store::start_builder(store.clone());
    let page = public::router(&web, store.clone(), builder, setting("QUOTE_DESK_PROXIES", "1").parse()?)?;
    let inbox = inbox::router(store, setting("QUOTE_DESK_PAGE_URL", "/ring-designer/"));

    let page_at = tokio::net::TcpListener::bind(("127.0.0.1", page_port)).await?;
    let inbox_at = tokio::net::TcpListener::bind(("127.0.0.1", inbox_port)).await?;
    println!("designer on 127.0.0.1:{page_port}, inbox on 127.0.0.1:{inbox_port}");
    tokio::select! {
        r = async { axum::serve(page_at, page).await } => r?,
        r = async { axum::serve(inbox_at, inbox).await } => r?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}
