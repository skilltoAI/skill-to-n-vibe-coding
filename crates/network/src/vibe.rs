//! One authenticated RPC per QUIC stream. No loopback proxy or arbitrary destination.
use crate::link::{Channel, read, send};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};

const MAX: usize = 120 * 1024;
/// Keep a 5-minute overlap window for the replacement handshake.
pub fn needs_connection(
    now: u64,
    last_seen: u64,
    retry_after: u64,
    connected_at: Option<u64>,
) -> bool {
    now >= retry_after
        && now.saturating_sub(last_seen) < 15
        && connected_at.is_none_or(|t| now.saturating_sub(t) >= 86400 - 300)
}
pub struct Subscription {
    stream: quinn::RecvStream,
    keys: Arc<crate::link::Keys>,
    id: u64,
    seq: u64,
}
impl Subscription {
    pub async fn open(ch:&Channel,request:&Value)->Result<Self>{
        ensure!(ch.outgoing && request["op"]=="subscribe" && request["args"]["eventStream"]==true);
        let (mut tx,stream)=ch.conn.open_bi().await?;
        let id=tx.id().index()+1;
        let bytes=serde_json::to_vec(request)?;
        ensure!(bytes.len()<=MAX);
        tx.write_all(&id.to_be_bytes()).await?;
        send(&mut tx,&ch.keys.seal(id,0,bytes)?).await?;
        tx.finish()?;
        Ok(Self{stream,keys:ch.keys.clone(),id,seq:0})
    }
    pub async fn next(&mut self)->Result<Value>{
        let bytes=read(&mut self.stream,MAX+16).await?;
        let data=self.keys.open(self.id,self.seq,bytes)?;
        self.seq=self.seq.checked_add(1).ok_or_else(||anyhow::anyhow!("stream exhausted"))?;
        Ok(serde_json::from_slice(&data)?)
    }
}
pub async fn call(ch: &Channel, request: &Value) -> Result<Value> {
    ensure!(ch.outgoing);
    timeout(Duration::from_secs(25), async {
        let (mut tx, mut rx) = ch.conn.open_bi().await?;
        // Relay stream numbers may differ. Use the original initiator's unique index.
        let id = tx.id().index() + 1;
        let bytes = serde_json::to_vec(request)?;
        ensure!(bytes.len() <= MAX);
        tx.write_all(&id.to_be_bytes()).await?;
        send(&mut tx, &ch.keys.seal(id, 0, bytes)?).await?;
        tx.finish()?;
        let bytes = ch.keys.open(id, 0, read(&mut rx, MAX + 16).await?)?;
        Ok(serde_json::from_slice(&bytes)?)
    })
    .await?
}

#[derive(Default)]
struct Window {
    last: u64,
    bits: u128,
}
impl Window {
    fn accept(&mut self, n: u64) -> bool {
        if n == 0 || n > u32::MAX as u64 {
            return false;
        }
        if n > self.last {
            self.bits = self.bits.checked_shl((n - self.last) as u32).unwrap_or(0);
            self.last = n;
        }
        let Some(bit) = 1u128.checked_shl((self.last - n) as u32) else {
            return false;
        };
        if self.bits & bit != 0 {
            return false;
        }
        self.bits |= bit;
        true
    }
}

pub async fn serve<F, R>(ch: &Channel, handle: F) -> Result<()>
where
    F: Fn(Value) -> R + Send + Sync + 'static,
    R: Future<Output = Value> + Send + 'static,
{
    ensure!(!ch.outgoing);
    let handle = Arc::new(handle);
    let seen = Arc::new(Mutex::new(Window::default()));
    let mut jobs = JoinSet::new();
    let slots=Arc::new(tokio::sync::Semaphore::new(16));
    loop {
        tokio::select! {
            _=ch.conn.closed()=>return Ok(()),
            Some(_)=jobs.join_next()=>{},
            stream=ch.conn.accept_bi(),if jobs.len()<24=>{
                let (mut tx,mut rx)=stream?;
                let keys=ch.keys.clone();
                let seen=seen.clone();
                let handle=handle.clone();
                let slots=slots.clone();
                jobs.spawn(async move{
                    let (id,mut request)=timeout(Duration::from_secs(25),async {
                        let mut index=[0;8];
                        rx.read_exact(&mut index).await?;
                        let id=u64::from_be_bytes(index);
                        let bytes=keys.open(id,0,read(&mut rx,MAX+16).await?)?;
                        ensure!(seen.lock().unwrap().accept(id));
                        Ok::<_,anyhow::Error>((id,serde_json::from_slice::<Value>(&bytes)?))
                    }).await??;
                    let streaming=request["op"]=="subscribe" && request["args"]["eventStream"]==true;
                    let _slot=if streaming{Some(slots.try_acquire()?)}else{None};
                    for n in 0..u64::MAX {
                        let reply=timeout(Duration::from_secs(25),handle(request.clone())).await?;
                        let page=&reply["data"];
                        let mut bytes=serde_json::to_vec(&reply)?;
                        let oversized=bytes.len()>MAX;
                        if oversized {bytes=serde_json::to_vec(&json!({"error":"RESPONSE_TOO_LARGE"}))?;}
                        timeout(Duration::from_secs(12),send(&mut tx,&keys.seal(id,n,bytes)?)).await??;
                        if !streaming || oversized || !reply["error"].is_null() || !page["items"].is_array()
                            || (page["more"]!=true && matches!(page["state"].as_str(),Some("failed"|"completed"|"unknown"|"cancelled"))){break;}
                        if let Some(seq)=page["items"].as_array().and_then(|v|v.last()).and_then(|e|e["seq"].as_u64()){
                            ensure!(seq>request["args"]["afterSeq"].as_u64().unwrap_or(0));
                            request["args"]["afterSeq"]=json!(seq);
                        }
                    }
                    tx.finish()?;
                    Ok::<_,anyhow::Error>(())
                });
            }
        }
    }
}

#[test]
fn replay_window() {
    let mut w = Window::default();
    assert!(w.accept(2) && w.accept(1) && !w.accept(2) && w.accept(500) && !w.accept(3));
}
