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
                let join: Join = serde_json::from_slice(&frame)?;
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
fn pair(h: &Half, other: &Half, direct: bool) -> Result<Vec<u8>> {
    if !direct {
        let empty = "0.0.0.0:0".parse()?;
        return Ok(serde_json::to_vec(&Pair {
            remote: empty,
            local: empty,
            cert: String::new(),
            direct: false,
            bidirectional: false,
        })?);
    }
    let mut addr = h.conn.remote_address();
    if addr.ip() == other.conn.remote_address().ip()
        && matches!(h.join.local.ip(),std::net::IpAddr::V4(ip) if ip.is_private())
    {
        addr = h.join.local;
    }
    Ok(serde_json::to_vec(&Pair {
        remote: addr,
        local: h.join.local,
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
        std::future::pending::<()>().await;
        unreachable!()
    }
    // Only fixed-size SPAKE2 messages and a bounded confirmation can precede the wallet grant.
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
                fund(db, id).await?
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
        lock: tokio::sync::Mutex::new(()),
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
                m.take(n).await?;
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
async fn fund(db: &Shared, id: &str) -> Result<()> {
    let d = db.clone();
    let i = id.to_string();
    tokio::task::spawn_blocking(move || wallet::allocate(&d, &i)).await??;
    Ok(())
}
struct Meter {
    db: Shared,
    id: String,
    lock: tokio::sync::Mutex<()>,
}
impl Meter {
    async fn take(&self, n: u64) -> Result<()> {
        let _guard = self.lock.lock().await;
        loop {
            let renew = {
                let mut d = self.db.lock().unwrap();
                let Db { live, sql, .. } = &mut *d;
                let l = live.get_mut(&self.id).context("expired")?;
                let a = l.allocation.as_mut().context("no funds")?;
                if a.total >= a.sent + a.received + a.inflight + n {
                    a.inflight += n;
                    return Ok(());
                }
                if a.inflight == 0 {
                    l.allocation.take().unwrap().finish(sql, &self.id)?;
                    true
                } else {
                    false
                }
            };
            if renew {
                fund(&self.db, &self.id).await?;
                let d = self.db.lock().unwrap();
                ensure!(
                    d.live
                        .get(&self.id)
                        .and_then(|l| l.allocation.as_ref())
                        .is_some_and(|a| a.total >= n),
                    "remaining quota too small"
                );
            } else {
                tokio::time::sleep(Duration::from_millis(1)).await
            }
        }
    }
    fn commit(&self, n: u64, forward: bool, sent: u64) -> Result<()> {
        let mut d = self.db.lock().unwrap();
        let a = d
            .live
            .get_mut(&self.id)
            .and_then(|l| l.allocation.as_mut())
            .context("expired")?;
        a.inflight -= n;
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
            m.take(n).await?;
            let result = tx.write(buf).await;
            m.commit(n, forward, result.as_ref().copied().unwrap_or(0) as u64)?;
            let Ok(sent) = result else { return Ok(()) };
            buf = &buf[sent..];
        }
    }
    let _ = tx.finish();
    Ok(())
}
