use super::*;
use std::fs;
use std::net::{Ipv4Addr, UdpSocket};
fn observe(s: &UdpSocket, server: SocketAddr) -> Result<SocketAddr> {
    let mut q = [0u8; 20];
    q[..8].copy_from_slice(&[0, 1, 0, 0, 33, 18, 164, 66]);
    q[8..].copy_from_slice(&rand::random::<[u8; 12]>());
    s.set_read_timeout(Some(Duration::from_millis(650)))?;
    s.send_to(&q, server)?;
    let mut buf = [0u8; 1024];
    let (n, from) = s.recv_from(&mut buf)?;
    ensure!(from == server && n >= 32 && buf[8..20] == q[8..]);
    let i = buf[..n]
        .windows(6)
        .position(|x| x == [0, 32, 0, 8, 0, 1])
        .context("stun")?
        + 6;
    ensure!(i + 6 <= n);
    let port = u16::from_be_bytes(buf[i..i + 2].try_into()?) ^ 0x2112;
    let ip = Ipv4Addr::from(u32::from_be_bytes(buf[i + 2..i + 6].try_into()?) ^ 0x2112a442);
    Ok((ip, port).into())
}
#[tokio::test]
#[ignore]
async fn hotspot_path() -> Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("HOT_DIR")?);
    let out = std::env::var("HOT_OUT")? == "1";
    let server: SocketAddr = std::env::var("HOT_STUN")?.parse()?;
    let bind = match std::env::var("SNV_DIRECT_IPV4") {
        Ok(ip) => punch::source(&ip)?,
        Err(_) => "0.0.0.0:0".parse()?,
    };
    let socket = UdpSocket::bind(bind)?;
    let remote = observe(&socket, server)?;
    let mut ips = vec![remote.ip()];
    for _ in 0..8 {
        if let Ok(a) = observe(&UdpSocket::bind(bind)?, server) {
            if !ips.contains(&a.ip()) && ips.len() < 4 {
                ips.push(a.ip());
            }
        }
    }
    let (ep, der, key) = socket_identity(socket.try_clone()?)?;
    let sockets = punch::sockets(server, bind)?;
    let ports = sockets
        .iter()
        .map(|s| s.local_addr().unwrap().port())
        .collect::<Vec<_>>();
    fs::write(
        dir.join("mine"),
        serde_json::to_vec(&serde_json::json!({"cert":der,"addr":remote,"ips":ips,"ports":ports}))?,
    )?;
    for _ in 0..600 {
        if dir.join("peer.json").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let bytes = fs::read(dir.join("peer.json"))?;
    let obj: serde_json::Value = serde_json::from_slice(&bytes)?;
    let peer: punch::Candidates = serde_json::from_slice(&bytes)?;
    let p = Pair {
        cert: obj["cert"].as_str().unwrap().into(),
        remote: serde_json::from_value(obj["addr"].clone())?,
        local: "0.0.0.0:0".parse()?,
        lan: Some(vec![]),
        bidirectional: true,
        punch: true,
        direct: true,
    };
    let (client, strict) = peer_tls(&der, &key, &p.cert)?;
    let now = std::time::Instant::now();
    let normal = lan::race(&ep, &p, &[], client.clone(), strict, out);
    let extra = punch::attempt(&socket, sockets, peer, p.remote, client, out, "fixture");
    tokio::pin!(normal, extra);
    let (c, (mut tx, mut rx)) = timeout(Duration::from_secs(12), async {
        tokio::select! {
          r=&mut normal=>r,
          r=&mut extra=>match r {Ok(v)=>Ok(v),Err(_)=>normal.await}
        }
    })
    .await??;
    eprintln!(
        "connected {:?} outgoing={out} alternate={}",
        now.elapsed(),
        c.remote_address() != p.remote
    );
    timeout(Duration::from_secs(15), async {
        for i in 0..20u8 {
            let bytes = vec![i; 8192];
            if out {
                send(&mut tx, &bytes).await?;
                c.send_datagram(vec![i; 256].into())?;
            }
            ensure!(read(&mut rx, 8192).await? == bytes);
            ensure!(c.read_datagram().await?[..] == vec![i; 256]);
            if !out {
                send(&mut tx, &bytes).await?;
                c.send_datagram(vec![i; 256].into())?;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    eprintln!("20 stream + 20 datagrams RTT {:?}", c.rtt());
    let mut secret = [0; 32];
    c.export_keying_material(&mut secret, b"snv-isolated-test", b"")
        .unwrap();
    let ch = Channel {
        ep: ep.clone(),
        conn: c,
        outgoing: out,
        info: vec![],
        grant: String::new(),
        keys: Arc::new(Keys::new(&secret, out)),
    };
    timeout(Duration::from_secs(12), mapping(&ch, &mut tx, &mut rx)).await??;
    tokio::time::sleep(Duration::from_millis(350)).await;
    Ok(())
}

async fn mapping(ch: &Channel, tx: &mut SendStream, rx: &mut RecvStream) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream, UdpSocket};
    let bind = "127.0.0.1:0";
    let tcp = TcpListener::bind(bind).await?;
    let udp = UdpSocket::bind(bind).await?;
    let t = tcp.local_addr()?;
    let u = udp.local_addr()?;
    if ch.outgoing {
        let check = async {
            ensure!(read(rx, 8).await? == b"ready");
            let mut sock = TcpStream::connect(t).await?;
            let probe = UdpSocket::bind(bind).await?;
            let mut buf = [0; 256];
            for _ in 0..5 {
                let msg = rand::random::<[u8; 32]>();
                sock.write_all(&msg).await?;
                sock.read_exact(&mut buf[..32]).await?;
                ensure!(buf[..32] == msg);
                probe.send_to(&msg, u).await?;
                let (n, src) = probe.recv_from(&mut buf).await?;
                ensure!(src == u && buf[..n] == msg);
            }
            send(tx, b"done").await?;
            eprintln!("TCP 5/5 UDP 5/5");
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            r=crate::agent::tcp(ch,Some(tcp),0)=>r?,
            r=crate::agent::udp(ch,Some(udp),0)=>r?,
            r=check=>return r,
        }
    } else {
        let echo = async {
            send(tx, b"ready").await?;
            let (mut sock, _) = tcp.accept().await?;
            let mut buf = [0; 32];
            for _ in 0..5 {
                sock.read_exact(&mut buf).await?;
                sock.write_all(&buf).await?;
                let (n, from) = udp.recv_from(&mut buf).await?;
                udp.send_to(&buf[..n], from).await?;
            }
            ensure!(read(rx, 8).await? == b"done");
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            r=crate::agent::tcp(ch,None,t.port())=>r?,
            r=crate::agent::udp(ch,None,u.port())=>r?,
            r=echo=>return r,
        }
    }
    bail!("early close")
}
