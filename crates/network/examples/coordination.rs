//! Non-billable connectivity check: no device ticket, peer or wallet access.
use anyhow::{Context, Result, ensure};
use network::login;
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
#[tokio::main]
async fn main() -> Result<()> {
    let base = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://nvibe.skillto.ai".into());
    let info = login::post(&base, "challenge", "", &serde_json::json!({})).await?;
    let addr: SocketAddr = info["relay"].as_str().context("missing relay")?.parse()?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(hex::decode(
        info["cert"].as_str().context("missing certificate")?,
    )?))?;
    let cfg = quinn::ClientConfig::with_root_certificates(Arc::new(roots))?;
    let mut ok = 0;
    for i in 1..=5 {
        let ep = quinn::Endpoint::client(
            if addr.is_ipv4() {
                "0.0.0.0:0"
            } else {
                "[::]:0"
            }
            .parse()?,
        )?;
        let t = Instant::now();
        match tokio::time::timeout(Duration::from_secs(15), async {
            let c = ep.connect_with(cfg.clone(), addr, "snv.local")?.await?;
            let (mut tx, mut rx) = c.open_bi().await?;
            network::link::send(&mut tx, b"snv-probe-v1").await?;
            tx.finish()?;
            ensure!(network::link::read(&mut rx, 32).await? == b"snv-pong-v1");
            Ok::<_, anyhow::Error>(c)
        })
        .await
        {
            Ok(Ok(c)) => {
                println!("{i} {addr} connected in {} ms", t.elapsed().as_millis());
                ok += 1;
                c.close(0u32.into(), b"probe");
            }
            e => println!("{i} {addr} failed: {e:?}"),
        }
        ep.wait_idle().await;
    }
    println!("QUIC {ok}/5");
    ensure!(ok == 5, "unstable coordinator path");
    Ok(())
}
