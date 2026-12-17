//! Each business owns a QUIC connection. Only a direct ticket gets candidates.
//! Server-pinned QUIC protects transport. SPAKE2 authenticates both peers, including relay sessions.
use super::*;
use anyhow::{Context, bail};
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce},
    hmac,
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::time::timeout;

pub type Stream = (SendStream, RecvStream);
pub async fn send(s: &mut SendStream, b: &[u8]) -> Result<()> {
    ensure!(b.len() <= 131072);
    s.write_all(&(b.len() as u32).to_be_bytes()).await?;
    s.write_all(b).await?;
    Ok(())
}
pub async fn read(r: &mut RecvStream, max: usize) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!(len <= max, "frame too large");
    let mut data = vec![0; len];
    r.read_exact(&mut data).await?;
    Ok(data)
}
pub fn endpoint(bind: SocketAddr) -> Result<(Endpoint, String)> {
    let cert = rcgen::generate_simple_self_signed(vec!["snv.local".into()])?;
    let der = cert.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    let mut server = quinn::ServerConfig::with_single_cert(vec![der.clone()], key.into())?;
    server.migration(false);
    let mut cfg = transport();
    // Keep the first probe timeout short on lossy international paths.
    Arc::get_mut(&mut cfg)
        .unwrap()
        .initial_rtt(Duration::from_millis(150));
    server.transport_config(cfg);
    Ok((Endpoint::server(server, bind)?, hex::encode(der)))
}
fn transport() -> Arc<quinn::TransportConfig> {
    let mut cfg = quinn::TransportConfig::default();
    cfg.keep_alive_interval(Some(Duration::from_secs(3)));
    cfg.max_idle_timeout(Some(Duration::from_secs(15).try_into().unwrap()));
    cfg.max_concurrent_uni_streams(0u32.into());
    cfg.max_concurrent_bidi_streams(128u32.into());
    Arc::new(cfg)
}
async fn dial(ep: &Endpoint, addr: SocketAddr, cert: &str) -> Result<Connection> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(hex::decode(cert)?))?;
    let mut cfg = quinn::ClientConfig::with_root_certificates(Arc::new(roots))?;
    cfg.transport_config(transport());
    Ok(ep.connect_with(cfg, addr, "snv.local")?.await?)
}
#[derive(Serialize, Deserialize)]
pub struct Join {
    pub id: String,
    pub token: String,
    pub cert: String,
    pub local: SocketAddr,
    #[serde(default)]
    pub bidirectional: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Pair {
    pub remote: SocketAddr,
    pub local: SocketAddr,
    pub cert: String,
    pub direct: bool,
    #[serde(default)]
    pub bidirectional: bool,
}

pub struct Channel {
    pub ep: Endpoint,
    pub conn: Connection,
    pub outgoing: bool,
    pub keys: Arc<Keys>,
    pub info: Vec<u8>,
    pub grant: String,
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"end");
        self.ep.close(0u32.into(), b"end")
    }
}
pub struct Keys {
    tx: LessSafeKey,
    rx: LessSafeKey,
}
impl Keys {
    fn new(k: &[u8], out: bool) -> Self {
        let key = |side: bool| {
            let h = hmac::sign(
                &hmac::Key::new(hmac::HMAC_SHA256, k),
                if side { b"request" } else { b"response" },
            );
            LessSafeKey::new(aead::UnboundKey::new(&aead::CHACHA20_POLY1305, h.as_ref()).unwrap())
        };
        Self {
            tx: key(out),
            rx: key(!out),
        }
    }
    fn nonce(stream: u64, count: u64) -> Result<Nonce> {
        let mut n = [0; 12];
        n[..4].copy_from_slice(&u32::try_from(stream)?.to_be_bytes());
        n[4..].copy_from_slice(&count.to_be_bytes());
        Ok(Nonce::assume_unique_for_key(n))
    }
    pub fn seal(&self, id: u64, n: u64, mut data: Vec<u8>) -> Result<Vec<u8>> {
        self.tx
            .seal_in_place_append_tag(Self::nonce(id, n)?, Aad::empty(), &mut data)
            .map_err(|_| anyhow::anyhow!("seal"))?;
        Ok(data)
    }
    pub fn open(&self, id: u64, n: u64, mut data: Vec<u8>) -> Result<Vec<u8>> {
        let len = self
            .rx
            .open_in_place(Self::nonce(id, n)?, Aad::empty(), &mut data)
            .map_err(|_| anyhow::anyhow!("authentication failed"))?
            .len();
        data.truncate(len);
        Ok(data)
    }
}
pub async fn connect(
    addr: SocketAddr,
    cert: &str,
    t: &Ticket,
    out: bool,
    password: &str,
    info: &[u8],
) -> Result<Channel> {
    let bind: SocketAddr = if addr.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    }
    .parse()?;
    let (ep, der) = endpoint(bind)?;
    let probe = std::net::UdpSocket::bind(bind)?;
    probe.connect(addr)?;
    let local = SocketAddr::new(probe.local_addr()?.ip(), ep.local_addr()?.port());
    let rendezvous = dial(&ep, addr, cert)
        .await
        .context("无法连接东京 UDP 协调节点")?;
    let (mut tx, mut rx) = rendezvous.open_bi().await?;
    send(
        &mut tx,
        &serde_json::to_vec(&Join {
            id: t.id.clone(),
            token: t.token.clone(),
            cert: der,
            local,
            bidirectional: true,
        })?,
    )
    .await?;
    let p: Pair = serde_json::from_slice(&read(&mut rx, 4096).await?)?;
    ensure!(p.direct == (t.request.route == "direct"), "route mismatch");
    let (conn, (mut s, mut r)) = if p.direct {
        // Either NAT may permit only one direction. Only the requesting device
        // opens a stream, so both ends agree on exactly one winning connection.
        let target = p.remote;
        let inbound = async {
            loop {
                let incoming = ep.accept().await.context("endpoint stopped")?;
                if incoming.remote_address().ip() != target.ip() {
                    incoming.ignore();
                    continue;
                }
                let c = incoming.await?;
                let stream = if out {
                    // Prefer the pinned outgoing connection if both paths work.
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    c.open_bi().await?
                } else {
                    c.accept_bi().await?
                };
                return Ok::<_, anyhow::Error>((c, stream));
            }
        };
        let outbound = async {
            let c = dial(&ep, target, &p.cert).await?;
            let stream = if out {
                c.open_bi().await?
            } else {
                c.accept_bi().await?
            };
            Ok::<_, anyhow::Error>((c, stream))
        };
        tokio::pin!(inbound, outbound);
        tokio::select! {
            r=&mut inbound, if !out || p.bidirectional=>match r{
                Ok(v)=>v,Err(_) => outbound.await.context("P2P outgoing")?
            },
            r=&mut outbound=>match r{
                Ok(v)=>v,Err(e) if out && !p.bidirectional=>return Err(e.context("P2P failed")),
                Err(_)=>inbound.await.context("P2P incoming")?
            }
        }
    } else {
        let stream = if out {
            rendezvous.open_bi().await?
        } else {
            rendezvous.accept_bi().await?
        };
        (rendezvous.clone(), stream)
    };
    let binding = t.binding()?;
    let a = Identity::new(binding.as_bytes());
    let b = Identity::new(b"skillto-n-vibe/v1");
    let pass = Password::new(password.as_bytes());
    let (pake, msg) = if out {
        Spake2::<Ed25519Group>::start_a(&pass, &a, &b)
    } else {
        Spake2::<Ed25519Group>::start_b(&pass, &a, &b)
    };
    send(&mut s, &msg).await?;
    let shared = pake
        .finish(&read(&mut r, 128).await?)
        .map_err(|_| anyhow::anyhow!("invalid handshake"))?;
    let keys = Arc::new(Keys::new(&shared, out));
    let peer = if out {
        send(&mut s, &keys.seal(0, 0, vec![])?).await?;
        keys.open(
            0,
            0,
            read(&mut r, 4096)
                .await
                .context("等待对端验证和中继授权时连接中断")?,
        )?
    } else {
        if !keys
            .open(0, 0, read(&mut r, 64).await?)
            .context("口令验证未通过，请确认双方口令及权限类型一致")?
            .is_empty()
        {
            bail!("unexpected confirmation")
        }
        send(&mut s, &keys.seal(0, 0, info.to_vec())?).await?;
        vec![]
    };
    s.finish()?;
    if p.direct {
        // Revocation travels over the authenticated coordination connection, never over the media path.
        let c = conn.clone();
        tokio::spawn(async move {
            tokio::select! {_ =rendezvous.closed()=>c.close(1u32.into(),b"revoked"),_=c.closed()=>rendezvous.close(0u32.into(),b"done")}
        });
    }
    let grant = hex::encode(
        hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, &shared),
            t.key().as_bytes(),
        )
        .as_ref(),
    );
    Ok(Channel {
        ep,
        conn,
        outgoing: out,
        keys,
        info: peer,
        grant,
    })
}

pub async fn bounded(
    addr: SocketAddr,
    cert: &str,
    t: &Ticket,
    out: bool,
    password: &str,
    info: &[u8],
) -> Result<Channel> {
    timeout(
        Duration::from_secs(20),
        connect(addr, cert, t, out, password, info),
    )
    .await
    .context("20 秒内未完成设备握手")?
}
