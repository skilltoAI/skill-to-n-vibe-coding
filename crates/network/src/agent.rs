//! Loopback-only TCP and UDP service bridges. The service endpoint always resolves
//! the saved local publication, never a destination supplied by a remote peer.
mod web;
use super::{link::*, *};
use anyhow::Context;
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    task::JoinSet,
};
fn local(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}
pub fn ports(t: &Ticket, outgoing: bool, published: &[Service]) -> Result<(bool, bool, u16)> {
    let s = t.service.as_ref().context("publication missing")?;
    if s.id.starts_with("inline:") {
        ensure!(
            t.request.credential.starts_with("v2-")
                && inline_service(&t.src, &t.request)?.as_ref() == Some(s)
        );
    }
    let entry = outgoing == (t.request.kind == "forward");
    ensure!(t.request.service.as_ref() == Some(&s.id));
    ensure!(matches!(s.protocol.as_str(), "tcp" | "udp"));
    if !entry && !s.id.starts_with("inline:") {
        ensure!(published.contains(s), "unpublished service");
    }
    Ok((
        entry,
        s.protocol == "udp",
        if entry { t.request.entry } else { s.port },
    ))
}
async fn bridge(
    socket: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    (mut tx, mut rx): Stream,
    keys: Arc<Keys>,
    id: u64,
) -> Result<()> {
    let (mut r, mut w) = tokio::io::split(socket);
    let upload = async {
        let mut buf = vec![0; 65536];
        for seq in 0..u64::MAX {
            let n = r.read(&mut buf).await?;
            send(&mut tx, &keys.seal(id, seq, buf[..n].to_vec())?).await?;
            if n == 0 {
                break;
            }
        }
        tx.finish()?;
        Ok::<_, anyhow::Error>(())
    };
    let download = async {
        for seq in 0..u64::MAX {
            let b = keys.open(id, seq, read(&mut rx, 65552).await?)?;
            if b.is_empty() {
                break;
            }
            w.write_all(&b).await?;
        }
        w.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    };
    tokio::try_join!(upload, download)?;
    Ok(())
}
pub async fn tcp(ch: &Channel, listener: Option<TcpListener>, port: u16) -> Result<()> {
    tcp_mode(ch, listener, port, None).await
}
pub async fn tcp_mode(
    ch: &Channel,
    listener: Option<TcpListener>,
    port: u16,
    http_entry: Option<u16>,
) -> Result<()> {
    let mut jobs = JoinSet::new();
    let mut counter = 0u64;
    loop {
        let keys = ch.keys.clone();
        let c = ch.conn.clone();
        tokio::select! {
        _=ch.conn.closed()=>return Ok(()),
        Some(_)=jobs.join_next()=>{},
        job=async{
        if let Some(l)=&listener{
        let (tcp,_)=l.accept().await?;let (mut tx,rx)=c.open_bi().await?;
        tx.write_all(&[1]).await?;
        Ok::<_,anyhow::Error>((Some(tcp),(tx,rx)))
        }else{
        let (tx,mut rx)=c.accept_bi().await?;
        let mut tag=[0];rx.read_exact(&mut tag).await?;ensure!(tag==[1]);
        Ok((None,(tx,rx)))
        }
        },if jobs.len()<128=>{
        let (socket,stream)=job?;counter+=1;ensure!(counter<u32::MAX as u64);
        jobs.spawn(async move{
        let tcp=match socket{Some(t)=>t,None=>TcpStream::connect(local(port)).await?};
        tcp.set_nodelay(true)?;
        if let Some(entry)=http_entry{
            let (tunnel,proxy)=tokio::io::duplex(65536);
            tokio::try_join!(bridge(tunnel,stream,keys,counter),web::serve(proxy,tcp,entry,port))?;
            Ok(())
        }else{bridge(tcp,stream,keys,counter).await}
        });
        }
        }
    }
}
const DGRAM: u64 = u32::MAX as u64;
#[derive(Default)]
struct Replay {
    top: u64,
    seen: u128,
}
impl Replay {
    fn accept(&mut self, n: u64) -> bool {
        if n > self.top {
            let gap = n - self.top;
            self.seen = if gap >= 128 { 0 } else { self.seen << gap };
            self.top = n;
        }
        let age = self.top - n;
        if age >= 128 || self.seen & (1u128 << age) != 0 {
            return false;
        }
        self.seen |= 1u128 << age;
        true
    }
}
async fn emit(ch: &Channel, n: &mut u64, flow: u32, payload: &[u8]) -> Result<()> {
    let mtu = ch
        .conn
        .max_datagram_size()
        .context("QUIC datagrams unavailable")?
        .min(1150);
    let size = mtu.checked_sub(30).context("MTU")?;
    let parts = payload.len().div_ceil(size).max(1);
    for i in 0..parts {
        let mut msg = flow.to_be_bytes().to_vec();
        msg.push(i as u8);
        msg.push(parts as u8);
        msg.extend_from_slice(&payload[i * size..((i + 1) * size).min(payload.len())]);
        let mut frame = n.to_be_bytes().to_vec();
        frame.extend(ch.keys.seal(DGRAM, *n, msg)?);
        *n = n.checked_add(1).context("sequence exhausted")?;
        ch.conn.send_datagram_wait(frame.into()).await?;
    }
    Ok(())
}
type Parts = HashMap<u64, (Instant, u32, Vec<Option<Vec<u8>>>)>;
fn decode(
    ch: &Channel,
    replay: &mut Replay,
    parts: &mut Parts,
    buf: &[u8],
) -> Result<Option<(u32, Vec<u8>)>> {
    ensure!(buf.len() >= 30);
    let n = u64::from_be_bytes(buf[..8].try_into()?);
    let b = ch.keys.open(DGRAM, n, buf[8..].to_vec())?;
    if !replay.accept(n) {
        return Ok(None);
    }
    let flow = u32::from_be_bytes(b[..4].try_into()?);
    let (i, total) = (b[4] as usize, b[5] as usize);
    ensure!(i < total && total <= 64);
    if total == 1 {
        return Ok(Some((flow, b[6..].to_vec())));
    }
    let base = n.checked_sub(i as u64).context("fragment")?;
    parts.retain(|_, p| p.0.elapsed() < Duration::from_secs(2));
    if parts.len() >= 64 && !parts.contains_key(&base) {
        return Ok(None);
    }
    let slot = parts
        .entry(base)
        .or_insert_with(|| (Instant::now(), flow, vec![None; total]));
    ensure!(slot.1 == flow && slot.2.len() == total);
    slot.2[i] = Some(b[6..].to_vec());
    if slot.2.iter().any(Option::is_none) {
        return Ok(None);
    }
    let data = parts
        .remove(&base)
        .unwrap()
        .2
        .into_iter()
        .flatten()
        .flatten()
        .collect::<Vec<u8>>();
    ensure!(data.len() <= 65507);
    Ok(Some((flow, data)))
}
pub async fn udp(ch: &Channel, entry: Option<UdpSocket>, port: u16) -> Result<()> {
    udp_guarded(ch, entry, port, |_| ()).await
}
pub async fn udp_guarded<G: Send + 'static>(
    ch: &Channel,
    entry: Option<UdpSocket>,
    port: u16,
    guard: impl Fn(u16) -> G + Send,
) -> Result<()> {
    let mut seq = 0;
    let mut replay = Replay::default();
    let mut parts = Parts::new();
    let mut buf = vec![0; 65536];
    if let Some(socket) = entry {
        let mut flows = HashMap::<u32, (SocketAddr, Instant)>::new();
        let mut next = 0u32;
        loop {
            tokio::select! {
            packet=ch.conn.read_datagram()=>{
            if let Some((id,data))=decode(ch,&mut replay,&mut parts,&packet?)?{
            if let Some((to,ts))=flows.get_mut(&id){*ts=Instant::now();socket.send_to(&data,*to).await?;}
            }},
            r=socket.recv_from(&mut buf)=>{
            let(n,from)=r?;
            let id=if let Some((id,(_,ts)))=flows.iter_mut().find(|(_,v)|v.0==from){*ts=Instant::now();*id}
            else{flows.retain(|_,v|v.1.elapsed().as_secs()<90);if flows.len()>=256{continue}
            next=next.checked_add(1).context("flows")?;flows.insert(next,(from,Instant::now()));next};
            emit(ch,&mut seq,id,&buf[..n]).await?;
            }
            }
        }
    } else {
        let mut sockets = HashMap::<u32, Arc<UdpSocket>>::new();
        let mut jobs = JoinSet::new();
        let (sender, mut replies) = tokio::sync::mpsc::channel::<(u32, Vec<u8>)>(128);
        loop {
            tokio::select! {
            packet=ch.conn.read_datagram()=>{
            let Some((id,data))=decode(ch,&mut replay,&mut parts,&packet?)? else{continue};
            if !sockets.contains_key(&id){
            if sockets.len()>=256{continue}
            let socket=Arc::new(UdpSocket::bind(local(0)).await?);
            let permit=guard(socket.local_addr()?.port());socket.connect(local(port)).await?;sockets.insert(id,socket.clone());let reply=sender.clone();
            jobs.spawn(async move{
            let _permit=permit;let mut buf=vec![0;65536];
            while let Ok(Ok(n))=tokio::time::timeout(Duration::from_secs(90),socket.recv(&mut buf)).await{
            if reply.send((id,buf[..n].to_vec())).await.is_err(){break}
            }id});
            }
            sockets[&id].send(&data).await?;
            },
            Some((id,data))=replies.recv()=>emit(ch,&mut seq,id,&data).await?,
            Some(Ok(id))=jobs.join_next()=>{sockets.remove(&id);}
            }
        }
    }
}
