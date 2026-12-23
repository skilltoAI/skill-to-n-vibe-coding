use super::*;
use network::agent;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    time::{Duration, timeout},
};
pub(super) fn setup() -> Shared {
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
        d.sql.execute("INSERT INTO devices(id,sub,public_key,name,enabled,policy,cap) VALUES(?,?,?,?,1,4095,2000000000)",(id,sub,sub,sub)).unwrap();
        d.auth.insert(
            hash(sub),
            Login {
                sub: sub.into(),
                device: id.into(),
                expires: now() + 300,
            },
        );
    }
    membership::grant(&d.sql, "a", "relay", 1, "gift").unwrap();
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
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_quic() {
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
                // macOS defaults to a 9,216-byte UDP payload limit, even on loopback.
                let udp_payload_size = if cfg!(target_os = "macos") { 8192 } else { 16000 };
                let payload = vec![42u8; if udp { udp_payload_size } else { 2_000_000 }];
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

#[test]
fn personal_device_art_and_account_sharing() {
    let d = setup();
    let mut db = d.lock().unwrap();
    let a = db
        .call("a", "status", &json!({"platform":"windows"}))
        .unwrap();
    assert_eq!(a["devices"].as_array().unwrap().len(), 1);
    assert_eq!(a["devices"][0]["platform"], "windows");
    let b = db
        .call("b", "status", &json!({"platform":"macos"}))
        .unwrap();
    assert_eq!(b["devices"][0]["platform"], "macos");
    let add = json!({"device":"100000002","code":a["shareCode"]});
    assert!(db.call("a", "share", &add).is_err());
    db.call("b", "share", &add).unwrap();
    let a = db
        .call("a", "status", &json!({"platform":"other"}))
        .unwrap();
    assert_eq!(a["devices"][0]["platform"], "unknown");
    assert_eq!(a["devices"][1]["platform"], "macos");
    assert_eq!(a["devices"][1]["mine"], 0);
    let b = db.call("b", "status", &json!({})).unwrap();
    let remove = &b["shares"][0];
    assert!(db.call("a", "unshare", remove).is_err());
    db.call("b", "unshare", remove).unwrap();
    assert_eq!(
        db.call("a", "status", &json!({})).unwrap()["devices"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn legacy_devices_have_neutral_art_until_heartbeat() {
    let c = Connection::open_in_memory().unwrap();
    for migration in [
        include_str!("../../../migrations/001.sql"),
        include_str!("../../../migrations/002.sql"),
        include_str!("../../../migrations/003.sql"),
    ] {
        c.execute_batch(migration).unwrap();
    }
    c.execute_batch("INSERT INTO users(sub,name) VALUES('user','User');
        INSERT INTO devices(id,sub,public_key,name) VALUES('123456789','user','key','MacBook Pro');").unwrap();
    let d = Db::new(c, String::new(), String::new(), String::new()).unwrap();
    let d = Db::new(d.sql, String::new(), String::new(), String::new()).unwrap();
    let platform: String = d
        .sql
        .query_row(
            "SELECT platform FROM devices WHERE id='123456789'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(platform, "unknown");
}

#[test]
fn subscription_and_ownership() -> Result<()> {
    let db = setup();
    let mut d = db.lock().unwrap();
    ensure!(
        d.call(
            "b",
            "rename",
            &json!({"device":"100000001","name":"attack"})
        )
        .is_err()
    );
    d.call(
        "a",
        "rename",
        &json!({"device":"100000001","name":"Office"}),
    )?;
    let c = &d.sql;
    ensure!(membership::allows(c, "b", "direct").is_err());
    membership::grant(c, "b", "direct", 1, "gift")?;
    membership::allows(c, "b", "direct")?;
    ensure!(membership::allows(c, "b", "relay").is_err());
    let q = membership::quote(c, "b", "relay")?;
    ensure!(q["upgrade"] == true && q["amount_fen"] == 7500);
    membership::grant(c, "b", "relay", 3, "gift")?;
    membership::allows(c, "b", "relay")?;
    membership::register(c, "new", "N")?;
    membership::register(c, "new", "N")?;
    ensure!(
        c.query_row(
            "SELECT count(*) FROM periods WHERE sub='new' AND until-start=259200",
            [],
            |r| r.get::<_, i64>(0)
        )? == 1
    );
    c.execute("UPDATE periods SET until=unixepoch() WHERE sub='new'", [])?;
    ensure!(membership::allows(c, "new", "direct").is_err());
    Ok(())
}

#[test]
fn membership_overview_observes_continuous_access_and_settled_orders() -> Result<()> {
    let db = setup();
    let mut d = db.lock().unwrap();
    let at = now() as i64;
    d.sql.execute("DELETE FROM periods", [])?;
    for (sub, plan, start, until, source) in [
        ("a", "relay", at - 300, at + 300, "trial"),
        ("a", "direct", at + 300, at + 600, "paid"),
        ("a", "relay", at + 900, at + 1200, "gift"),
        ("a", "relay", at + 800, at + 700, "refunded-before-start"),
        ("b", "direct", at - 600, at - 300, "gift"),
    ] {
        d.sql.execute(
            "INSERT INTO periods(sub,plan,start,until,source) VALUES(?,?,?,?,?)",
            (sub, plan, start, until, source),
        )?;
    }
    for (sub, id, state, amount, paid_at) in [
        ("a", "paid", "paid", 2400, Some(at - 30)),
        ("a", "legacy-paid", "paid", 100, None),
        ("a", "pending", "pending", 9900, None),
        ("a", "refunded", "refunded", 9900, Some(at - 10)),
        ("a", "quote", "quote", 9900, None),
        ("b", "other-paid", "paid", 9900, Some(at - 50)),
    ] {
        d.sql.execute(
            "INSERT INTO orders(sub,id,plan,state,amount_fen,created,paid_at,upgrade_until)
             VALUES(?,?,'direct',?,?,?, ?,0)",
            (sub, id, state, amount, at - 60, paid_at),
        )?;
    }
    assert!(d.call("a", "admin-overview", &json!({})).is_err());
    let admin = d.call("admin", "admin-overview", &json!({}))?;
    let users = admin["users"].as_array().unwrap();
    let a = users.iter().find(|row| row["sub"] == "a").unwrap();
    let b = users.iter().find(|row| row["sub"] == "b").unwrap();
    assert_eq!(a["membership_status"], "active");
    assert_eq!(a["membership_plan"], "relay");
    assert_eq!(a["membership_source"], "trial");
    assert_eq!(a["membership_period_until"], at + 300);
    assert_eq!(a["membership_expires_at"], at + 600);
    assert_eq!(a["membership_next_start_at"], at + 900);
    assert_eq!(a["paid_fen"], 2500);
    assert_eq!(a["paid_count"], 2);
    assert_eq!(a["pending_count"], 1);
    assert_eq!(a["refunded_count"], 1);
    assert_eq!(a["last_paid_at"], at - 30);
    assert_eq!(b["membership_status"], "expired");
    assert_eq!(b["membership_last_expired_at"], at - 300);
    assert!(b["membership_expires_at"].is_null());
    let status = d.call("a", "status", &json!({"sub":"b"}))?;
    assert_eq!(status["account"], json!({"sub":"a","name":"a"}));
    assert_eq!(status["membership_dates"]["expires_at"], at + 600);
    assert_eq!(status["orders"].as_array().unwrap().len(), 4);
    let paid = status["orders"].as_array().unwrap().iter().find(|row| row["id"] == "paid").unwrap();
    assert_eq!(paid["paid_at"], at - 30);
    d.sql.execute("UPDATE users SET enabled=0 WHERE sub='a'", [])?;
    let disabled = d.call("a", "status", &json!({}))?;
    assert_eq!(disabled["enabled"], false);
    assert!(disabled.get("account").is_none());
    assert!(disabled.get("membership_dates").is_none());
    Ok(())
}

#[test]
fn paired_inline_mapping_is_private_and_revocable() {
    let db = setup();
    let mut d = db.lock().unwrap();
    let key = format!("v2-{}", &nonce()[..32]);
    let mut req = json!({"target":"100000002","kind":"forward","entry":8089,"route":"direct","service":"inline:tcp:8080:http","credential":key});
    let target = json!({"target":"100000002"});
    assert!(d.call("a", "start", &req).is_err());
    assert!(d.call("a", "pair", &target).is_err());
    d.call("b", "status", &json!({"pairVersion":2})).unwrap();
    let id = d.call("a", "pair", &target).unwrap()["id"].clone();
    assert!(
        d.call("a", "pairStep", &json!({"id":id,"phase":0}))
            .is_err()
    );
    for (phase, account) in ["b", "a", "b"].into_iter().enumerate() {
        d.call(
            account,
            "pairStep",
            &json!({"id":id,"phase":phase,"payload":{"grant":{"id":key,"caps":["mapping"]}}}),
        )
        .unwrap();
    }
    assert!(
        d.call("a", "status", &json!({})).unwrap()["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == "100000002")
    );
    let r = d.call("a", "start", &req).unwrap();
    assert_eq!(r["service"]["port"], 8080);
    assert_eq!(r["service"]["owner"], "100000002");
    req["kind"] = json!("reverse");
    req["service"] = json!("inline:udp:8080:raw");
    assert_eq!(
        d.call("a", "start", &req).unwrap()["service"]["owner"],
        "100000001"
    );
    d.call("b", "revokeCredential", &json!({"credential":key}))
        .unwrap();
    assert!(d.live.is_empty());
    assert!(d.call("a", "start", &req).is_err());
    assert!(
        !d.call("a", "status", &json!({})).unwrap()["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == "100000002")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_to_web_mapping() -> Result<()> {
    let db = setup();
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    tokio::spawn(relay::serve(ep, db.clone()));
    let credential = format!("v2-{}", &nonce()[..32]);
    let pass = nonce();
    {
        let mut d = db.lock().unwrap();
        d.call("b", "status", &json!({"pairVersion":2}))?;
        let pair_id = d.call("a", "pair", &json!({"target":"100000002"}))?;
        let id = pair_id["id"].as_str().unwrap();
        let grant = json!({"id":credential,"caps":["mapping"],"enabled":true,"protocols":["tcp"],"ports":"1-65535"});
        let (host, q) = network::pair::challenge(id, vec![(pass.clone(), grant.clone())])?;
        d.call("b", "pairStep", &json!({"id":id,"phase":0,"payload":q}))?;
        let response = d.call("a", "pairPoll", &pair_id)?;
        let (controller, proof) = network::pair::answer(id, &pass, &response["payload"])?;
        d.call("a", "pairStep", &json!({"id":id,"phase":1,"payload":proof}))?;
        let inbox = d.call("b", "status", &json!({"pairVersion":2}))?;
        let proof = host.finish(&inbox["pairRequests"][0]["payload"])?;
        d.call("b", "pairStep", &json!({"id":id,"phase":2,"payload":proof}))?;
        assert_eq!(
            controller.confirm(&d.call("a", "pairPoll", &pair_id)?["payload"])?,
            grant
        );
    }
    for route in ["direct", "relay"] {
        for reverse in [true, false] {
            let app = TcpListener::bind("127.0.0.1:0").await?;
            let input = TcpListener::bind("127.0.0.1:0").await?;
            let service = app.local_addr()?;
            let entry = input.local_addr()?;
            let request = json!({"target":"100000002","kind":if reverse{"reverse"}else{"forward"},"credential":credential,"service":format!("inline:tcp:{}:http",service.port()),"entry":entry.port(),"route":route,"confirm":route=="relay"});
            let (a, b) = {
                let mut d = db.lock().unwrap();
                let a: Ticket = serde_json::from_value(d.call("a", "start", &request)?)?;
                let b = d.live[&a.id].b.clone();
                (a, b)
            };
            assert_eq!(agent::ports(&a, true, &[])?.0, !reverse);
            assert_eq!(agent::ports(&b, false, &[])?.0, reverse);
            let (x, y) = tokio::try_join!(
                link::bounded(addr, &cert, &a, true, &pass, b""),
                link::bounded(addr, &cert, &b, false, &pass, b"")
            )?;
            let (listener, server) = if reverse { (y, x) } else { (x, y) };
            let check = json!({"id":a.id});
            {
                let mut d = db.lock().unwrap();
                assert_eq!(d.call("a", "mappingTest", &check)?["ready"], false);
                assert!(d.call("a", "mappingReady", &check).is_err());
                d.call("b", "mappingReady", &check)?;
                assert_eq!(d.call("a", "mappingTest", &check)?["ready"], true);
            }
            let run = async {
                let mut user = TcpStream::connect(entry).await?;
                user.write_all(format!("GET / HTTP/1.1\r\nHost: {entry}\r\nOrigin: http://{entry}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
                let (mut backend, _) = app.accept().await?;
                let mut buf = [0; 4096];
                let mut n = 0;
                while !buf[..n].ends_with(b"\r\n\r\n") {
                    let len = backend.read(&mut buf[n..]).await?;
                    assert!(len > 0);
                    n += len;
                }
                let headers = std::str::from_utf8(&buf[..n])?.to_ascii_lowercase();
                assert!(headers.contains(&format!("host: {service}")));
                assert!(headers.contains(&format!("origin: http://{service}")));
                backend.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{service}/login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await?;
                backend.shutdown().await?;
                let mut response = String::new();
                user.read_to_string(&mut response).await?;
                assert!(
                    response
                        .to_ascii_lowercase()
                        .contains(&format!("location: http://{entry}/login"))
                );
                Ok::<_, anyhow::Error>(())
            };
            tokio::select! {
                r=timeout(Duration::from_secs(8),run)=>r??,
                r=agent::tcp(&listener,Some(input),0)=>panic!("listener: {r:?}"),
                r=agent::tcp_mode(&server,None,service.port(),Some(entry.port()))=>panic!("service: {r:?}"),
            }
            db.lock().unwrap().stop(&a.id, "test")?;
        }
    }
    Ok(())
}
