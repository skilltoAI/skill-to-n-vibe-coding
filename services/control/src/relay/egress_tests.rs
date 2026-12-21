//! Exercise the real rendezvous protocol without ever sending a packet off loopback.
use super::*;
use quinn::{
    AsyncUdpSocket, Runtime, UdpPoller,
    udp::{RecvMeta, Transmit},
};
use std::{
    io::{self, IoSliceMut},
    pin::Pin,
    task::{Context as Cx, Poll},
};

#[derive(Debug)]
struct SimulatedExits(Arc<dyn AsyncUdpSocket>);
impl AsyncUdpSocket for SimulatedExits {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        self.0.clone().create_io_poller()
    }
    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
    fn try_send(&self, packet: &Transmit) -> io::Result<()> {
        let mut tx = packet.clone();
        tx.destination.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
        self.0.try_send(&tx)
    }
    fn poll_recv(
        &self,
        cx: &mut Cx,
        bufs: &mut [IoSliceMut<'_>],
        meta: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        let n = std::task::ready!(self.0.poll_recv(cx, bufs, meta))?;
        for m in &mut meta[..n] {
            let octet = (m.addr.port() % 200 + 1) as u8;
            m.addr
                .set_ip(std::net::Ipv4Addr::new(11, 10, 1, octet).into());
        }
        Poll::Ready(Ok(n))
    }
}

#[tokio::test]
async fn paired_egress_candidates() -> Result<()> {
    let db = crate::tests::setup();
    let (a, b) = {
        let mut d = db.lock().unwrap();
        let a: Ticket = serde_json::from_value(d.call(
            "a",
            "start",
            &json!({"target":"100000002","kind":"desktop","credential":"desk","route":"direct"}),
        )?)?;
        let b = d.live[&a.id].b.clone();
        (a, b)
    };
    let key = rcgen::generate_simple_self_signed(vec!["snv.local".into()])?;
    let der = key.cert.der().clone();
    let cfg = quinn::ServerConfig::with_single_cert(
        vec![der.clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
    )?;
    let rt = Arc::new(quinn::TokioRuntime);
    let sock = rt.wrap_udp_socket(std::net::UdpSocket::bind("127.0.0.1:0")?)?;
    let server = Endpoint::new_with_abstract_socket(
        Default::default(),
        Some(cfg),
        Arc::new(SimulatedExits(sock)),
        rt,
    )?;
    let addr = server.local_addr()?;
    tokio::spawn(serve(server, db.clone()));
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der)?;
    let cfg = quinn::ClientConfig::with_root_certificates(Arc::new(roots))?;
    let dial = || async {
        let ep = Endpoint::client("127.0.0.1:0".parse()?)?;
        let c = ep.connect_with(cfg.clone(), addr, "snv.local")?.await?;
        Ok::<_, anyhow::Error>((ep, c))
    };
    let join = |t: Ticket| async move {
        let (ep, c) = dial().await?;
        let (mut tx, mut rx) = c.open_bi().await?;
        let join = Join {
            id: t.id,
            token: t.token,
            local: ep.local_addr()?,
            cert: "fixture".into(),
            lan: Some(vec![]),
            punch: true,
            bidirectional: true,
        };
        send(&mut tx, &serde_json::to_vec(&join)?).await?;
        let pair: Pair = serde_json::from_slice(&read(&mut rx, 4096).await?)?;
        ensure!(pair.direct && pair.punch);
        Ok::<_, anyhow::Error>((ep, c, pair))
    };
    let probe = |token: String| {
        let id = a.id.clone();
        async move {
            let (_ep, c) = dial().await?;
            let (mut tx, mut rx) = c.open_bi().await?;
            let msg = format!("snv-egress-1 {}", serde_json::to_string(&(id, token))?);
            send(&mut tx, msg.as_bytes()).await?;
            ensure!(read(&mut rx, 8).await? == b"ok");
            Ok::<_, anyhow::Error>(())
        }
    };
    let exchange = |c: Conn, port: u16| async move {
        let (mut tx, mut rx) = c.open_bi().await?;
        send(&mut tx, &serde_json::to_vec(&[port])?).await?;
        let peer: link::punch::Candidates = serde_json::from_slice(&read(&mut rx, 1024).await?)?;
        peer.validate()?;
        Ok::<_, anyhow::Error>(peer)
    };
    timeout(Duration::from_secs(6), async {
        let ((_ea, ca, pa), (_eb, cb, pb)) = tokio::try_join!(join(a.clone()), join(b.clone()))?;
        assert!(probe("wrong".into()).await.is_err());
        probe(a.token.clone()).await?;
        let observed = db.lock().unwrap().live[&a.id].punch.as_ref().unwrap().ips[1][0];
        let (x, y) = tokio::try_join!(exchange(ca.clone(), 45001), exchange(cb.clone(), 45002))?;
        assert_eq!(x.ports, [45002]);
        assert_eq!(y.ports, [45001]);
        assert_eq!(x.ips.len(), 1);
        assert_eq!(x.ips[0], pa.remote.ip());
        assert_eq!(y.ips[0], pb.remote.ip());
        assert!(y.ips.contains(&observed));
        assert!(probe(a.token.clone()).await.is_err());
        db.lock().unwrap().stop(&a.id, "revoked")?;
        tokio::join!(ca.closed(), cb.closed());
        Ok::<_, anyhow::Error>(())
    })
    .await?
}
