use super::*;
use network::link::{Join, Pair, read, send};
use quinn::{Connection as Conn, Endpoint, RecvStream, SendStream};
use std::time::Duration;
use tokio::{task::JoinSet, time::timeout};
struct Half {
    conn: Conn,
    join: Join,
    tx: SendStream,
    source: bool,
}
// A ticket can live for hours. Its address collection window cannot.
pub(super) struct PunchWindow {
    started: std::time::Instant,
    attempts: [u8; 2],
    ips: [Vec<std::net::Ipv4Addr>; 2],
}
impl PunchWindow {
    fn new() -> Self {
        Self {
            started: std::time::Instant::now(),
            attempts: [0; 2],
            ips: Default::default(),
        }
    }
    fn observe(&mut self, source: bool, ip: std::net::Ipv4Addr) -> Result<()> {
        let side = source as usize;
        ensure!(self.started.elapsed() < Duration::from_secs(12));
        ensure!(self.attempts[side] < 8 && link::punch::public(ip.into()));
        self.attempts[side] += 1;
        let ips = &mut self.ips[side];
        if ips.len() < 4 && !ips.contains(&ip) {
            ips.push(ip);
        }
        Ok(())
    }
}

type Lobby = Arc<Mutex<HashMap<String, Half>>>;
pub async fn serve(ep: Endpoint, db: Shared) {
    let lobby = Lobby::default();
    while let Some(inc) = ep.accept().await {
        let d = db.clone();
        let l = lobby.clone();
        tokio::spawn(async move {
            // Do not drop Connecting at 8s: the client permits 20s for the
            // entire join and QUIC may still be retransmitting the handshake.
            let conn = match timeout(Duration::from_secs(20), inc).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    eprintln!("QUIC handshake failed: {e}");
                    return;
                }
                Err(_) => {
                    eprintln!("QUIC handshake timeout");
                    return;
                }
            };
            let join_result = timeout(Duration::from_secs(8), async {
                let (mut tx, mut rx) = conn.accept_bi().await?;
                let frame = read(&mut rx, 4096).await?;
                if frame == b"snv-probe-v1" {
                    send(&mut tx, b"snv-pong-v1").await?;
                    tx.finish()?;
                    let _ = tx.stopped().await;
                    return Ok(None);
                }
                if let Some(frame) = frame.strip_prefix(b"snv-egress-1 ") {
                    let (id, token): (String, String) = serde_json::from_slice(frame)?;
                    {
                        let mut db = d.lock().unwrap();
                        let live = db.live.get_mut(&id).context("expired")?;
                        ensure!(
                            live.started && live.until > now() && live.a.request.route == "direct"
                        );
                        let source = live.a.token == token;
                        ensure!(source || live.b.token == token);
                        let std::net::IpAddr::V4(ip) = conn.remote_address().ip() else {
                            bail!("IPv4 required")
                        };
                        live.punch
                            .as_mut()
                            .context("no probe window")?
                            .observe(source, ip)?;
                    }
                    send(&mut tx, b"ok").await?;
                    tx.finish()?;
                    let _ = tx.stopped().await;
                    return Ok(None);
                }
                let join: Join = serde_json::from_slice(&frame)?;
                ensure!(
                    join.lan
                        .as_ref()
                        .is_none_or(|ips| ips.len() <= 8 && ips.iter().all(|ip| ip.is_private()))
                );
                let mut db = d.lock().unwrap();
                let live = db.live.get_mut(&join.id).context("unknown")?;
                ensure!(!live.started && live.until > now());
                let source = join.token == live.a.token;
                ensure!(source || join.token == live.b.token);
                let id = join.id.clone();
                let h = Half {
                    conn,
                    join,
                    tx,
                    source,
                };
                let mut lobby = l.lock().unwrap();
                if let Some(prev) = lobby.get(&id) {
                    ensure!(source != prev.source);
                }
                if let Some(prev) = lobby.remove(&id) {
                    live.started = true;
                    live.until = now()
                        + if live.a.request.temporary {
                            3600
                        } else {
                            86400
                        };
                    let (a, b) = if source { (h, prev) } else { (prev, h) };
                    if live.a.request.route == "direct" && enhanced(&a, &b) {
                        live.punch = Some(PunchWindow::new());
                    }
                    return Ok::<_, anyhow::Error>(Some((
                        id,
                        a,
                        b,
                        live.stop.subscribe(),
                        live.a.request.route == "direct",
                    )));
                }
                lobby.insert(id.clone(), h);
                let q = l.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(31)).await;
                    q.lock().unwrap().remove(&id);
                });
                Ok(None)
            })
            .await;
            let h = match join_result {
                Ok(Ok(h)) => h,
                Ok(Err(_)) => {
                    eprintln!("QUIC ticket rejected or stream closed");
                    return;
                }
                Err(_) => {
                    eprintln!("QUIC ticket timeout");
                    return;
                }
            };
            if let Some((id, a, b, mut stop, direct)) = h {
                let ca = a.conn.clone();
                let cb = b.conn.clone();
                tokio::select! {
                _=stop.changed()=>{},
                _=ca.closed()=>{},_=cb.closed()=>{},
                r=session(&d,&id,a,b,direct)=>{if let Err(e)=r{eprintln!("session ended: {e}");}}
                }
                ca.close(0u32.into(), b"session end");
                cb.close(0u32.into(), b"session end");
                let _ = d.lock().unwrap().stop(&id, "end");
            }
        });
    }
}
fn enhanced(a: &Half, b: &Half) -> bool {
    [a, b].iter().all(|h| {
        h.join.punch
            && h.join.bidirectional
            && h.join.lan.is_some()
            && link::punch::public(h.conn.remote_address().ip())
    })
}
fn pair(h: &Half, other: &Half, direct: bool) -> Result<Vec<u8>> {
    if !direct {
        let empty = "0.0.0.0:0".parse()?;
        return Ok(serde_json::to_vec(&Pair {
            remote: empty,
            local: empty,
            cert: String::new(),
            direct: false,
            bidirectional: false,
            punch: false,
            lan: None,
        })?);
    }
    let mut addr = h.conn.remote_address();
    let lan = other.join.lan.as_ref().and(h.join.lan.clone());
    if lan.is_none()
        && addr.ip() == other.conn.remote_address().ip()
        && matches!(h.join.local.ip(),std::net::IpAddr::V4(ip) if ip.is_private())
    {
        addr = h.join.local;
    }
    let local = h.join.local;
    // Isolated dual-host fixture: only an interface candidate can succeed.
    #[cfg(test)]
    let (addr, local) = if std::env::var_os("SNV_PROBE_LAN_ONLY").is_some() {
        ensure!(
            lan.as_ref().is_some_and(|ips| !ips.is_empty()),
            "missing LAN candidates"
        );
        let mut unreachable = local;
        unreachable.set_ip("192.0.2.1".parse()?);
        (unreachable, unreachable)
    } else {
        (addr, local)
    };
    Ok(serde_json::to_vec(&Pair {
        remote: addr,
        punch: enhanced(h, other),
        lan,
        local,
        cert: h.join.cert.clone(),
        direct,
        bidirectional: h.join.bidirectional && other.join.bidirectional,
    })?)
}
async fn session(db: &Shared, id: &str, mut a: Half, mut b: Half, direct: bool) -> Result<()> {
    let pa = pair(&a, &b, direct)?;
    let pb = pair(&b, &a, direct)?;
    send(&mut a.tx, &pb).await?;
    send(&mut b.tx, &pa).await?;
    if direct {
        if enhanced(&a, &b) {
            // Optional control frames must never terminate a working direct path.
            let _ = timeout(Duration::from_secs(12), async {
                let (ra, rb) = tokio::try_join!(candidates(db, id, &a), candidates(db, id, &b))?;
                let (mut ta, ca) = ra;
                let (mut tb, cb) = rb;
                send(&mut ta, &serde_json::to_vec(&cb)?).await?;
                send(&mut tb, &serde_json::to_vec(&ca)?).await?;
                Ok::<_, anyhow::Error>(())
            })
            .await;
            if let Some(live) = db.lock().unwrap().live.get_mut(id) {
                live.punch = None;
            }
        }
        std::future::pending::<()>().await;
        unreachable!()
    }
    // Only fixed-size SPAKE2 messages and a bounded confirmation can precede the usage tracking.
    timeout(Duration::from_secs(8), async {
        let (mut at, mut ar) = a.conn.accept_bi().await?;
        let (mut bt, mut br) = b.conn.open_bi().await?;
        for (n, m) in [(33, 33), (16, 4096)] {
            let x = read(&mut ar, n).await?;
            ensure!(x.len() == n);
            send(&mut bt, &x).await?;
            let y = read(&mut br, m).await?;
            if n == 33 {
                ensure!(y.len() == 33)
            } else {
                let mut d = db.lock().unwrap();
                let t = d.live.get(id).context("expired")?.a.clone();
                let sub = d.policy(&t.src)?.0;
                membership::allows(&d.sql, &sub, "relay")?;
                d.live.get_mut(id).unwrap().allocation = Some(membership::Usage {
                    sub,
                    business: t.key(),
                    device: t.src,
                    sent: 0,
                    received: 0,
                });
            }
            send(&mut at, &y).await?;
        }
        at.finish()?;
        bt.finish()?;
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let meter = Arc::new(Meter {
        db: db.clone(),
        id: id.into(),
    });
    let reverse = db
        .lock()
        .unwrap()
        .live
        .get(id)
        .context("expired")?
        .a
        .request
        .kind
        == "reverse";
    let (initiator, host) = if reverse {
        (&b.conn, &a.conn)
    } else {
        (&a.conn, &b.conn)
    };
    let mut jobs = JoinSet::new();
    for (src, dst, forward) in [
        (a.conn.clone(), b.conn.clone(), true),
        (b.conn.clone(), a.conn.clone(), false),
    ] {
        let m = meter.clone();
        jobs.spawn(async move {
            loop {
                let packet = src.read_datagram().await?;
                let n = packet.len() as u64;

                let ok = dst.send_datagram_wait(packet).await;
                m.commit(n, forward, if ok.is_ok() { n } else { 0 })?;
                ok?;
            }
            #[allow(unreachable_code)]
            Ok::<_, anyhow::Error>(())
        });
    }
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
        _=tick.tick()=>{let mut d=db.lock().unwrap();let Db{sql,live,..}=&mut *d;
        if let Some(grant)=live.get_mut(id).context("expired")?.allocation.as_mut(){
            grant.checkpoint(sql,id,false)?;
        }},
        Some(result)=jobs.join_next()=>{result??;},
        r=initiator.accept_bi()=>{
        let (at,ar)=r?;let (bt,br)=host.open_bi().await?;
        for (rx,tx,forward) in [(ar,bt,!reverse),(br,at,reverse)]{
        let m=meter.clone();jobs.spawn(async move{pipe(rx,tx,m,forward).await});
        }
        }
        }
    }
}
struct Meter {
    db: Shared,
    id: String,
}
impl Meter {
    fn commit(&self, _n: u64, forward: bool, sent: u64) -> Result<()> {
        let mut d = self.db.lock().unwrap();
        let a = d
            .live
            .get_mut(&self.id)
            .and_then(|l| l.allocation.as_mut())
            .context("expired")?;

        if forward {
            a.sent += sent
        } else {
            a.received += sent
        }
        Ok(())
    }
}
async fn pipe(mut rx: RecvStream, mut tx: SendStream, m: Arc<Meter>, forward: bool) -> Result<()> {
    // A stream reset affects just this TCP connection.
    loop {
        let Ok(Some(chunk)) = rx.read_chunk(65536, true).await else {
            break;
        };
        let mut buf = &chunk.bytes[..];
        while !buf.is_empty() {
            let n = buf.len() as u64;

            let result = tx.write(buf).await;
            m.commit(n, forward, result.as_ref().copied().unwrap_or(0) as u64)?;
            let Ok(sent) = result else { return Ok(()) };
            buf = &buf[sent..];
        }
    }
    let _ = tx.finish();
    Ok(())
}

async fn candidates(
    db: &Shared,
    id: &str,
    h: &Half,
) -> Result<(SendStream, link::punch::Candidates)> {
    let (tx, mut rx) = h.conn.accept_bi().await?;
    let ports: Vec<u16> = serde_json::from_slice(&read(&mut rx, 512).await?)?;
    let std::net::IpAddr::V4(ip) = h.conn.remote_address().ip() else {
        bail!("IPv4 required")
    };
    let mut ips = vec![ip];
    let db = db.lock().unwrap();
    let live = db.live.get(id).context("expired")?;
    for other in &live.punch.as_ref().context("no probe window")?.ips[h.source as usize] {
        if ips.len() < 4 && !ips.contains(other) {
            ips.push(*other)
        }
    }
    let c = link::punch::Candidates { ips, ports };
    c.validate()?;
    Ok((tx, c))
}

#[test]
fn egress_window_is_bounded_and_separates_devices() -> Result<()> {
    let mut w = PunchWindow::new();
    ensure!(w.observe(true, "127.0.0.1".parse()?).is_err());
    for i in 1..=8 {
        w.observe(true, [1, 1, 1, i].into())?;
    }
    assert_eq!(w.ips[1].len(), 4);
    ensure!(w.observe(true, "1.1.1.1".parse()?).is_err());
    w.observe(false, "1.0.0.1".parse()?)?;
    assert_eq!(w.ips[0].len(), 1);
    w.started -= Duration::from_secs(13);
    ensure!(w.observe(false, "1.0.0.1".parse()?).is_err());
    Ok(())
}

#[cfg(test)]
mod egress_tests;
