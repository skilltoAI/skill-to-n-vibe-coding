//! Opt-in integration with the real skillto.ai Go fixture, never with a live wallet.
use anyhow::{Context, Result, bail, ensure};
use network::{
    ALL, Ticket, UNIT, agent, link,
    login::{post, signin},
    nonce,
};
use serde_json::{Value as V, json};
use std::{
    env,
    process::{Child, Command},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn text<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .context("missing string")
}
fn loopback(base: &str) -> Result<()> {
    let url = reqwest::Url::parse(base)?;
    ensure!(
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    );
    Ok(())
}
async fn authenticate(base: &str, issuer: &str, cookie: &str, key: u8) -> Result<V> {
    // Supply the fixture's test session to the authorize endpoint only. No automatic redirects.
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    let session = signin(base, issuer, "isolated desktop", [key; 32], |url| {
        let target = reqwest::Url::parse(url)?;
        ensure!(
            target.origin() == reqwest::Url::parse(issuer)?.origin()
                && target.path() == "/oauth2/authorize"
        );
        let cookie = cookie.to_owned();
        tokio::spawn(async move {
            let result = async {
                let response = http
                    .get(target)
                    .header("cookie", cookie)
                    .send()
                    .await
                    .map_err(reqwest::Error::without_url)?;
                ensure!(
                    response.status().is_redirection(),
                    "SSO entry {}",
                    response.status()
                );
                let loc = response
                    .headers()
                    .get("location")
                    .context("no redirect")?
                    .to_str()?;
                ensure!(
                    loc.starts_with("http://127.0.0.1:38179/oidc/callback?"),
                    "unexpected callback"
                );
                ensure!(
                    http.get(loc)
                        .send()
                        .await
                        .map_err(reqwest::Error::without_url)?
                        .status()
                        .is_success()
                );
                Ok::<_, anyhow::Error>(())
            }
            .await;
            let _ = result_tx.send(result);
        });
        Ok(())
    });
    timeout(Duration::from_secs(40), async {
        let (device, ()) = tokio::try_join!(session, async { result_rx.await? })?;
        Ok::<_, anyhow::Error>(device)
    })
    .await
    .context("fixture did not return an authorization code")?
}
struct Instance {
    base: String,
    admin: String,
    _child: Process,
}
impl Instance {
    async fn start(issuer: &str, wallet: &str, key: &str) -> Result<Self> {
        loopback(issuer)?;
        loopback(wallet)?;
        ensure!(key.len() >= 32);
        let addr = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let relay = std::net::UdpSocket::bind("127.0.0.1:0")?.local_addr()?;
        let base = format!("http://{addr}");
        let admin = nonce();
        let child = Process(
            Command::new(
                option_env!("SNV_TEST_RELAY_BINARY")
                    .unwrap_or(env!("CARGO_BIN_EXE_skillto-n-vibe-control")),
            )
            .env("SNV_ADMIN_TOKEN", &admin)
            .env("SNV_DB", ":memory:")
            .env("SNV_HTTP", addr.to_string())
            .env("SNV_BIND", relay.to_string())
            .env("SNV_RELAY", relay.to_string())
            .env("SNV_ISSUER", issuer)
            .env("SNV_WALLET", wallet)
            .env("SNV_WALLET_TOKEN", key)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .spawn()?,
        );
        for _ in 0..50 {
            if reqwest::get(format!("{base}/health")).await.is_ok() {
                return Ok(Self {
                    base,
                    admin,
                    _child: child,
                });
            }
            sleep(Duration::from_millis(80)).await;
        }
        bail!("isolated relay failed to start")
    }
    async fn report(&self) -> Result<V> {
        post(&self.base, "admin-overview", &self.admin, &json!({})).await
    }
    async fn approve(&self) -> Result<()> {
        let report = self.report().await?;
        for (list, scope, field) in [("users", "user", "sub"), ("devices", "device", "id")] {
            let items = report[list].as_array().context("overview")?;
            ensure!(items.len() == if scope == "user" { 1 } else { 2 });
            for item in items {
                post(&self.base,"admin-policy",&self.admin,&json!({"type":scope,"id":item[field],"enabled":true,"policy":ALL,"cap":2_000_000_000u64})).await?;
            }
        }
        Ok(())
    }
    async fn balance(&self, device: &V) -> Result<u64> {
        post(&self.base, "balance", text(device, "token")?, &json!({})).await?["points"]
            .as_u64()
            .context("wallet balance")
    }
    async fn transfer(&self, a: &V, b: &V, route: &str, n: usize) -> Result<()> {
        let tcp = TcpListener::bind("127.0.0.1:0").await?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let entry = listener.local_addr()?;
        let port = tcp.local_addr()?.port();
        let src = text(a, "token")?;
        let dst = text(b, "token")?;
        let service = post(
            &self.base,
            "publish",
            dst,
            &json!({"name":"loopback","protocol":"tcp","port":port,"grantee":a["id"]}),
        )
        .await?;
        let mut req = json!({"target":b["id"],"kind":"forward","service":service["id"],"entry":entry.port(),"route":route});
        if route == "relay" {
            ensure!(post(&self.base, "start", src, &req).await.is_err());
            req["confirm"] = json!(true);
        }
        let ticket: Ticket = serde_json::from_value(post(&self.base, "start", src, &req).await?)?;
        let status = post(&self.base, "status", dst, &json!({})).await?;
        let peer: Ticket = serde_json::from_value(status["tickets"][0].clone())?;
        let auth = nonce();
        let addr = text(a, "relay")?.parse::<std::net::SocketAddr>()?;
        ensure!(addr.ip().is_loopback());
        let (local, remote) = tokio::try_join!(
            link::bounded(addr, text(a, "cert")?, &ticket, true, &auth, b""),
            link::bounded(addr, text(b, "cert")?, &peer, false, &auth, b"")
        )?;
        let exercise = async {
            let mut app = TcpStream::connect(entry).await?;
            let (mut server, _) = tcp.accept().await?;
            let writer = async {
                let chunk = vec![79; 65536];
                let mut remaining = n;
                while remaining > 0 {
                    let count = remaining.min(chunk.len());
                    app.write_all(&chunk[..count]).await?;
                    remaining -= count;
                }
                app.shutdown().await?;
                let mut reply = vec![];
                app.read_to_end(&mut reply).await?;
                ensure!(reply == b"received");
                Ok::<_, anyhow::Error>(())
            };
            let reader = async {
                let mut buf = vec![0; 65536];
                let mut got = 0;
                loop {
                    let len = server.read(&mut buf).await?;
                    if len == 0 {
                        break;
                    }
                    ensure!(buf[..len].iter().all(|x| *x == 79));
                    got += len;
                }
                ensure!(got == n);
                server.write_all(b"received").await?;
                server.shutdown().await?;
                Ok::<_, anyhow::Error>(())
            };
            tokio::try_join!(writer, reader)?;
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            r=timeout(Duration::from_secs(120),exercise)=>r??,
            r=agent::tcp(&local,Some(listener),0)=>bail!("entry ended {r:?}"),
            r=agent::tcp(&remote,None,port)=>bail!("service ended {r:?}"),
        }
        post(&self.base, "stop", src, &json!({"id":ticket.id})).await?;
        post(&self.base, "unpublish", dst, &json!({"id":service["id"]})).await?;
        for _ in 0..60 {
            let report = self.report().await?;
            if report["holds"]
                .as_array()
                .context("holds")?
                .iter()
                .all(|h| h["state"] == "done")
            {
                return Ok(());
            }
            sleep(Duration::from_millis(250)).await;
        }
        bail!("unsettled relay hold")
    }
}

// Reuse the relay's original idempotency keys. All receipts must still match after the hold closed.
async fn verify_receipts(report: &V, wallet: &str, token: &str) -> Result<()> {
    loopback(wallet)?;
    let sub = text(&report["users"][0], "sub")?;
    let api = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut count = 0;
    for row in report["holds"].as_array().context("missing holds")? {
        let id = text(row, "id")?;
        let total = row["points"].as_u64().context("reservation")?;
        let used = row["used"].as_u64().context("debit")?;
        let mut reservation = String::new();
        for (endpoint, action, key, points, remaining) in [
            ("reservations", "reserve", id.to_owned(), total, total),
            (
                "settlements",
                "settle",
                format!("s-{id}"),
                used,
                total - used,
            ),
            ("releases", "release", format!("r-{id}"), total - used, 0),
        ] {
            if points == 0 {
                continue;
            }
            let mut body = json!({"sub":sub,"idempotency_key":key});
            if action != "reserve" {
                body["reservation_id"] = json!(&reservation)
            }
            if action != "release" {
                body["points"] = json!(points)
            }
            let response = api
                .post(format!("{wallet}/{endpoint}"))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await?;
            ensure!(
                response.status().is_success(),
                "{action} replay {}",
                response.status()
            );
            let receipt = response.json::<V>().await?["data"].clone();
            let tid = text(&receipt, "transaction_id")?;
            ensure!(tid.len() == 36 && tid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
            if action == "reserve" {
                reservation = tid.to_owned();
            }
            ensure!(
                receipt["reservation_id"] == reservation
                    && receipt["action"] == action
                    && receipt["points"] == points
                    && receipt["remaining_points"] == remaining
            );
            let saved = api
                .get(format!("{wallet}/transactions/{tid}"))
                .bearer_auth(token)
                .query(&[("sub", sub)])
                .send()
                .await?
                .json::<V>()
                .await?;
            ensure!(
                saved["success"] == true && saved["data"] == receipt,
                "{action} receipt mismatch"
            );
            count += 1;
        }
    }
    println!("Verified {count} immutable wallet receipts after replay");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the isolated skillto.ai Go test provider and PostgreSQL wallet"]
async fn platform_roundtrip() -> Result<()> {
    let config = std::fs::read(env::var("SNV_FIXTURE_FILE")?)?;
    let fixture: V = serde_json::from_slice(&config)?;
    let issuer = text(&fixture, "issuer")?;
    let wallet = text(&fixture, "wallet")?;
    let cookie = text(&fixture, "cookie")?;
    let rig = Instance::start(issuer, wallet, text(&fixture, "token")?).await?;
    let a = authenticate(&rig.base, issuer, cookie, 1)
        .await
        .context("device A")?;
    let b = authenticate(&rig.base, issuer, cookie, 2)
        .await
        .context("device B")?;
    ensure!(a["id"] != b["id"]);
    ensure!(rig.balance(&a).await.is_err());
    rig.approve().await?;
    let initial = rig.balance(&a).await?;
    ensure!(initial >= 2 && rig.balance(&b).await? == initial);
    println!("PKCE and device approval OK, isolated wallet {initial} points");
    for (route, bytes, count, used) in [
        ("direct", 65536, 0, 0),
        ("relay", 35_000_000, 1, 0),
        ("relay", 66_000_000, 2, 1),
    ] {
        rig.transfer(&a, &b, route, bytes).await?;
        let report = rig.report().await?;
        let holds = report["holds"].as_array().context("holds")?;
        ensure!(holds.len() == count);
        let metered = holds
            .iter()
            .map(|h| h["bytes"].as_u64().unwrap())
            .sum::<u64>();
        let charged = holds
            .iter()
            .map(|h| h["used"].as_u64().unwrap())
            .sum::<u64>();
        ensure!(charged == used && charged == metered / UNIT);
        ensure!(report["users"][0]["tail"] == metered % UNIT);
        ensure!(
            rig.balance(&a).await? == initial - used && rig.balance(&b).await? == initial - used
        );
        println!(
            "{route} payload={bytes}, total billable bytes={metered}, settled points={charged}"
        );
    }
    verify_receipts(&rig.report().await?, wallet, text(&fixture, "token")?).await?;
    ensure!(
        rig.balance(&a).await? == initial - 1,
        "wallet changed after replay"
    );
    Ok(())
}
