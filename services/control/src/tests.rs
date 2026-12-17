use super::*;
use network::agent;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    time::{Duration, timeout},
};
fn setup() -> Shared {
    let mut d = Db::new(
        Connection::open_in_memory().unwrap(),
        hash("admin"),
        String::new(),
        String::new(),
    )
    .unwrap();
    for (id, sub) in [("100000001", "a"), ("100000002", "b")] {
        d.sql
            .execute(
                "INSERT INTO users(sub,name,enabled,policy,cap) VALUES(?,?,1,4095,5000000000)",
                (sub, sub),
            )
            .unwrap();
        d.sql.execute("INSERT INTO devices(id,sub,public_key,name,approved,policy,cap) VALUES(?,?,?,?,1,4095,2000000000)",(id,sub,sub,sub)).unwrap();
        d.auth.insert(
            hash(sub),
            Login {
                sub: sub.into(),
                device: id.into(),
                expires: now() + 300,
            },
        );
    }
    Arc::new(Mutex::new(d))
}
fn tickets(
    db: &Shared,
    route: &str,
    reverse: bool,
    proto: &str,
    port: u16,
    entry: u16,
) -> (Ticket, Ticket) {
    let mut d = db.lock().unwrap();
    let service=d.call(if reverse{"a"}else{"b"},"publish",&json!({"name":"echo","protocol":proto,"port":port,"grantee":if reverse{"100000002"}else{"100000001"}})).unwrap();
    let a:Ticket=serde_json::from_value(d.call("a","start",&json!({"target":"100000002","kind":if reverse{"reverse"}else{"forward"},"route":route,"confirm":route=="relay","service":service["id"],"entry":entry})).unwrap()).unwrap();
    let b = d.live[&a.id].b.clone();
    (a, b)
}
#[test]
fn deny() {
    let d = setup();
    let mut db = d.lock().unwrap();
    let mut req = json!({"target":"100000002","route":"relay","kind":"desktop"});
    assert!(db.call("a", "start", &req).is_err());
    req["confirm"] = json!(true);
    let res = db.call("a", "start", &req).unwrap();
    assert_eq!(db.live.len(), 1);
    assert!(db.call("a", "admin-overview", &json!({})).is_err());
    db.call(
        "admin",
        "admin-policy",
        &json!({"id":"100000002","type":"device","enabled":true,"cap":1,"policy":LOGIN}),
    )
    .unwrap();
    assert!(!db.live.contains_key(res["id"].as_str().unwrap()));
    assert!(db.call("a", "start", &req).is_err());
}
#[test]
fn billing() {
    let db = setup();
    let d = db.lock().unwrap();
    for (i, n) in [35_000_000i64, 64_999_999, 1, 100_000_000_000]
        .into_iter()
        .enumerate()
    {
        let id = i.to_string();
        d.sql
            .execute(
                "INSERT INTO holds(id,sub,points,state,bytes) VALUES(?,'a',1000,'active',?)",
                (&id, n),
            )
            .unwrap();
        wallet::finalize(&d.sql, &id).unwrap();
        let used: i64 = d
            .sql
            .query_row("SELECT sum(used) FROM holds", [], |r| r.get(0))
            .unwrap();
        assert_eq!(used, [0, 0, 1, 1001][i]);
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_quic() {
    // Local isolated platform records reservations. No outbound requests.
    let http = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", http.local_addr().unwrap());
    let app = Router::new()
        .route(
            "/balance",
            get(|| async { Json(json!({"success":true,"data":{"available_points":10}})) }),
        )
        .route(
            "/reservations",
            post(|Json(v): Json<V>| async move {
                Json(json!({"success":true,"data":{"points":v["points"],"reservation_id":"test"}}))
            }),
        );
    tokio::spawn(async move { axum::serve(http, app).await.unwrap() });
    wallet::test_platform(url);
    let db = setup();
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = ep.local_addr().unwrap();
    tokio::spawn(relay::serve(ep, db.clone()));
    for route in ["direct", "relay"] {
        for reverse in [false, true] {
            for udp in [false, true] {
                let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let tcp_in = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let udp_in = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let (p, e) = if udp {
                    (socket.local_addr().unwrap(), udp_in.local_addr().unwrap())
                } else {
                    (tcp.local_addr().unwrap(), tcp_in.local_addr().unwrap())
                };
                let (a, b) = tickets(
                    &db,
                    route,
                    reverse,
                    if udp { "udp" } else { "tcp" },
                    p.port(),
                    e.port(),
                );
                println!("testing {route} reverse={reverse},udp={udp}");
                let (x, y) = tokio::try_join!(
                    link::bounded(addr, &cert, &a, true, "password", b""),
                    link::bounded(addr, &cert, &b, false, "password", b"ok")
                )
                .unwrap();
                assert_eq!(x.info, b"ok");
                let (local, remote) = if reverse { (y, x) } else { (x, y) };
                let payload = vec![42u8; if udp { 16000 } else { 2_000_000 }];
                let run = async {
                    if udp {
                        let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                        let mut buf = vec![0; 65536];
                        s.send_to(&payload, e).await.unwrap();
                        let (n, from) = socket.recv_from(&mut buf).await.unwrap();
                        assert_eq!(&buf[..n], payload);
                        socket.send_to(&buf[..n], from).await.unwrap();
                        let (n, _) = s.recv_from(&mut buf).await.unwrap();
                        assert_eq!(&buf[..n], payload);
                    } else {
                        let mut s = TcpStream::connect(e).await.unwrap();
                        let (mut dest, _) = tcp.accept().await.unwrap();
                        let mut b = vec![];
                        let ((), _) = tokio::join!(
                            async {
                                s.write_all(&payload).await.unwrap();
                                s.shutdown().await.unwrap()
                            },
                            dest.read_to_end(&mut b)
                        );
                        assert_eq!(b.len(), payload.len());
                        assert!(b == payload);
                        dest.write_all(b"return").await.unwrap();
                        dest.shutdown().await.unwrap();
                        b.clear();
                        s.read_to_end(&mut b).await.unwrap();
                        assert_eq!(b, b"return");
                    }
                };
                let bridges = async {
                    if udp {
                        tokio::try_join!(
                            agent::udp(&local, Some(udp_in), 0),
                            agent::udp(&remote, None, p.port())
                        )
                    } else {
                        tokio::try_join!(
                            agent::tcp(&local, Some(tcp_in), 0),
                            agent::tcp(&remote, None, p.port())
                        )
                    }
                };
                tokio::select! {r=timeout(Duration::from_secs(6),run)=>r.unwrap(),e=bridges=>panic!("bridge: {e:?}")}
                let mut d = db.lock().unwrap();
                d.stop(&a.id, "test").unwrap();
                let total: i64 = d
                    .sql
                    .query_row(
                        "SELECT sent+received FROM sessions WHERE id=?",
                        [&a.id],
                        |r| r.get(0),
                    )
                    .unwrap();
                if route == "direct" {
                    assert_eq!(total, 0);
                } else {
                    assert!(total >= payload.len() as i64);
                }
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn encrypted_resume() {
    use network::transfer::{Files, root};
    use std::io::Write;
    let db = setup();
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = ep.local_addr().unwrap();
    tokio::spawn(relay::serve(ep, db.clone()));
    let (a, b) = {
        let mut d = db.lock().unwrap();
        let ticket: Ticket = serde_json::from_value(
            d.call(
                "a",
                "start",
                &json!({"target":"100000002","kind":"files","route":"direct"}),
            )
            .unwrap(),
        )
        .unwrap();
        let b = d.live[&ticket.id].b.clone();
        (ticket, b)
    };
    let (x, y) = tokio::try_join!(
        link::bounded(addr, &cert, &a, true, "long test pass", b""),
        link::bounded(addr, &cert, &b, false, "long test pass", b"")
    )
    .unwrap();
    let l = tempfile::tempdir().unwrap();
    let r = tempfile::tempdir().unwrap();
    let local = root(l.path()).unwrap();
    let remote = root(r.path()).unwrap();
    let mut source = remote.create("sample").unwrap();
    let size = if std::env::var_os("SNV_LARGE_TEST").is_some() {
        1_073_741_824
    } else {
        2_097_152
    };
    source.set_len(size).unwrap();
    source.write_all(b"sample").unwrap();
    drop(source);
    local.write("copy.snv-part", b"sample").unwrap();
    let client = Files::new(x, false);
    let server = Files::new(y, false);
    let serve = tokio::spawn(async move { server.serve(&remote).await });
    let v = client
        .request(&local, json!({"op":"list","path":"."}))
        .await
        .unwrap();
    assert_eq!(v["files"][0]["name"], "sample");
    let result = timeout(
        Duration::from_secs(240),
        client.request(
            &local,
            json!({"op":"download","path":"sample","local":"copy"}),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result["size"], size);
    let (hash, _) = transfer::file_op(&local, &json!({"op":"hash","path":"copy"}), false).unwrap();
    assert_eq!(hash, result);
    println!("verified {result}");
    assert!(
        client
            .request(&local, json!({"op":"delete","path":"sample"}))
            .await
            .is_err()
    );
    assert!(transfer::file_op(&local, &json!({"op":"read","path":"../hidden"}), false).is_err());
    serve.abort();
}
#[tokio::test]
async fn wrong_password_and_unpublished() {
    let db = setup();
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = ep.local_addr().unwrap();
    tokio::spawn(relay::serve(ep, db.clone()));
    let (a, b) = tickets(&db, "direct", false, "tcp", 8080, 18080);
    assert!(agent::ports(&b, false, &[]).is_err());
    let r = tokio::try_join!(
        link::bounded(addr, &cert, &a, true, "wrong password", b""),
        link::bounded(addr, &cert, &b, false, "right password", b"")
    );
    assert!(r.is_err());
    let mut d = db.lock().unwrap();
    d.call("b", "unpublish", &json!({"id":b.request.service}))
        .unwrap();
    assert!(d.validate(&a.src, &a.request).is_err());
}
