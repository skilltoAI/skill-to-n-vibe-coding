use anyhow::{Result, ensure};
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
    header::{HOST, LOCATION, ORIGIN, REFERER, UPGRADE},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::sync::Arc;
use tokio::{io::DuplexStream, net::TcpStream, sync::Mutex};

fn authority(host: &str, port: u16) -> String {
    if port == 80 {
        host.to_string()
    } else {
        format!("{host}:{port}")
    }
}
fn change(value: &str, from: &str, to: &str) -> Option<String> {
    let rest = value.strip_prefix("http://")?.strip_prefix(from)?;
    (rest.is_empty() || rest.starts_with(['/', '?', '#'])).then(|| format!("http://{to}{rest}"))
}
fn rewrite<B>(r: &mut Request<B>, entry: u16, port: u16) -> Result<(String, String)> {
    ensure!(
        r.uri().authority().is_none()
            && r.uri().scheme().is_none()
            && r.method() != hyper::Method::CONNECT
    );
    let h = r.headers_mut();
    ensure!(h.get_all(HOST).iter().count() == 1);
    let external = h[HOST].to_str()?.to_owned();
    ensure!(
        ["localhost", "127.0.0.1"]
            .iter()
            .any(|host| authority(host, entry) == external)
    );
    let internal = authority("127.0.0.1", port);
    for k in [ORIGIN, REFERER] {
        ensure!(h.get_all(&k).iter().count() <= 1);
        if let Some(v) = h.get(&k) {
            let v = change(v.to_str()?, &external, &internal)
                .ok_or_else(|| anyhow::anyhow!("invalid origin"))?;
            h.insert(k, v.parse()?);
        }
    }
    if let Some(v) = h.get(UPGRADE) {
        ensure!(v.as_bytes().eq_ignore_ascii_case(b"websocket") && h.contains_key(ORIGIN))
    }
    for k in [
        "forwarded",
        "x-forwarded-host",
        "x-forwarded-proto",
        "x-forwarded-port",
        "x-real-ip",
    ] {
        h.remove(k);
    }
    h.insert(HOST, internal.parse()?);
    Ok((external, internal))
}
type Body = UnsyncBoxBody<Bytes, hyper::Error>;
pub(super) async fn serve(
    socket: DuplexStream,
    server: TcpStream,
    entry: u16,
    port: u16,
) -> Result<()> {
    let (sender, conn) =
        hyper::client::conn::http1::handshake::<_, Incoming>(TokioIo::new(server)).await?;
    let sender = Arc::new(Mutex::new(sender));
    let service = service_fn(move |mut req: Request<Incoming>| {
        let sender = sender.clone();
        async move {
            let Ok((ext, int)) = rewrite(&mut req, entry, port) else {
                let body: Body = Full::new(Bytes::from_static(b"Invalid mapping host or origin"))
                    .map_err(|e| match e {})
                    .boxed_unsync();
                return Ok::<_, hyper::Error>(Response::builder().status(403).body(body).unwrap());
            };
            let upgraded = req
                .headers()
                .contains_key(UPGRADE)
                .then(|| hyper::upgrade::on(&mut req));
            let mut tx = sender.lock().await;
            tx.ready().await?;
            let mut res = tx.send_request(req).await?;
            if let Some(loc) = res
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| change(v, &int, &ext))
                .and_then(|s| s.parse().ok())
            {
                res.headers_mut().insert(LOCATION, loc);
            }
            if let Some(a) = upgraded.filter(|_| res.status() == 101) {
                let b = hyper::upgrade::on(&mut res);
                tokio::spawn(async move {
                    if let Ok((a, b)) = tokio::try_join!(a, b) {
                        let _ = tokio::io::copy_bidirectional(
                            &mut TokioIo::new(a),
                            &mut TokioIo::new(b),
                        )
                        .await;
                    }
                });
            }
            Ok(res.map(|b| b.boxed_unsync()))
        }
    });
    tokio::try_join!(
        conn.with_upgrades(),
        hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(socket), service)
            .with_upgrades()
    )?;
    Ok(())
}
#[test]
fn same_origin_only() {
    let mut req = Request::builder()
        .header(HOST, "127.0.0.1:8089")
        .header(ORIGIN, "http://127.0.0.1:8089")
        .header(REFERER, "http://127.0.0.1:8089/ui")
        .body(())
        .unwrap();
    let (ext, int) = rewrite(&mut req, 8089, 8080).unwrap();
    assert_eq!(req.headers()[HOST], "127.0.0.1:8080");
    assert_eq!(req.headers()[ORIGIN], "http://127.0.0.1:8080");
    assert_eq!(
        change("http://127.0.0.1:8080/login", &int, &ext).unwrap(),
        "http://127.0.0.1:8089/login"
    );
    for origin in ["http://127.0.0.1:80890", "http://evil.invalid", "null"] {
        let mut r = Request::builder()
            .header(HOST, &ext)
            .header(ORIGIN, origin)
            .body(())
            .unwrap();
        assert!(rewrite(&mut r, 8089, 8080).is_err());
    }
}
#[tokio::test]
#[ignore = "opt-in local Studio check"]
async fn studio() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut client, proxy) = tokio::io::duplex(65536);
    let s = TcpStream::connect("127.0.0.1:8080").await.unwrap();
    let task = tokio::spawn(serve(proxy, s, 8089, 8080));
    client.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8089\r\nOrigin: http://127.0.0.1:8089\r\nConnection: close\r\n\r\n").await.unwrap();
    let mut b = [0; 128];
    let n = tokio::time::timeout(std::time::Duration::from_secs(5), client.read(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert!(b[..n].starts_with(b"HTTP/1.1 401") || b[..n].starts_with(b"HTTP/1.1 200"));
    task.abort();
}
