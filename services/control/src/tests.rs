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
    let a:Ticket=serde_json::from_value(d.call("a","start",&json!({"target":"100000002","kind":if reverse{"reverse"}else{"forward"},"route":route,"confirm":route=="relay","service":service["id"],"entry":entry,"remember":reverse,"limit":if reverse && route=="relay" {100_000_000_000_000u64}else{0}})).unwrap()).unwrap();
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
fn recover_once_after_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("restore.sqlite");
    let open = || {
        Db::new(
            Connection::open(&file).unwrap(),
            hash("admin"),
            String::new(),
            String::new(),
        )
        .unwrap()
    };
    {
        let db = open();
        db.sql
            .execute_batch(
                "INSERT INTO users(sub,name,tail) VALUES('u','user',50000001);
            INSERT INTO holds(id,sub,points,state,bytes) VALUES('first','u',1,'active',49999999);
            INSERT INTO holds(id,sub,points,state) VALUES('second','u',1,'creating');",
            )
            .unwrap();
    }
    for _ in 0..2 {
        let db = open();
        let r=db.sql.query_row("SELECT used,tail FROM holds JOIN users USING(sub) WHERE id='first' AND state='settle'",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap();
        assert_eq!(r, (1, 0));
        assert_eq!(
            db.sql
                .query_row("SELECT state FROM holds WHERE id='second'", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "unknown"
        );
    }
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
                Json(json!({"success":true,"data":{"points":v["points"],"reservation_id":v["idempotency_key"]}}))
            }),
        )
        .route("/settlements",post(|Json(v):Json<V>|async move{
            assert_eq!(v["idempotency_key"],format!("s-{}",v["reservation_id"].as_str().unwrap()));
            Json(json!({"success":true,"data":{"reservation_id":v["reservation_id"],"points":v["points"]}}))
        }))
        .route("/releases",post(|Json(v):Json<V>|async move{
            assert_eq!(v["idempotency_key"],format!("r-{}",v["reservation_id"].as_str().unwrap()));
            Json(json!({"success":true,"data":{"reservation_id":v["reservation_id"]}}))
        }));
    tokio::spawn(async move { axum::serve(http, app).await.unwrap() });
    wallet::test_platform(url);
    let db = setup();
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = ep.local_addr().unwrap();
    tokio::spawn(relay::serve(ep, db.clone()));
    for route in ["direct", "relay"] {
        // Exercise the actual nested desktop QUIC handshake, not only UDP echo.
        let (broker, fp) = local_broker::start().unwrap();
        let port = broker.parse::<std::net::SocketAddr>().unwrap().port();
        let local = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let cfg = airhand_link::net::LinkConfig::new(
            &local.local_addr().unwrap().to_string(),
            &fp,
            "test",
            "test",
        )
        .unwrap();
        let (a, b) = {
            let mut d = db.lock().unwrap();
            let a:Ticket=serde_json::from_value(d.call("a","start",&json!({"target":"100000002","kind":"desktop","credential":"desk","route":route,"confirm":route=="relay"})).unwrap()).unwrap();
            let b = d.live[&a.id].b.clone();
            (a, b)
        };
        {
            let (x, y) = tokio::try_join!(
                link::bounded(addr, &cert, &a, true, "test", b""),
                link::bounded(addr, &cert, &b, false, "test", b"ok")
            )
            .unwrap();
            tokio::select! {
                r=timeout(Duration::from_secs(9),airhand_link::net::connect_signal(&cfg,airhand_proto::Role::Controller,None))=>{r.unwrap().unwrap();},
                e=agent::udp(&x,Some(local),0)=>panic!("controller: {e:?}"),
                e=agent::udp_guarded(&y,None,port,|p|airhand_link::enterprise::grant(p,false))=>panic!("host: {e:?}")
            }
        }
        db.lock().unwrap().stop(&a.id, "test").unwrap();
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
    // Use the desktop bridge on a real relay with synthetic datagrams, without capturing a screen.
    let (a, b) = {
        let mut d = db.lock().unwrap();
        let a: Ticket = serde_json::from_value(
            d.call(
                "a",
                "start",
                &json!({
                    "kind":"desktop","target":"100000002","route":"relay","confirm":true
                }),
            )
            .unwrap(),
        )
        .unwrap();
        let b = d.live[&a.id].b.clone();
        (a, b)
    };
    let (x, y) = tokio::try_join!(
        link::bounded(addr, &cert, &a, true, "desktop test", b""),
        link::bounded(addr, &cert, &b, false, "desktop test", b"pair")
    )
    .unwrap();
    let input = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let entry = input.local_addr().unwrap();
    let output = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let remote = output.local_addr().unwrap().port();
    let run = async {
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.send_to(b"input", entry).await.unwrap();
        let mut buf = [0u8; 2048];
        let (n, from) = output.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"input");
        output.send_to(&[42; 1280], from).await.unwrap();
        let (n, _) = client.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &[42; 1280]);
    };
    tokio::select! {
        r=timeout(Duration::from_secs(5),run)=>r.unwrap(),
        r=agent::udp_guarded(&x,Some(input),0,|_|())=>panic!("{r:?}"),
        r=agent::udp_guarded(&y,None,remote,|_|())=>panic!("{r:?}"),
    }
    {
        let mut d = db.lock().unwrap();
        d.stop(&a.id, "complete").unwrap();
        let report = d.admin("overview", &json!({})).unwrap();
        let desktops: Vec<_> = report["totals"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["kind"] == "desktop")
            .collect();
        assert_eq!(desktops.len(), 1);
        assert_eq!(desktops[0]["sub"], "a");
        assert!(desktops[0]["bytes"].as_u64().unwrap() >= 1285);
    }
    // Both devices of the same user race for one shared quota. Exactly one fits.
    let db = setup();
    let (first, _) = tickets(&db, "relay", false, "tcp", 8080, 18080);
    let (second, _) = tickets(&db, "relay", false, "tcp", 8081, 18081);
    {
        let mut d = db.lock().unwrap();
        d.sql.execute_batch("UPDATE users SET cap=100000000 WHERE sub='a';
        INSERT INTO devices(id,sub,public_key,name,approved,policy,cap) VALUES('100000003','a','third','third',1,4095,100000000);").unwrap();
        d.live.get_mut(&second.id).unwrap().a.src = "100000003".into();
    }
    let handles = [first.id, second.id].map(|sid| {
        let d = db.clone();
        tokio::task::spawn_blocking(move || wallet::allocate(&d, &sid))
    });
    let mut success = 0;
    for h in handles {
        success += h.await.unwrap().is_ok() as u8;
    }
    assert_eq!(success, 1);
    {
        let mut d = db.lock().unwrap();
        let id = d
            .live
            .iter()
            .find(|(_, l)| l.allocation.is_some())
            .unwrap()
            .0
            .clone();
        let a = d.live.get_mut(&id).unwrap().allocation.as_mut().unwrap();
        assert_eq!(a.total, UNIT);
        a.sent = UNIT;
        d.stop(&id, "complete").unwrap();
    }
    tokio::task::spawn_blocking(move || {
        for _ in 0..3 {
            wallet::reconcile(&db).unwrap();
        }
        let d = db.lock().unwrap();
        assert_eq!(
            d.sql
                .query_row("SELECT count(*) FROM holds WHERE state='done'", [], |r| r
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            2
        );
        assert_eq!(
            d.sql
                .query_row("SELECT sum(used) FROM holds", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    })
    .await
    .unwrap();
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

#[test]
fn restart_and_logout() {
    let db = setup();
    let mut d = db.lock().unwrap();
    d.sql
        .execute(
            "INSERT INTO device_logins VALUES(?,?,?,?)",
            (hash("saved"), "100000001", "a", now() as i64 + 210 * 86400),
        )
        .unwrap();
    let sql = std::mem::replace(&mut d.sql, Connection::open_in_memory().unwrap());
    let mut reboot = Db::new(sql, String::new(), "new-cert".into(), String::new()).unwrap();
    assert_eq!(
        reboot.call("saved", "status", &json!({})).unwrap()["cert"],
        "new-cert"
    );
    reboot.call("saved", "logout", &json!({})).unwrap();
    let mut reboot = Db::new(reboot.sql, String::new(), String::new(), String::new()).unwrap();
    assert!(reboot.call("saved", "status", &json!({})).is_err());
}
