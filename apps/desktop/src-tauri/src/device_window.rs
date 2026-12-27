//! One console process per authenticated device. Only inherited pipes transport launch data.
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, Write},
    process::{ChildStdin, Command, Stdio},
    sync::{LazyLock, Mutex, OnceLock},
};
use tauri::{AppHandle, Manager};

struct Window {
    retry: Option<String>,
    pid: u32,
    token: String,
    pipe: ChildStdin,
    sessions: HashMap<String, (String, String)>,
}
static WINDOWS: LazyLock<Mutex<HashMap<String, Window>>> = LazyLock::new(Default::default);
static INBOX: Mutex<VecDeque<V>> = Mutex::new(VecDeque::new());
static URL: OnceLock<String> = OnceLock::new();
static CACHE: OnceLock<u64> = OnceLock::new();
pub fn cache_dir() -> std::path::PathBuf {
    CACHE
        .get()
        .copied()
        .map(crate::ephemeral::window_dir)
        .unwrap_or_else(crate::ephemeral::new_dir)
}
pub fn child() -> bool {
    std::env::args().nth(1).as_deref() == Some("--device-window")
}
pub fn url() -> Option<String> {
    URL.get().cloned()
}
pub fn any() -> bool {
    !WINDOWS.lock().unwrap().is_empty()
}
pub fn clear() {
    WINDOWS.lock().unwrap().clear();
}
pub fn permitted(token: &str, server: Option<&str>) -> bool {
    WINDOWS.lock().unwrap().values().any(|w| {
        (server.is_none() || w.sessions.values().any(|(_, s)| Some(s.as_str()) == server))
            && token == w.token
    })
}
fn send(w: &mut Window, v: V) -> Result<()> {
    writeln!(w.pipe, "{v}")?;
    Ok(())
}
pub fn focus(target: &str, kind: &str) -> Result<bool> {
    let mut map = WINDOWS.lock().unwrap();
    if let Some(w) = map.get_mut(target) {
        if let Some((_, server)) = w.sessions.get(kind).cloned() {
            if !(kind=="desktop" && w.retry.is_some()) && !crate::config::relays::current()
                .iter()
                .any(|r| r.server == server)
            {
                return Ok(false);
            }
            send(w, json!({"focus":server}))?;
            return Ok(true);
        }
    }
    Ok(false)
}
pub async fn open(
    app: AppHandle,
    target: String,
    kind: String,
    line: String,
    res: V,
    retry: Option<String>,
) -> Result<()> {
    ensure!(!child() && matches!(kind.as_str(), "desktop" | "terminal"));
    let id = res["id"].as_str().context("session")?.to_owned();
    let server = res["server"].as_str().context("server")?.to_owned();
    let state = app.state::<crate::AppState>();
    let base = state
        .console
        .get_or_try_init(|| crate::console::listen(app.clone()))
        .await?;
    let mut map = WINDOWS.lock().unwrap();
    ensure!(
        crate::config::relays::current()
            .iter()
            .any(|r| r.server == server),
        "连接已结束"
    );
    if !map.contains_key(&target) {
        let mut proc = Command::new(std::env::current_exe()?)
            .arg("--device-window")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let pid = proc.id();
        let mut pipe = proc.stdin.take().unwrap();
        let output = proc.stdout.take().unwrap();
        let key = target.clone();
        // WebView2 may keep the user-data directory locked until the window process exits.
        let cache = rand::random::<u64>();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(output)
                .lines()
                .map_while(|r| r.ok())
            {
                if let Some(old) = line.strip_prefix("SNV-FAILED ") {
                    let session=WINDOWS.lock().unwrap().get(&key).filter(|w|w.pid==pid && w.retry.is_some())
                        .and_then(|w|w.sessions.get("desktop").cloned());
                    if let Some((id,addr))=session && old==addr {crate::company::end_device(id)}
                }
                if let Some(old) = line.strip_prefix("SNV-RETRY ") {
                    let pair = WINDOWS.lock().unwrap().get(&key).filter(|w| w.pid==pid)
                        .and_then(|w|Some((w.retry.clone()?,w.sessions.get("desktop")?.clone())));
                    if let Some((credential,(id,server)))=pair && server==old {
                        crate::company::retry_desktop(key.clone(),id,credential);
                    }
                }
                if let Some(k) = line.strip_prefix("SNV-END ") {
                    let gone = WINDOWS
                        .lock()
                        .unwrap()
                        .get_mut(&key)
                        .filter(|w| w.pid == pid)
                        .and_then(|w| w.sessions.remove(k));
                    if let Some((id, _)) = gone {
                        crate::company::end_device(id);
                    }
                }
            }
            let _ = proc.wait();
            #[cfg(not(target_os = "macos"))]
            crate::ephemeral::remove_in_background(crate::ephemeral::window_dir(cache));
            let mut map = WINDOWS.lock().unwrap();
            if map.get(&key).is_some_and(|w| w.pid == pid) {
                let w = map.remove(&key).unwrap();
                drop(map);
                for (id, _) in w.sessions.into_values() {
                    crate::company::end_device(id);
                }
            }
        });
        let token = format!("/{:032x}", rand::random::<u128>());
        let origin = base.rsplit_once('/').unwrap().0;
        writeln!(pipe, "{cache} {origin}{token}")?;
        map.insert(
            target.clone(),
            Window {
                retry: None,
                pid,
                token,
                pipe,
                sessions: HashMap::new(),
            },
        );
    }
    let w = map.get_mut(&target).unwrap();
    ensure!(!w.sessions.contains_key(&kind), "连接已打开");
    let mut cfg = crate::config::server_config();
    cfg.relays
        .retain(|r| r.server == server || w.sessions.values().any(|(_, s)| s == &r.server));
    send(
        w,
        json!({"kind":kind,"line":line,"res":res,"target":target,"cfg":cfg,"recoverable":retry.is_some()}),
    )?;
    if kind=="desktop" {w.retry=retry;}
    w.sessions.insert(kind, (id, server));
    Ok(())
}
pub fn offline() {
    WINDOWS.lock().unwrap().retain(|_,w|w.retry.is_some() && w.sessions.contains_key("desktop"));
}
pub fn replace(target:&str, old:&str, res:&V)->Result<()> {
    let server=res["server"].as_str().context("server")?.to_owned();
    let id=res["id"].as_str().context("id")?.to_owned();
    let mut map=WINDOWS.lock().unwrap();
    let w=map.get_mut(target).context("window closed")?;
    let (previous,addr)=w.sessions.get("desktop").context("desktop closed")?.clone();
    ensure!(previous==old && w.retry.is_some());
    let mut cfg=crate::config::server_config();
    cfg.relays.retain(|r|r.server==server || w.sessions.values().any(|(_,s)|s==&r.server));
    send(w,json!({"kind":"desktop","line":"direct","target":target,"cfg":cfg,"res":res,"replace":addr,"recoverable":true}))?;
    w.sessions.insert("desktop".into(),(id,server));
    Ok(())
}
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let input = std::io::stdin();
        let mut lines = input.lock().lines();
        if let Some(Ok(first)) = lines.next() {
            if let Some((id, url)) = first.split_once(' ')
                && let Ok(cache) = id.parse::<u64>()
                && url.starts_with("ws://127.0.0.1:")
            {
                let _ = CACHE.set(cache);
                let _ = URL.set(url.to_owned());
                crate::show_console_window(&app);
                for line in lines.map_while(|r| r.ok()) {
                    let Ok(v) = serde_json::from_str::<V>(&line) else {
                        break;
                    };
                    if v.get("replace").is_none() && let Some(w) = app.get_webview_window(crate::CONSOLE) {
                        let _ = w.unminimize();
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                    INBOX.lock().unwrap().push_back(v);
                }
            }
        }
        if let Some(w) = app.get_webview_window(crate::CONSOLE) {
            let _ = w.destroy();
        }
        app.exit(0);
    });
}
#[tauri::command]
pub fn device_event(done: Option<String>) -> Option<V> {
    if !child() {
        return None;
    }
    if let Some(k) = done {
        if let Some(addr)=k.strip_prefix("failed:") && addr.parse::<std::net::SocketAddr>().is_ok() {
            println!("SNV-FAILED {addr}");
            let _=std::io::stdout().flush();
        }
        if let Some(addr)=k.strip_prefix("retry:") && addr.parse::<std::net::SocketAddr>().is_ok() {
            println!("SNV-RETRY {addr}");
            let _=std::io::stdout().flush();
        }
        if matches!(k.as_str(), "desktop" | "terminal") {
            println!("SNV-END {k}");
            let _ = std::io::stdout().flush();
        }
        return None;
    }
    INBOX.lock().unwrap().pop_front()
}
