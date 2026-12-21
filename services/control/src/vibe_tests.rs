use super::*;
use snv_vibe::Host;
use std::time::Duration;

const A: &str = "100000002";
const B: &str = "100000001";
const C: &str = "100000003";

fn setup() -> Result<(Shared, String, String, V)> {
    let db = tests::setup();
    let credential = format!("v2-{}", &nonce()[..32]);
    let pass = nonce();
    let req = json!({"target":A,"kind":"vibe","route":"direct","credential":credential});
    {
        let mut d = db.lock().unwrap();
        d.sql.execute("INSERT INTO devices(id,sub,public_key,name,enabled,policy,cap) VALUES(?,'a','c','c',1,4095,2000000000)",[C])?;
        d.auth.insert(
            hash("c"),
            Login {
                sub: "a".into(),
                device: C.into(),
                expires: now() + 7200,
            },
        );
        for u in d.auth.values_mut() {
            u.expires = now() + 7200;
        }
        d.call("b", "status", &json!({"pairVersion":2}))?;
        assert!(d.call("a", "start", &req).is_err());
        for (token, mask) in [("a", VIBE_USE), ("b", VIBE_HOST), ("c", VIBE_USE)] {
            d.call(token, "vibePolicy", &json!({"mask":mask}))?;
        }
        assert!(d.call("a", "start", &req).is_err());
        let pair_id = d.call("a", "pair", &json!({"target":A}))?;
        let id = field(&pair_id, "id")?;
        let grant = json!({"id":credential,"caps":["vibe"],"enabled":true,"recipient":B});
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
        assert!(d.call("c", "start", &req).is_err());
        let current = d.call("a", "status", &json!({"vibeVersion":1}))?;
        assert!(
            current["devices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == A && v["vibe_only"] == 1)
        );
        let legacy = d.call("a", "status", &json!({}))?;
        assert!(
            !legacy["devices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == A)
        );
        assert_eq!(d.call("c", "status", &json!({}))?["vibePairs"], json!([]));
        let mut wrong = req.clone();
        wrong["kind"] = json!("desktop");
        assert!(d.call("a", "start", &wrong).is_err());
    }
    Ok((db, credential, pass, req))
}
async fn connect(
    db: &Shared,
    pass: &str,
    req: &V,
    host: Arc<Host>,
    scope: V,
) -> Result<link::Channel> {
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    tokio::spawn(relay::serve(ep, db.clone()));
    let (a, b) = {
        let mut d = db.lock().unwrap();
        let a: Ticket = serde_json::from_value(d.call("a", "start", req)?)?;
        let b = d.live[&a.id].b.clone();
        (a, b)
    };
    ensure!(scope["recipient"] == b.src && scope["id"] == b.request.credential);
    let (x, y) = tokio::try_join!(
        link::bounded(addr, &cert, &a, true, pass, b""),
        link::bounded(addr, &cert, &b, false, pass, b"")
    )?;
    tokio::spawn(async move {
        let _ = vibe::serve(&y, move |q| {
            let h = host.clone();
            let g = scope.clone();
            async move { h.wire(&g, &q).await }
        })
        .await;
    });
    Ok(x)
}
#[test]
fn migrate_v7_and_admin_ceiling() -> Result<()> {
    let db = tests::setup();
    let mut d = db.lock().unwrap();
    // Construct a populated v7 fixture without touching an existing installation.
    d.sql
        .execute_batch("DROP TABLE vibe_pairs; DROP TABLE vibe_ceiling; PRAGMA user_version=7;")?;
    let sql = std::mem::replace(&mut d.sql, Connection::open_in_memory()?);
    let upgraded = Db::new(sql, hash("admin"), String::new(), String::new())?;
    let reopened = Db::new(upgraded.sql, hash("admin"), String::new(), String::new())?;
    d.sql = reopened.sql;
    assert_eq!(d.policy(A)?.1, 4095);
    assert_eq!(
        d.sql
            .query_row("SELECT count(*) FROM vibe_pairs", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    d.call("admin","admin-policy",&json!({"id":A,"type":"device","enabled":true,"cap":1000000,"policy":4095,"vibeAdmin":true}))?;
    assert!(
        d.call("b", "vibePolicy", &json!({"mask":VIBE_HOST}))
            .is_err()
    );
    assert_eq!(d.policy(A)?.1, 4095);
    Ok(())
}
fn grant(id: &str) -> V {
    json!({"id":id,"deviceId":A,"recipient":B,"name":"Codex","toolId":"codex","actions":["titles","create","continue"],"models":[],"projects":[]})
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn isolated_acl() -> Result<()> {
    let (db, id, pass, req) = setup()?;
    let host = Host::open(std::path::Path::new(":memory:"), Default::default())?;
    let x = connect(&db, &pass, &req, host.clone(), grant(&id)).await?;
    let q = json!({"op":"catalog","args":{}});
    let (one, two) = tokio::try_join!(vibe::call(&x, &q), vibe::call(&x, &q))?;
    assert_eq!(one["data"]["grantId"], id);
    assert_eq!(one, two);
    host.revoke(&id)?;
    assert_eq!(vibe::call(&x, &q).await?["error"], "AUTH_CHANGED");
    let mut d = db.lock().unwrap();
    d.call("b", "revokeCredential", &json!({"credential":id}))?;
    assert!(d.call("a", "start", &req).is_err());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_devices_with_parallel_direct_and_relay() -> Result<()> {
    let (db, id, pass, req) = setup()?;
    let mut clients = vec![];
    let mut addresses = std::collections::HashSet::new();
    for i in 0..9 {
        let device = if i == 0 {
            A.to_string()
        } else {
            format!("20000000{i}")
        };
        let key = if i == 0 {
            id.clone()
        } else {
            format!("v2-{}", &nonce()[..32])
        };
        if i > 0 {
            let mut d = db.lock().unwrap();
            d.sql.execute("INSERT INTO devices(id,sub,public_key,name,enabled,policy,cap) VALUES(?,'b',?,?,1,16383,2000000000)",params![device,device,device])?;
            d.auth.insert(
                hash(&device),
                Login {
                    sub: "b".into(),
                    device: device.clone(),
                    expires: now() + 300,
                },
            );
            d.sql.execute(
                "INSERT INTO vibe_pairs(host,src,recipient,credential) VALUES(?,?,'a',?)",
                params![device, B, key],
            )?;
        }
        let mut q = req.clone();
        q["target"] = json!(device);
        q["credential"] = json!(key);
        if i % 2 == 1 {
            q["route"] = json!("relay");
            q["confirm"] = json!(true);
        }
        let mut g = grant(&key);
        g["deviceId"] = json!(device);
        let h = Host::open(std::path::Path::new(":memory:"), Default::default())?;
        let x = connect(&db, &pass, &q, h, g).await?;
        assert!(addresses.insert(x.ep.local_addr()?));
        clients.push((device, x));
    }
    let mut jobs = tokio::task::JoinSet::new();
    for (id, ch) in clients {
        jobs.spawn(async move {
            let reply = vibe::call(&ch, &json!({"op":"catalog","args":{}})).await?;
            ensure!(reply["data"]["deviceId"] == id);
            Ok::<_, anyhow::Error>(())
        });
    }
    while let Some(r) = jobs.join_next().await {
        r??;
    }
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renew_direct_and_relay_then_disable() -> Result<()> {
    use network::vibe::needs_connection;
    let t = 100_000;
    assert!(!needs_connection(t, t, 0, Some(t - 86099)));
    assert!(needs_connection(t, t, 0, Some(t - 86100)));
    assert!(!needs_connection(t, t - 15, 0, None));
    assert!(!needs_connection(t, t, t + 1, None));
    assert!(needs_connection(t, t, t, None));
    for route in ["direct", "relay"] {
        let (db, id, pass, mut req) = setup()?;
        req["route"] = json!(route);
        req["confirm"] = json!(true);
        let h = Host::open(std::path::Path::new(":memory:"), Default::default())?;
        let old = connect(&db, &pass, &req, h.clone(), grant(&id)).await?;
        let q = json!({"op":"catalog","args":{}});
        let (new, reply) = tokio::try_join!(
            connect(&db, &pass, &req, h, grant(&id)),
            vibe::call(&old, &q)
        )?;
        assert_eq!(reply["data"]["grantId"], id);
        assert_eq!(vibe::call(&new, &q).await?, reply);
        old.conn.close(0u32.into(), b"renew");
        assert!(vibe::call(&old, &q).await.is_err());
        assert_eq!(vibe::call(&new, &q).await?, reply);
        {
            let mut d = db.lock().unwrap();
            d.call("a", "vibePolicy", &json!({"mask":0}))?;
            assert!(d.live.is_empty());
            assert!(d.call("a", "start", &req).is_err());
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), new.conn.closed()).await?;
        assert!(vibe::call(&new, &q).await.is_err());
    }
    Ok(())
}

#[cfg(windows)]
#[ignore = "requires a freshly built Windows snv-mcp binary only"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn happy_binding_binary() -> Result<()> {
    use std::process::Stdio;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::windows::named_pipe::ServerOptions,
        process::Command,
    };
    let exe = env::var("SNV_MCP_TEST_EXE")?;
    let (db, id, pass, req) = setup()?;
    let h = Host::open(std::path::Path::new(":memory:"), Default::default())?;
    let x = Arc::new(connect(&db, &pass, &req, h, grant(&id)).await?);
    for valid in [false, true] {
        let lab = &nonce()[..32];
        let binding = nonce();
        let key = snv_ipc::digest(&binding);
        let pipe = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(format!(r"\\.\pipe\snv-lab-{lab}"))?;
        let ch = x.clone();
        let server = tokio::spawn(async move {
            pipe.connect().await?;
            serve_pipe(pipe, key, ch).await
        });
        let mut child = Command::new(&exe)
            .args(["--stdio", "--profile", "happy"])
            .env("SNV_LAB_ID", lab)
            .env("SNV_BINDING", if valid { binding } else { nonce() })
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut tx = child.stdin.take().unwrap();
        let mut rx = BufReader::new(child.stdout.take().unwrap()).lines();
        for (i,(method,params)) in [
            ("initialize",json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}})),
            ("notifications/initialized",json!({})),
            ("tools/list",json!({})),
            ("tools/call",json!({"name":"snv_vibe_catalog","arguments":{}})),
            ("tools/call",json!({"name":"snv_terminal","arguments":{}})),
        ].into_iter().enumerate(){
            let mut m=json!({"jsonrpc":"2.0","method":method,"params":params});
            if i!=1 {m["id"]=json!(i);}
            tx.write_all(format!("{m}\n").as_bytes()).await?;
            if i==1 { continue; }
            let line=tokio::time::timeout(Duration::from_secs(8),rx.next_line()).await??.context("closed")?;
            let msg:V=serde_json::from_str(&line)?;
            assert_eq!(msg["id"],i);
            let result=&msg["result"];
            let data=&result["structuredContent"];
            match i {
                0=>assert!(result["capabilities"]["tools"].is_object()),
                2=>{let tools=result["tools"].as_array().unwrap(); assert_eq!(tools.len(),20); assert!(tools.iter().all(|t|t["name"].as_str().unwrap().starts_with("snv_vibe_")));},
                3 if valid=>assert_eq!(data["data"]["devices"][0]["grantId"],id),
                3=>assert_eq!(data["error"]["code"],"BINDING_REQUIRED"),
                4=>assert_eq!(data["error"]["code"],"INVALID_ARGUMENT"),
                _=>unreachable!()
            }
        }
        drop(tx);
        tokio::time::timeout(Duration::from_secs(4), child.wait()).await??;
        server.abort();
    }
    Ok(())
}

async fn serve_pipe(
    mut pipe: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    key: String,
    x: Arc<link::Channel>,
) -> Result<()> {
    use snv_ipc::{check, read, sign, write};
    loop {
        let hello = read(&mut pipe, 1024).await?;
        ensure!(hello["profile"] == "happy");
        let n = field(&hello, "nonce")?;
        let challenge = nonce();
        write(&mut pipe, &sign(&key, "hello", n, &json!(challenge))?).await?;
        let msg = check(&key, "req", &challenge, &read(&mut pipe, 256 * 1024).await?)?;
        let op = field(&msg, "tool")?
            .strip_prefix("snv_vibe_")
            .context("tool")?;
        let a = &msg["args"];
        let answer = if matches!(op,"create"|"dispatch")
            && !matches!(
                a["prompt"].as_str(),
                Some(
                    "Reply only SNV_OK"
                        | "Remember the fictional pet named Puddle. Reply only SNV_OK"
                        | "Reply only with the name of the fictional pet."
                )
            ) {
            json!({"error":"PERMISSION_DENIED"})
        } else {
            vibe::call(&x, &json!({"op":op,"args":a})).await?
        };
        let reply = if let Some(code) = answer["error"].as_str() {
            json!({"ok":false,"requestId":msg["requestId"],"error":{"code":code,"message":code,"retryable":false}})
        } else {
            let mut data = answer["data"].clone();
            if op == "catalog" {
                data["route"] = json!("direct");
                data["name"] = if std::env::var_os("SNV_CODEX_MAC_TEST").is_some() {
                    json!("Mac · Codex Lab")
                } else {
                    json!("A · SNV Lab")
                };
                data = json!({"devices":[data]});
            }
            json!({"ok":true,"requestId":msg["requestId"],"data":data})
        };
        write(&mut pipe, &sign(&key, "res", n, &reply)?).await?;
    }
}
#[ignore = "requires private binding and local Codex"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn happy_lab() -> Result<()> {
    #[cfg(windows)]
    use tokio::net::windows::named_pipe::ServerOptions;
    let key = snv_ipc::digest(&env::var("SNV_BINDING")?);
    let lab = env::var("SNV_LAB_ID")?;
    ensure!(lab.len() == 32 && lab.bytes().all(|b| b.is_ascii_hexdigit()));
    let folder = tempfile::tempdir()?;
    let cwd = folder.path().join("snv-demo");
    std::fs::create_dir(&cwd)?;
    let exe = std::path::PathBuf::from(env::var("SNV_CODEX")?);
    ensure!(env::var_os("SNV_CLAUDE_LAB").is_none(), "retired lab");
    let crud = env::var_os("SNV_CRUD_FIXTURE").map(std::path::PathBuf::from);
    let models = if crud.is_some() {
        vec![]
    } else {
        snv_vibe::codex::models(&exe).await?
    };
    let (db, id, pass, req) = setup()?;
    let mut scope = grant(&id);
    scope["models"] = json!(models);
    scope["projects"] = json!([{"path":cwd,"updatedAt":now()*1000,"sessions":[]}]);
    if let Some(root) = crud {
        ensure!(
            root.is_absolute()
                && env::var_os("CODEX_HOME").map(std::path::PathBuf::from)
                    == Some(root.join("home"))
        );
        let tid = std::fs::read_to_string(root.join("thread.txt"))?;
        ensure!(tid.len() == 36 && tid.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'));
        let alt = folder.path().canonicalize()?.join("Registration");
        std::fs::create_dir(&alt)?;
        scope["management"] = json!([
            "project.register",
            "project.update",
            "project.unshare",
            "session.rename",
            "session.hide",
            "session.archive",
            "session.restore"
        ]);
        scope["actions"] = json!(["titles"]);
        scope["projects"] = json!([{"path":root,"canonical":root.canonicalize()?,"updatedAt":now()*1000,"sessions":[{"id":tid,"title":"Isolated CRUD","updatedAt":now()*1000}]}]);
        scope["folders"] = json!([{"seed":nonce(),"expiresAt":(now()+7200)*1000,"path":alt,"canonical":alt.canonicalize()?,"sessions":[]}]);
    }
    let host = Host::with_adapter(std::path::Path::new(":memory:"), exe, None)?;
    let x = Arc::new(connect(&db, &pass, &req, host, scope).await?);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let dir = format!("/tmp/snv-crud-{lab}");
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let listener = tokio::net::UnixListener::bind(format!("{dir}/test.sock"))?;
        let _ = tokio::time::timeout(Duration::from_secs(7200), async {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve_pipe(socket, key.clone(), x.clone()));
            }
        })
        .await;
    }
    #[cfg(windows)]
    {
        let name = format!(r"\\.\pipe\snv-lab-{lab}");
        let mut pipe = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&name)?;
        println!("lab ready");
        let _ = tokio::time::timeout(Duration::from_secs(7200), async {
            loop {
                pipe.connect().await?;
                let next = ServerOptions::new()
                    .reject_remote_clients(true)
                    .create(&name)?;
                tokio::spawn(serve_pipe(pipe, key.clone(), x.clone()));
                pipe = next;
            }
            #[allow(unreachable_code)]
            Ok::<_, anyhow::Error>(())
        })
        .await;
    }
    Ok(())
}

#[test]
fn mixed_pair_replacement_is_device_scoped() -> Result<()> {
    let (db, _, _, _) = setup()?;
    let mut d = db.lock().unwrap();
    let first = format!("v2-{}", &nonce()[..32]);
    let second = format!("v2-{}", &nonce()[..32]);
    let pair = |d: &mut Db, token: &str, src: &str, key: &str, valid: bool| -> Result<()> {
        let id = d.call(token, "pair", &json!({"target":A}))?["id"].clone();
        let grant = if valid {
            json!({"grant":{"id":key,"caps":if key==first{json!(["files","vibe"])}else{json!(["files"])},"recipient":src}})
        } else {
            V::Null
        };
        for (phase, who) in ["b", token, "b"].into_iter().enumerate() {
            d.call(
                who,
                "pairStep",
                &json!({"phase":phase,"id":id,"payload":grant}),
            )?;
        }
        Ok(())
    };
    pair(&mut d, "a", B, &first, true)?;
    pair(&mut d, "c", C, &first, true)?;
    let req = json!({"kind":"files","route":"direct","target":A,"credential":first});
    let file = d.call("a", "start", &req)?;
    let other = d.call("c", "start", &req)?;
    let mut vibe = req.clone();
    vibe["kind"] = json!("vibe");
    let task = d.call("a", "start", &vibe)?;
    pair(&mut d, "a", B, &second, false)?;
    assert!(d.live.contains_key(field(&file, "id")?));
    pair(&mut d, "a", B, &second, true)?;
    for item in [task, file] {
        assert!(!d.live.contains_key(field(&item, "id")?));
    }
    assert!(d.live.contains_key(field(&other, "id")?));
    assert!(d.call("a", "start", &req).is_err());
    d.call("c", "start", &vibe)?;
    vibe["credential"] = json!(second);
    assert!(d.call("a", "start", &vibe).is_err());
    vibe["kind"] = json!("files");
    d.call("a", "start", &vibe)?;
    d.call("b", "revokeCredential", &json!({"credential":first}))?;
    assert!(!d.live.contains_key(field(&other, "id")?));
    Ok(())
}
#[test]
fn owner_ticket_requires_current_ownership() -> Result<()> {
    let (db, _, _, _) = setup()?;
    let mut d = db.lock().unwrap();
    let msg = json!({"pairVersion":3});
    d.call("c", "status", &msg)?;
    let s = d.call("a", "status", &msg)?;
    let key = s["ownerLinks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["src"] == B && x["host"] == C)
        .unwrap()["credential"]
        .clone();
    let req = json!({"kind":"files","route":"direct","target":C,"credential":key});
    let t = d.call("a", "start", &req)?;
    assert!(t["owner_secret"].is_string());
    assert!(d.call("b", "start", &req).is_err());
    d.sql
        .execute("UPDATE devices SET sub='b' WHERE id=?", [C])?;
    assert!(d.call("a", "start", &req).is_err());
    Ok(())
}
#[test]
fn migration_uses_successful_device_evidence() -> Result<()> {
    let db = tests::setup();
    let d = db.lock().unwrap();
    d.sql
        .execute_batch("DROP TABLE vibe_pairs;DROP TABLE vibe_ceiling;")?;
    d.sql
        .execute_batch(include_str!("../../../migrations/008.sql"))?;
    d.sql.execute_batch("INSERT INTO paired_access VALUES('100000002','a','earlier',10),('100000002','a','later',20);
    INSERT INTO audit(actor,event,object,ts) VALUES('100000001','paired','100000002',10),('100000001','paired','100000002',20);")?;
    d.sql
        .execute_batch(include_str!("../../../migrations/009.sql"))?;
    assert_eq!(
        d.sql.query_row(
            "SELECT credential FROM vibe_pairs WHERE standard=1 AND vibe=0",
            [],
            |row| row.get::<_, String>(0)
        )?,
        "later"
    );
    Ok(())
}

#[test]
fn migration_refuses_ties_and_unattributed_records() -> Result<()> {
    for audit in [
        "",
        "INSERT INTO audit(actor,event,object,ts) VALUES('100000001','paired','100000002',50)",
    ] {
        let db = tests::setup();
        let d = db.lock().unwrap();
        d.sql
            .execute_batch("DROP TABLE vibe_pairs;DROP TABLE vibe_ceiling;")?;
        d.sql
            .execute_batch(include_str!("../../../migrations/008.sql"))?;
        d.sql.execute_batch("INSERT INTO paired_access VALUES('100000002','a','one',50),('100000002','a','two',50);")?;
        d.sql.execute_batch(audit)?;
        d.sql
            .execute_batch(include_str!("../../../migrations/009.sql"))?;
        assert_eq!(
            d.sql
                .query_row("SELECT count(*) FROM vibe_pairs", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
    }
    Ok(())
}
#[test]
fn replacing_with_the_same_key_changes_revision() -> Result<()> {
    let (db, _, _, _) = setup()?;
    let mut d = db.lock().unwrap();
    let old = d.call("a", "status", &json!({"pairVersion":3}))?["vibePairs"][0].clone();
    let id = d.call("a", "pair", &json!({"target":A}))?["id"].clone();
    let grant = json!({"grant":{"id":old["credential"],"caps":["vibe"],"recipient":B}});
    for (phase, who) in ["b", "a", "b"].into_iter().enumerate() {
        d.call(
            who,
            "pairStep",
            &json!({"phase":phase,"id":id,"payload":grant}),
        )?;
    }
    let updated = d.call("a", "status", &json!({"pairVersion":3}))?["vibePairs"][0].clone();
    assert_eq!(old["credential"], updated["credential"]);
    assert!(updated["revision"].is_string());
    assert_ne!(old["revision"], updated["revision"]);
    Ok(())
}
#[test]
fn owner_default_vibe_and_explicit_disable() -> Result<()> {
    let (db, _, _, _) = setup()?;
    let mut d = db.lock().unwrap();
    d.sql
        .execute("DELETE FROM audit WHERE event='vibePolicy'", [])?;
    d.sql.execute("UPDATE devices SET policy=4095", [])?;
    d.sql.execute("UPDATE users SET policy=4095", [])?;
    let msg = json!({"pairVersion":3});
    d.call("c", "status", &msg)?;
    let s = d.call("a", "status", &msg)?;
    let key = s["ownerLinks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["src"] == B && x["host"] == C)
        .unwrap()["credential"]
        .clone();
    let req = json!({"kind":"vibe","route":"direct","target":C,"credential":key});
    let t = d.call("a", "start", &req)?;
    assert_eq!(
        d.live[field(&t, "id")?].b.owner_secret.as_deref(),
        t["owner_secret"].as_str()
    );
    d.call("c", "vibePolicy", &json!({"mask":0}))?;
    assert!(d.call("a", "start", &req).is_err());
    assert!(!d.live.contains_key(field(&t, "id")?));
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owner_quic_without_user_password() -> Result<()> {
    let (db, _, _, _) = setup()?;
    let (ep, cert) = link::endpoint("127.0.0.1:0".parse()?)?;
    let addr = ep.local_addr()?;
    tokio::spawn(relay::serve(ep, db.clone()));
    let (a, b) = {
        let mut d = db.lock().unwrap();
        d.call("c", "vibePolicy", &json!({"mask":VIBE_HOST}))?;
        let msg = json!({"pairVersion":3});
        d.call("c", "status", &msg)?;
        let s = d.call("a", "status", &msg)?;
        let key = s["ownerLinks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["src"] == B && x["host"] == C)
            .unwrap()["credential"]
            .clone();
        let req = json!({"kind":"vibe","route":"direct","target":C,"credential":key});
        let a: Ticket = serde_json::from_value(d.call("a", "start", &req)?)?;
        let b = d.live[&a.id].b.clone();
        (a, b)
    };
    let (x, y) = tokio::try_join!(
        link::bounded(
            addr,
            &cert,
            &a,
            true,
            a.owner_secret.as_deref().unwrap(),
            b""
        ),
        link::bounded(
            addr,
            &cert,
            &b,
            false,
            b.owner_secret.as_deref().unwrap(),
            b""
        )
    )?;
    let host = Host::open(std::path::Path::new(":memory:"), Default::default())?;
    let mut scope = grant(&a.request.credential);
    scope["deviceId"] = json!(C);
    tokio::spawn(async move {
        let _ = vibe::serve(&y, move |q| {
            let h = host.clone();
            let g = scope.clone();
            async move { h.wire(&g, &q).await }
        })
        .await;
    });
    let reply = vibe::call(&x, &json!({"op":"catalog","args":{}})).await?;
    assert_eq!(reply["data"]["deviceId"], C);
    db.lock()
        .unwrap()
        .call("c", "vibePolicy", &json!({"mask":0}))?;
    assert!(!db.lock().unwrap().live.contains_key(&a.id));
    Ok(())
}

#[tokio::test(flavor="multi_thread",worker_threads=4)]
async fn snapshot_hot_dispatch_and_stream() -> Result<()> {
 for route in ["direct","relay"] {
    let (db,id,pass,mut req)=setup()?;
    req["route"]=json!(route);req["confirm"]=json!(true);
    let host=Host::open(std::path::Path::new(":memory:"),Default::default())?;
    let cwd=std::env::temp_dir().canonicalize()?;
    let mut g=grant(&id);
    g["models"]=json!([{"id":"fixture","available":true}]);
    g["actions"]=json!(["create","titles","continue","approval"]);
    g["projects"]=json!([{"path":cwd,"canonical":cwd,"key":"local","sessions":[{"id":"fake-native","title":"fixture"}]}]);
    let snapshot=host.install_directory(&id,B,g)?;
    let x=connect(&db,&pass,&req,host.clone(),snapshot.clone()).await?;
    let mut a=json!({"deviceId":A,"grantId":id,"revision":id,"toolId":"codex","projectId":snv_vibe::project_id(&id,"codex",cwd.to_str().unwrap()),"workspaceId":"space","memberId":"member","chiefMemberId":"chief","mode":"existing","requestId":"bind","sessionId":hash(&format!("{id}/fake-native"))});
    let b=vibe::call(&x,&json!({"op":"session_bind","args":a})).await?;
    ensure!(b["data"]["sessionRef"].is_string(),"bind: {:?}",b["error"]);
    a.as_object_mut().unwrap().remove("sessionId");
    a["sessionRef"]=b["data"]["sessionRef"].clone();
    a["sessionRevision"]=b["data"]["sessionRevision"].clone();
    a["modelId"]=json!("fixture");
    a["intent"]=json!("message");
    a["prompt"]=json!("fixture only");
    let mut times=vec![];
    for i in 0..100 {
        a["requestId"]=json!(format!("q-{i}"));a["dispatchId"]=a["requestId"].clone();
        let q=json!({"op":"dispatch","args":a});
        let now=std::time::Instant::now();
        let reply=vibe::call(&x,&q).await?;
        times.push(now.elapsed().as_micros());
        ensure!(reply["data"]["acceptance"]=="accepted","dispatch: {:?}",reply["error"]);
        let mut sub=json!({"op":"subscribe","args":{"deviceId":A,"grantId":id,"revision":id,"toolId":"codex","taskId":reply["data"]["taskId"],"afterSeq":0,"eventStream":true,"subscriptionId":"test"}});
        let mut reader=vibe::Subscription::open(&x,&sub).await?;
        let mut seq=0;
        let mut decided=false;
        let mut idle = std::time::Instant::now();
        loop{
            let page=tokio::time::timeout(Duration::from_secs(6),reader.next()).await??;
            for item in page["data"]["items"].as_array().context("event page")?{seq+=1;ensure!(item["seq"]==seq);}
            if i==0 && !decided {
                if page["data"]["items"].as_array().unwrap().is_empty() {
                    let elapsed=idle.elapsed();
                    ensure!(elapsed<Duration::from_secs(6));
                    eprintln!("idle heartbeat {route} {}ms",elapsed.as_millis());
                } else {
                    idle=std::time::Instant::now();
                    continue;
                }
            }
            if !decided && let Some(p)=host.pending().first(){
                host.decide(field(p,"token")?,false)?;
                decided=true;
            }
            if page["data"]["state"]=="failed" && page["data"]["more"]!=true {break;}
            if i%10==0 && seq>0 && sub["args"]["afterSeq"]==0 {
                sub["args"]["afterSeq"]=json!(seq);
                reader=vibe::Subscription::open(&x,&sub).await?;
            }
        }
        ensure!(seq>=3 && decided);
    }
    times.sort();
    eprintln!("hot {route} n=100 receipt_p95_us={} rtt_us={}",times[94],x.conn.rtt().as_micros());
    host.revoke(&id)?;
    ensure!(host.directory(&id,B).is_err());
 }
 Ok(())
}

#[tokio::test(flavor="multi_thread",worker_threads=4)]
#[ignore = "requires a dedicated private lab and an authenticated disposable peer"]
async fn two_host_transport_probe() -> Result<()> {
    let route=std::env::var("SNV_PROBE_ROUTE")?;
    ensure!(matches!(route.as_str(),"direct"|"relay"));
    let root=std::path::PathBuf::from(std::env::var("SNV_PRIVATE_LAB")?);
    let bind:std::net::SocketAddr=std::env::var("SNV_PROBE_BIND")?.parse()?;
    ensure!(bind.ip().is_ipv4() && !bind.ip().is_unspecified() && bind.port()==0);
    let (db,_,pass,mut req)=setup()?;
    req["route"]=json!(route);req["confirm"]=json!(true);
    let (ep,cert)=link::endpoint(bind)?;
    let addr=ep.local_addr()?;
    tokio::spawn(relay::serve(ep,db.clone()));
    let (a,b)={
        let mut d=db.lock().unwrap();
        let a:Ticket=serde_json::from_value(d.call("a","start",&req)?)?;
        let b=d.live[&a.id].b.clone();
        (a,b)
    };
    let ticket=root.join(format!("{route}.json"));
    let mut f=std::fs::File::create_new(&ticket)?;
    serde_json::to_writer(&mut f,&json!({"ticket":b,"addr":addr,"cert":cert,"pass":pass}))?;
    drop(f);
    for _ in 0..200{
        if !ticket.exists(){break}
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    ensure!(!ticket.exists());
    let cold=std::time::Instant::now();
    let x=link::bounded(addr,&cert,&a,true,&pass,b"").await?;
    eprintln!("connected {route} {}ms",cold.elapsed().as_millis());
    let mut times=vec![];
    for i in 0..100{
        let start=std::time::Instant::now();
        let v=vibe::call(&x,&json!({"op":"probe","idx":i})).await?;
        ensure!(v["data"]["probe"]==i);
        times.push(start.elapsed().as_micros());
    }
    times.sort();
    eprintln!("{route} n=100 median_us={} p95_us={} rtt_us={}",times[49],times[94],x.conn.rtt().as_micros());
    if std::env::var_os("SNV_PROBE_LEGACY").is_some(){return Ok(());}
    let mut sub=json!({"op":"subscribe","args":{"eventStream":true,"afterSeq":0}});
    let mut seq=0u64;
    for _ in 0..2{
        sub["args"]["afterSeq"]=json!(seq);
        let start=std::time::Instant::now();
        let mut stream=vibe::Subscription::open(&x,&sub).await?;
        for _ in 0..2{
            let p=stream.next().await?;
            seq+=1;
            ensure!(p["data"]["items"][0]["seq"]==seq);
        }
        eprintln!("stream through seq={seq} elapsed_us={}",start.elapsed().as_micros());
    }
    eprintln!("stream resumed seq={seq}");
    if std::env::var_os("SNV_PROBE_SHORT").is_some(){return Ok(());}
    for idle in [30u64,305]{
        tokio::time::sleep(Duration::from_secs(idle)).await;
        let start=std::time::Instant::now();
        let v=vibe::call(&x,&json!({"op":"probe","idx":idle})).await?;
        ensure!(v["data"]["probe"]==idle);
        eprintln!("{route} idle={idle}s elapsed_us={}",start.elapsed().as_micros());
    }
    Ok(())
}
