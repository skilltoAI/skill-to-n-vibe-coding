use super::*;
use std::net::{IpAddr, Ipv4Addr};
use tokio::task::JoinSet;

type Interface = (Ipv4Addr, Ipv4Addr);

pub(super) fn interfaces(primary: IpAddr) -> Vec<Interface> {
    let mut result = vec![];
    for iface in if_addrs::get_if_addrs().unwrap_or_default() {
        if !iface.is_oper_up() || iface.is_p2p() {
            continue;
        }
        if let if_addrs::IfAddr::V4(v) = iface.addr {
            if v.ip.is_private() && (8..=31).contains(&v.prefixlen) {
                result.push((v.ip, v.netmask));
            }
        }
    }
    result.sort_by_key(|v| (primary != v.0, v.0));
    result.dedup();
    result.truncate(8);
    result
}

fn targets(p: &Pair, interfaces: &[Interface]) -> Vec<SocketAddr> {
    let mut result = vec![];
    if p.remote.is_ipv4() && p.local.port() != 0 {
        let local = match p.local.ip() {
            IpAddr::V4(ip) => Some(ip),
            _ => None,
        };
        for ip in local
            .into_iter()
            .chain(p.lan.iter().flatten().take(8).copied())
        {
            let addr = SocketAddr::new(ip.into(), p.local.port());
            if ip.is_private()
                && !interfaces.iter().any(|v| v.0 == ip)
                && interfaces.iter().any(|&(own, mask)| {
                    let host = ip & !mask;
                    own & mask == ip & mask
                        && (mask.to_bits().count_ones() == 31
                            || (!host.is_unspecified() && host != !mask))
                })
                && !result.contains(&addr)
            {
                result.push(addr);
            }
        }
    }
    if !result.contains(&p.remote) {
        result.push(p.remote);
    }
    result
}

pub(super) async fn race(
    ep: &Endpoint,
    p: &Pair,
    interfaces: &[Interface],
    client: quinn::ClientConfig,
    strict: Arc<quinn::ServerConfig>,
    out: bool,
) -> Result<(Connection, Stream)> {
    let mut attempts = JoinSet::new();
    let targets = targets(p, interfaces);
    let remote = p.remote;
    for (index, addr) in targets.into_iter().enumerate() {
        let ep = ep.clone();
        let cfg = client.clone();
        attempts.spawn(async move {
            if index > 0 && addr == remote {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            let c = ep.connect_with(cfg, addr, "snv.local")?.await?;
            let stream = if out {
                c.open_bi().await?
            } else {
                c.accept_bi().await?
            };
            Ok::<_, anyhow::Error>((c, stream))
        });
    }
    // The requester selects a path by opening the first stream. A responder
    // must keep accepting while earlier connections wait for that stream.
    let legacy = p.lan.is_none().then_some(p.remote);
    let mut listening = !out || p.bidirectional;
    let accept = || Box::pin(accept_peer(ep, legacy, strict.clone(), &p.cert));
    let mut inbound = accept();
    loop {
        tokio::select! {
            incoming = &mut inbound, if listening && attempts.len() < 20 => {
                inbound = accept();
                let Ok(c) = incoming else { continue };
                if out { listening = false; }
                attempts.spawn(async move {
                    let stream = if out {
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        c.open_bi().await?
                    } else {
                        c.accept_bi().await?
                    };
                    Ok((c, stream))
                });
            }
            r = attempts.join_next(), if !attempts.is_empty() => {
                let result = r.context("no P2P candidates")??;
                if result.is_ok() || (!listening && attempts.is_empty()) { return result; }
            }
        }
    }
}

#[test]
fn prefer_subnet_without_losing_public_path() -> Result<()> {
    let interfaces = [("172.31.18.109".parse()?, "255.255.252.0".parse()?)];
    let mut pair: Pair = serde_json::from_str(
        r#"{"remote":"192.0.2.1:9000","local":"172.31.19.8:7000","cert":"","direct":true}"#,
    )?;
    let expected = vec![pair.local, pair.remote];
    assert_eq!(targets(&pair, &interfaces), expected);
    pair.lan = Some(vec![
        "172.31.19.8".parse()?,
        "172.31.18.109".parse()?,
        "172.31.19.255".parse()?,
        "172.31.16.0".parse()?,
        "127.0.0.1".parse()?,
        "10.0.0.1".parse()?,
    ]);
    assert_eq!(targets(&pair, &interfaces), expected);
    assert_eq!(targets(&pair, &[]), vec![pair.remote]);
    pair.local = "10.251.1.1:7000".parse()?;
    assert_eq!(targets(&pair, &interfaces), expected);
    pair.remote = expected[0];
    assert_eq!(targets(&pair, &interfaces), vec![pair.remote]);
    Ok(())
}
