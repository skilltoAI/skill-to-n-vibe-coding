//! Encrypted control stream for a live, independently admitted Airhand session.
//! Only media channels use this domain. Stream 0 is the proof, MAX is UDP.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
const DOMAIN: u64 = u32::MAX as u64 - 1;
#[derive(Clone)]
pub(in crate::company) struct Endpoint {
    connection: quinn::Connection,
    keys: Arc<link::Keys>,
    counter: Arc<tokio::sync::Mutex<u64>>,
}
impl Endpoint {
    pub(in crate::company) fn new(c: &Channel) -> Self {
        Self {
            connection: c.conn.clone(),
            keys: c.keys.clone(),
            counter: Default::default(),
        }
    }
}
pub(super) async fn command(x: &Ctx, l: &Live, t: &str, a: &V) -> Result<V> {
    ensure!(l.features, "UNSUPPORTED_CAPABILITY");
    let body = if t == "snv_run" {
        ensure!(l.kind == "terminal");
        allowed(x, &l.device, "exec")?;
        json!({"op":"run","command":field(a,"command")?,"cwd":a["cwd"],"timeoutMs":a["timeoutMs"]})
    } else {
        ensure!(l.kind == "desktop");
        let op = field(a, "action")?;
        ensure!(matches!(op, "read" | "write"));
        allowed(x, &l.device, &format!("clipboard.{op}"))?;
        json!({"op":op,"text":a["text"]})
    };
    let ep = CLIENT
        .lock()
        .unwrap()
        .media
        .get(&l.id)
        .cloned()
        .context("SESSION_CLOSED")?;
    let mut counter = ep.counter.lock().await;
    *counter = counter.checked_add(1).context("EXHAUSTED")?;
    let n = *counter;
    let (mut tx, mut rx) = ep.connection.open_bi().await?;
    tx.write_all(&n.to_be_bytes()).await?;
    link::send(
        &mut tx,
        &ep.keys.seal(DOMAIN, n, serde_json::to_vec(&body)?)?,
    )
    .await?;
    tx.finish()?;
    let v: V = serde_json::from_slice(&ep.keys.open(
        DOMAIN,
        n,
        link::read(&mut rx, 131072).await?,
    )?)?;
    if v["error"].is_string() {
        bail!("OUTCOME_UNKNOWN")
    }
    Ok(v)
}
fn admitted(app: &AppHandle, id: u64, term: bool) -> bool {
    let state = app.state::<AppState>();
    let hub = state.hub.borrow();
    let h = &hub.host;
    id != 0
        && h.view_only != Some(true)
        && (!term || h.remote_terminal == Some(true))
        && h.controllers
            .iter()
            .any(|c| c.session_id == id && !c.view_only && c.terminal == term)
}
async fn run(a: &V) -> Result<V> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    #[cfg(windows)]
    let mut cmd = {
        let mut c = tokio::process::Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command"])
            .creation_flags(0x08000000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = tokio::process::Command::new("/bin/sh");
        c.arg("-c");
        c
    };
    if let Some(path) = a["cwd"].as_str() {
        cmd.current_dir(path);
    }
    let mut child = cmd
        .arg(field(a, "command")?)
        .env_remove("SNV_BINDING")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    async fn drain(mut r: impl tokio::io::AsyncRead + Unpin) -> Result<(String, bool)> {
        let mut b = [0; 4096];
        let mut out = Vec::new();
        let mut cut = false;
        loop {
            let n = r.read(&mut b).await?;
            if n == 0 {
                break;
            }
            let take = n.min(8192 - out.len());
            cut |= n > take;
            out.extend_from_slice(&b[..take]);
        }
        Ok((String::from_utf8_lossy(&out).into_owned(), cut))
    }
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (status, out, err) = tokio::time::timeout(
        Duration::from_millis(a["timeoutMs"].as_u64().unwrap_or(30000).clamp(100, 75000)),
        async { tokio::join!(child.wait(), drain(stdout), drain(stderr)) },
    )
    .await?;
    let (o, ot) = out?;
    let (e, et) = err?;
    Ok(
        json!({"exitCode":status?.code(),"stdout":o,"stderr":e,"truncated":ot||et,"state":"completed"}),
    )
}
async fn perform(term: bool, a: &V) -> Result<V> {
    if term {
        ensure!(a["op"] == "run" && crate::host::terminal::allowed());
        return run(a).await;
    }
    let mut cb = arboard::Clipboard::new()?;
    match field(a, "op")? {
        "read" => {
            let text = cb.get_text()?;
            ensure!(text.len() <= 16384);
            Ok(json!({"text":text}))
        }
        "write" => {
            cb.set_text(field(a, "text")?.to_string())?;
            Ok(json!({"written":true}))
        }
        _ => bail!("invalid op"),
    }
}
pub(in crate::company) async fn serve(
    app: &AppHandle,
    c: &Channel,
    term: bool,
    sid: Arc<AtomicU64>,
) -> Result<()> {
    let mut last = 0;
    loop {
        let (mut tx, mut rx) = c.conn.accept_bi().await?;
        let mut buf = [0; 8];
        rx.read_exact(&mut buf).await?;
        let n = u64::from_be_bytes(buf);
        ensure!(n > last);
        last = n;
        let a: V =
            serde_json::from_slice(&c.keys.open(DOMAIN, n, link::read(&mut rx, 65536).await?)?)?;
        let id = sid.load(Ordering::Acquire);
        let result = if admitted(app, id, term) {
            tokio::select! {r=perform(term,&a)=>r,_=async{while admitted(app,id,term){tokio::time::sleep(Duration::from_millis(250)).await;}}=>bail!("revoked")}
        } else {
            Err(anyhow::anyhow!("inactive"))
        };
        let reply = result.unwrap_or_else(|_| json!({"error":"denied"}));
        link::send(
            &mut tx,
            &c.keys.seal(DOMAIN, n, serde_json::to_vec(&reply)?)?,
        )
        .await?;
        tx.finish()?;
    }
}
