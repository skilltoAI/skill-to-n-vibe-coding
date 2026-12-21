//! Disposable transport fixture. Only answers numbered probes and synthetic events.
//! Pass a private single-use ticket file and the approved coordinator IP.
use anyhow::{Result, ensure};
use network::{Ticket, link, vibe};
use serde_json::{Value, json};
use std::time::Duration;
#[tokio::main]
async fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("expected ticket file"))?;
    let j: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    std::fs::remove_file(path)?;
    let t: Ticket = serde_json::from_value(j["ticket"].clone())?;
    let addr: std::net::SocketAddr = j["addr"].as_str().unwrap().parse()?;
    ensure!(
        addr.ip()
            == std::env::args()
                .nth(2)
                .ok_or_else(|| anyhow::anyhow!("expected coordinator IP"))?
                .parse::<std::net::IpAddr>()?
    );
    let y = link::bounded(
        addr,
        j["cert"].as_str().unwrap(),
        &t,
        false,
        j["pass"].as_str().unwrap(),
        b"",
    )
    .await?;
    println!("ready");
    let _=tokio::time::timeout(Duration::from_secs(560),vibe::serve(&y,move|q|async move{
   if q["op"]=="subscribe"{
     tokio::time::sleep(Duration::from_millis(100)).await;
     let n=q["args"]["afterSeq"].as_u64().unwrap_or(0)+1;
     return json!({"data":{"state":if n>=4{"completed"}else{"running"},"items":[{"seq":n}]}})
   }
   if q["op"]!="probe"{return json!({"error":"PERMISSION_DENIED"})}
   json!({"data":{"probe":q["idx"]}})
 })).await;
    Ok(())
}
