//! Bounded port-preservation attempts for a NAT with multiple public exits.
//! Only the coordinator supplies IPs. No user payload is sent before QUIC.
use super::*;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use tokio::task::JoinSet;

const LIMIT: usize = 48;

#[derive(Serialize, Deserialize)]
pub struct Candidates {
    pub ips: Vec<Ipv4Addr>,
    pub ports: Vec<u16>,
}

pub fn public(ip: IpAddr) -> bool {
    let IpAddr::V4(v) = ip else { return false };
    let [a, b, _, _] = v.octets();
    !v.is_private()
        && !v.is_loopback()
        && !v.is_link_local()
        && !v.is_documentation()
        && a != 0
        && a < 224
        && !(a == 100 && (64..128).contains(&b))
        && !(a == 198 && (18..=19).contains(&b))
        && !(a == 192 && b == 0 && v.octets()[2] == 0)
}

impl Candidates {
    pub fn validate(&self) -> Result<()> {
        ensure!((1..=4).contains(&self.ips.len()) && (1..=LIMIT).contains(&self.ports.len()));
        ensure!(self.ips.iter().all(|ip| public((*ip).into())));
        ensure!(self.ports.iter().all(|p| *p >= 32768));
        ensure!(
            self.ips
                .iter()
                .enumerate()
                .all(|(i, v)| !self.ips[..i].contains(v))
        );
        ensure!(
            self.ports
                .iter()
                .enumerate()
                .all(|(i, v)| !self.ports[..i].contains(v))
        );
        Ok(())
    }
}

pub(super) fn source(value: &str) -> Result<SocketAddr> {
    let ip: Ipv4Addr = value
        .trim()
        .parse()
        .context("SNV_DIRECT_IPV4 须为本机 IPv4 地址")?;
    ensure!(
        ip.is_private() || public(ip.into()),
        "SNV_DIRECT_IPV4 地址无效"
    );
    ensure!(
        if_addrs::get_if_addrs()?
            .iter()
            .any(|v| v.is_oper_up() && !v.is_p2p() && v.ip() == ip),
        "SNV_DIRECT_IPV4 对应网卡未启用或地址已变更"
    );
    Ok((ip, 0).into())
}

pub(super) fn sockets(remote: SocketAddr, source: SocketAddr) -> Result<Vec<UdpSocket>> {
    // Respect the OS route (including mandatory tunnels). Keep the source
    // selected for this peer stable throughout punching and QUIC.
    let probe = UdpSocket::bind(source)?;
    probe.connect(remote)?;
    let bind = SocketAddr::new(probe.local_addr()?.ip(), 0);
    let mut sockets = Vec::new();
    for _ in 0..LIMIT {
        let Ok(s) = UdpSocket::bind(bind) else { break };
        if s.local_addr()?.port() >= 32768 {
            s.set_nonblocking(true)?;
            sockets.push(s);
        }
    }
    ensure!(!sockets.is_empty());
    Ok(sockets)
}

pub(super) async fn exchange(
    conn: &Connection,
    addr: SocketAddr,
    cert: &str,
    t: &Ticket,
    sockets: &[UdpSocket],
    bind: SocketAddr,
) -> Result<Candidates> {
    let mut probes = JoinSet::new();
    let mut msg = b"snv-egress-1 ".to_vec();
    msg.extend(serde_json::to_vec(&(&t.id, &t.token))?);
    for _ in 0..8 {
        let msg = msg.clone();
        let cert = cert.to_owned();
        probes.spawn(async move {
            let ep = Endpoint::client(bind)?;
            let c = dial(&ep, addr, &cert).await?;
            let (mut tx, mut rx) = c.open_bi().await?;
            send(&mut tx, &msg).await?;
            ensure!(read(&mut rx, 8).await? == b"ok");
            Ok::<_, anyhow::Error>(())
        });
    }
    let _ = timeout(Duration::from_millis(1800), async {
        while probes.join_next().await.is_some() {}
    })
    .await;
    drop(probes);
    let ports = sockets
        .iter()
        .map(|s| s.local_addr().map(|a| a.port()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let (mut tx, mut rx) = conn.open_bi().await?;
    send(&mut tx, &serde_json::to_vec(&ports)?).await?;
    let peer: Candidates = serde_json::from_slice(&read(&mut rx, 1024).await?)?;
    peer.validate()?;
    Ok(peer)
}

pub(super) async fn attempt(
    main: &UdpSocket,
    mut sockets: Vec<UdpSocket>,
    peer: Candidates,
    remote: SocketAddr,
    client: quinn::ClientConfig,
    out: bool,
    session: &str,
) -> Result<(Connection, Stream)> {
    peer.validate()?;
    ensure!(remote.ip() == peer.ips[0]);
    // Short, fixed-bit-clear markers are ignored by the primary QUIC endpoint.
    let marker = |side: bool| {
        let mut bytes = [0u8; 17];
        bytes[1..].copy_from_slice(
            &ring::digest::digest(
                &ring::digest::SHA256,
                format!("snv-punch/{side}/{session}").as_bytes(),
            )
            .as_ref()[..16],
        );
        bytes
    };
    let mine = marker(out);
    let theirs = marker(!out);
    let mut paths = JoinSet::new();
    let mut buf = [0; 32];
    for round in 0..3 {
        for s in &sockets {
            let _ = s.send_to(&mine, remote);
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        for (i, &port) in peer.ports.iter().enumerate() {
            for &ip in &peer.ips {
                let _ = main.send_to(&mine, (ip, port));
            }
            if i % 4 == 3 {
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
        }
        for _ in 0..if round == 2 { 80 } else { 12 } {
            for i in (0..sockets.len()).rev() {
                if let Ok((n, from)) = sockets[i].recv_from(&mut buf) {
                    if from != remote || buf[..n] != theirs || paths.len() >= 3 {
                        continue;
                    }
                    let s = sockets.swap_remove(i);
                    let client = client.clone();
                    paths.spawn(async move {
                        let ep = Endpoint::new(
                            Default::default(),
                            None,
                            s,
                            Arc::new(quinn::TokioRuntime),
                        )?;
                        let c = ep.connect_with(client, remote, "snv.local")?.await?;
                        let stream = if out {
                            c.open_bi().await?
                        } else {
                            c.accept_bi().await?
                        };
                        Ok::<_, anyhow::Error>((c, stream))
                    });
                }
            }
            tokio::select! {
                r=paths.join_next(),if !paths.is_empty()=>if let Some(Ok(Ok(path)))=r{return Ok(path)},
                _=tokio::time::sleep(Duration::from_millis(25))=>{}
            }
        }
    }
    while let Some(r) = paths.join_next().await {
        if let Ok(Ok(path)) = r {
            return Ok(path);
        }
    }
    bail!("no preserved NAT path")
}

#[test]
fn reject_unsafe_candidates_and_invalid_sources() -> Result<()> {
    for ip in [
        "10.0.0.1",
        "127.0.0.1",
        "169.254.1.1",
        "100.64.1.1",
        "198.18.0.1",
        "192.0.2.1",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
    ] {
        assert!(!public(ip.parse()?));
    }
    for ip in ["", "0.0.0.0", "127.0.0.1", "::1", "invalid"] {
        assert!(source(ip).is_err());
    }
    let mut peer = Candidates {
        ips: vec!["1.0.0.1".parse()?],
        ports: vec![50000],
    };
    peer.validate()?;
    for ports in [
        vec![],
        vec![443],
        vec![50000, 50000],
        (40000..40049).collect(),
    ] {
        peer.ports = ports;
        assert!(peer.validate().is_err());
    }
    Ok(())
}
