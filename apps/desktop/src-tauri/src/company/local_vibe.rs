use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

// Only a known display label may leave the parser. Local metadata does not grant access.
fn metadata(path: &Path) -> Option<Value> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > 256 * 1024 {
        return None;
    }
    serde_json::from_reader(fs::File::open(path).ok()?.take(256 * 1024)).ok()
}

fn plan(name: &str, dir: &Path) -> Option<&'static str> {
    let data;
    let tier = match name {
        "Codex" => {
            let auth = metadata(&dir.join("auth.json"))?;
            if auth["auth_mode"] == "apikey" {
                return Some("API key");
            }
            let token = auth.pointer("/tokens/id_token")?.as_str()?;
            let payload = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
            data = serde_json::from_slice::<Value>(&payload).ok()?;
            &data["https://api.openai.com/auth"]["chatgpt_plan_type"]
        }
        "Claude Code" => {
            data = metadata(&dir.join(".credentials.json"))?;
            &data["claudeAiOauth"]["subscriptionType"]
        }
        "Antigravity" => {
            data = metadata(&dir.join("app_storage.json"))?;
            &data["planType"]
        }
        _ => return None,
    };
    display_plan(tier)
}

fn display_plan(tier: &Value) -> Option<&'static str> {
    [
        "Free",
        "Plus",
        "Pro",
        "ProLite",
        "Max",
        "Team",
        "Business",
        "Enterprise",
        "Edu",
        "Go",
        "Ultra",
        "Google AI Pro",
        "Google AI Ultra",
    ]
    .into_iter()
    .find(|label| tier.as_str().is_some_and(|s| s.eq_ignore_ascii_case(label)))
}

fn command(dir: &Path, name: &str) -> bool {
    let extensions: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".ps1", ".bat"]
    } else {
        &[""]
    };
    extensions
        .iter()
        .any(|suffix| dir.join(format!("{name}{suffix}")).is_file())
}

// Limit traversal to the runtime's known layout, never follow directory links.
fn models(root: &Path, depth: usize, gguf: bool, budget: &mut usize, names: &mut Vec<String>) {
    if *budget == 0 || !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = root.read_dir() else { return };
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            models(&path, depth - 1, gguf, budget, names);
        } else if kind.is_file() {
            if gguf && path.extension().is_some_and(|ext| ext == "gguf") {
                names.push(
                    entry
                        .file_name()
                        .to_string_lossy()
                        .chars()
                        .take(100)
                        .collect(),
                );
            } else if !gguf && metadata(&path).is_some_and(|v| v["layers"].is_array()) {
                let model = root.file_name().unwrap_or_default().to_string_lossy();
                names.push(
                    format!("{model}:{}", entry.file_name().to_string_lossy())
                        .chars()
                        .take(100)
                        .collect(),
                );
            }
        }
    }
}

fn local_path(p: &Path) -> bool {
    p.is_absolute()
        && !p.to_string_lossy().starts_with(r"\\")
        && !p.to_string_lossy().starts_with("//")
}

pub(super) fn location(key: &str, fallback: PathBuf) -> PathBuf {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| local_path(p))
        .unwrap_or(fallback)
}

// Read-only projection of Happy Agent's provider-clis catalog and discovery order.
// No shell, installer, login flow, or execution of arbitrary PATH results.
struct Provider {
    id: &'static str,
    name: &'static str,
    vendor: &'static str,
    website: &'static str,
    run: &'static str,
    login: &'static str,
    desktop: &'static str,
}
const PROVIDERS: &[Provider] = &[
    Provider {
        id: "codex",
        name: "Codex",
        vendor: "OpenAI",
        website: "https://openai.com/codex",
        run: "codex",
        login: "codex login",
        desktop: "Codex/Codex.exe",
    },
    Provider {
        id: "claude",
        name: "Claude Code",
        vendor: "Anthropic",
        website: "https://claude.com/product/claude-code",
        run: "claude",
        login: "claude auth login",
        desktop: "",
    },
    Provider {
        id: "antigravity",
        name: "Antigravity",
        vendor: "Google",
        website: "https://antigravity.google",
        run: "agy",
        login: "agy",
        desktop: "Antigravity/Antigravity.exe",
    },
    Provider {
        id: "grok",
        name: "Grok",
        vendor: "xAI",
        website: "https://x.ai/cli",
        run: "grok",
        login: "grok login",
        desktop: "",
    },
    Provider {
        id: "cursor",
        name: "Cursor",
        vendor: "Cursor",
        website: "https://cursor.com",
        run: "cursor",
        login: "",
        desktop: "cursor/Cursor.exe",
    },
];

struct Machine {
    home: PathBuf,
    local: PathBuf,
    config: PathBuf,
    bins: Vec<PathBuf>,
}

fn executable(path: &Path) -> bool {
    let Ok(info) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    info.is_file()
}

impl Machine {
    fn desktop(&self, name: &str, exe: &str) -> bool {
        if exe.is_empty() {
            return false;
        }
        if cfg!(windows) {
            let programs = location("ProgramFiles", PathBuf::from(r"C:\Program Files"));
            let store = self
                .local
                .join("Microsoft/WindowsApps/OpenAI.Codex_2p2nqsd0c76g0");
            self.local.join("Programs").join(exe).is_file()
                || programs.join(exe).is_file()
                || (name == "Codex" && store.join("chatgpt-desktop.exe").exists())
        } else {
            [Path::new("/Applications"), &self.home.join("Applications")]
                .iter()
                .any(|p| p.join(format!("{name}.app/Contents/Info.plist")).is_file())
        }
    }

    fn discover(&self, p: &Provider) -> Option<(PathBuf, &'static str)> {
        let home = &self.home;
        let file = format!("{}{}", p.run, env::consts::EXE_SUFFIX);
        let mut known = vec![];
        match p.id {
            "codex" => {
                known.push(home.join(".codex/packages/standalone/current/bin"));
                if cfg!(windows) {
                    known.push(self.local.join("Programs/Codex/bin"));
                    known.push(self.local.join("Programs/OpenAI/Codex/bin"));
                    let root = self.local.join("OpenAI/Codex/bin");
                    if let Ok(entries) = root.read_dir() {
                        let mut versions: Vec<_> = entries
                            .flatten()
                            .take(32)
                            .filter(|e| {
                                e.file_type().is_ok_and(|t| t.is_dir())
                                    && e.file_name()
                                        .to_string_lossy()
                                        .chars()
                                        .all(|c| c.is_ascii_hexdigit())
                            })
                            .map(|e| e.path())
                            .collect();
                        versions.sort_by_cached_key(|dir| {
                            (
                                !self.bins.contains(dir),
                                std::cmp::Reverse(dir.metadata().and_then(|m| m.modified()).ok()),
                            )
                        });
                        known.extend(versions);
                    }
                    known.push(root);
                }
            }
            "claude" => known.push(home.join(".claude/local")),
            "antigravity" => {
                if cfg!(windows) {
                    known.push(self.local.join("agy/bin"));
                }
                known.push(home.join(".antigravity/bin"));
            }
            "grok" => known.push(home.join(".grok/bin")),
            _ => {}
        }
        known.push(home.join(".local/bin"));
        let mut candidates: Vec<_> = known
            .into_iter()
            .map(|dir| (dir.join(&file), "standalone"))
            .collect();
        if cfg!(target_os = "macos") && p.id == "codex" {
            for root in [PathBuf::from("/Applications"), home.join("Applications")] {
                for bundled in [
                    "Codex.app/Contents/Resources/codex",
                    "ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
                    "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
                ] {
                    candidates.push((root.join(bundled), "desktop_app"));
                }
            }
        }
        if cfg!(windows) {
            let npm = self.config.join("npm");
            if p.id == "claude" {
                candidates.push((
                    npm.join("node_modules/@anthropic-ai/claude-code/bin/claude.exe"),
                    "package_manager",
                ));
            }
            candidates.push((npm.join(format!("{}.cmd", p.run)), "package_manager"));
        } else {
            for dir in [
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
                home.join(".npm-global/bin"),
                home.join(".local/share/mise/shims"),
            ] {
                candidates.push((dir.join(&file), "package_manager"));
            }
        }
        if let Some(found) = candidates.into_iter().find(|(path, _)| {
            executable(path)
                && (!cfg!(windows)
                    || path.extension().is_none_or(|ext| ext != "exe")
                    || path.metadata().is_ok_and(|m| m.len() > 1))
        }) {
            return Some(found);
        }
        for dir in &self.bins {
            for suffix in if cfg!(windows) {
                &[".exe", ".cmd", ".ps1"][..]
            } else {
                &[""][..]
            } {
                let path = dir.join(format!("{}{suffix}", p.run));
                if executable(&path) {
                    return Some((path, "other"));
                }
            }
        }
        None
    }
}

async fn probe(path: &Path, args: &[&str], home: &Path) -> Option<(bool, String)> {
    use tokio::{
        io::AsyncReadExt,
        process::Command,
        time::{Duration, timeout},
    };
    let mut command = Command::new(path);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .args(args)
        .current_dir(home)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?.take(65537);
    let mut stderr = child.stderr.take()?.take(65537);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let (status, _, _) = timeout(Duration::from_secs(10), async {
        tokio::try_join!(
            child.wait(),
            stdout.read_to_end(&mut out),
            stderr.read_to_end(&mut err)
        )
    })
    .await
    .ok()?
    .ok()?;
    if out.len() > 65536 || err.len() > 65536 {
        return None;
    }
    if args != ["auth", "status", "--json"] {
        out.push(b'\n');
        out.extend(err);
    }
    Some((status.success(), String::from_utf8(out).ok()?))
}

fn version(text: &str) -> Option<&str> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find(|s| s.len() <= 24 && s.split('.').count() == 3 && s.split('.').all(|n| !n.is_empty()))
}

fn status(id: &str, ok: bool, text: &str) -> (&'static str, Option<&'static str>) {
    if id == "claude" {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            match v["loggedIn"].as_bool() {
                Some(true) => return ("signed_in", display_plan(&v["subscriptionType"])),
                Some(false) if !cfg!(target_os = "macos") => return ("signed_out", None),
                _ => {}
            }
        }
    } else {
        let text = text.to_ascii_lowercase();
        if text.contains("not logged in") || text.contains("please sign in") {
            return ("signed_out", None);
        }
        if ok && (text.contains("logged in") || id == "antigravity") {
            return ("signed_in", None);
        }
    }
    ("unknown", None)
}

async fn capability(
    machine: &Machine,
    id: &str,
    found: Option<&(PathBuf, &str)>,
) -> Option<&'static str> {
    if id == "claude" {
        let mut packages = vec![];
        for key in ["VIRTUAL_ENV", "CONDA_PREFIX"] {
            if let Some(dir) = env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| local_path(p))
            {
                packages.push(dir.join("Lib/site-packages"));
                packages.push(dir.join("lib"));
            }
        }
        for root in [
            machine.local.join("Programs/Python"),
            machine.config.join("Python"),
            machine.home.join(".local/lib"),
            machine.home.join("Library/Python"),
            PathBuf::from("/opt/homebrew/lib"),
            PathBuf::from("/usr/local/lib"),
        ] {
            if let Ok(dirs) = root.read_dir() {
                for dir in dirs
                    .flatten()
                    .take(128)
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                {
                    let path = dir.path();
                    for suffix in [
                        "Lib/site-packages",
                        "site-packages",
                        "lib/python/site-packages",
                    ] {
                        packages.push(path.join(suffix));
                    }
                }
            }
        }
        if packages
            .iter()
            .any(|p| p.join("claude_agent_sdk/__init__.py").is_file())
        {
            return Some("detected");
        }
        for root in [
            machine.config.join("npm/node_modules"),
            machine.home.join(".npm-global/lib/node_modules"),
            PathBuf::from("/usr/local/lib/node_modules"),
            PathBuf::from("/opt/homebrew/lib/node_modules"),
        ] {
            let dir = root.join("@anthropic-ai/claude-agent-sdk");
            if metadata(&dir.join("package.json"))
                .is_some_and(|v| v["name"] == "@anthropic-ai/claude-agent-sdk")
                && dir.join("sdk.mjs").is_file()
            {
                return Some("detected");
            }
        }
        return Some("unknown");
    }
    let sub = match id {
        "codex" => "app-server",
        "antigravity" => "acp",
        _ => return None,
    };
    let Some((path, kind)) = found else {
        return Some("missing");
    };
    if *kind == "other" || (cfg!(windows) && path.extension().is_none_or(|e| e != "exe")) {
        return Some("unknown");
    }
    Some(match probe(path, &[sub, "--help"], &machine.home).await {
        Some((true, text))
            if text.to_lowercase().contains(&format!(
                "{} {sub}",
                if id == "codex" { "codex" } else { "agy" }
            )) =>
        {
            "available"
        }
        Some((false, text))
            if text.contains("unrecognized subcommand") || text.contains("unknown command") =>
        {
            "unsupported"
        }
        _ => "unknown",
    })
}

async fn provider(machine: &Machine, p: &Provider) -> Value {
    let found = machine.discover(p);
    let interface = capability(machine, p.id, found.as_ref()).await;
    let source = found.as_ref().map(|(_, source)| *source);
    let desktop = machine.desktop(p.name, p.desktop);
    let mut sign_in = "unknown";
    let mut tier = None;
    let mut release = None;
    let mut api_key = false;
    if let Some((path, kind)) = &found {
        let dir = match p.id {
            "codex" => location("CODEX_HOME", machine.home.join(".codex")),
            "claude" => location("CLAUDE_CONFIG_DIR", machine.home.join(".claude")),
            _ => machine.config.join(p.name),
        };
        if p.id == "grok" {
            let auth = location("GROK_HOME", machine.home.join(".grok")).join("auth.json");
            sign_in = match metadata(&auth) {
                Some(v)
                    if v["https://auth.x.ai::b1a00492-073a-47ea-816f-4c329264a828"]["key"]
                        .as_str()
                        .is_some_and(|k| !k.trim().is_empty()) =>
                {
                    "signed_in"
                }
                None if matches!(auth.try_exists(), Ok(false)) => "signed_out",
                _ => "unknown",
            };
        }
        if p.id == "antigravity"
            && machine
                .home
                .join(".gemini/antigravity-cli/antigravity-oauth-token")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            sign_in = "signed_in";
        }
        if *kind != "other"
            && p.id != "cursor"
            && p.id != "claude"
            && (!cfg!(windows) || path.extension().is_some_and(|ext| ext == "exe"))
        {
            let args: &[&str] = match p.id {
                "codex" => &["login", "status"],
                "claude" => &["auth", "status", "--json"],
                "antigravity" if sign_in == "unknown" => &["models"],
                _ => &[],
            };
            let (ver, auth) = tokio::join!(probe(path, &["--version"], &machine.home), async {
                if args.is_empty() {
                    None
                } else {
                    probe(path, args, &machine.home).await
                }
            });
            if let Some((true, text)) = ver {
                release = version(&text).map(str::to_owned);
            }
            if p.id == "claude" && *kind == "package_manager" && cfg!(windows) {
                let package = machine
                    .config
                    .join("npm/node_modules/@anthropic-ai/claude-code/package.json");
                if let Some(pkg) =
                    metadata(&package).filter(|pkg| pkg["name"] == "@anthropic-ai/claude-code")
                {
                    release = pkg["version"].as_str().and_then(version).map(str::to_owned);
                }
            }
            if let Some((ok, text)) = auth {
                (sign_in, tier) = status(p.id, ok, &text);
            }
        }
        if sign_in != "signed_out" && tier.is_none() {
            tier = plan(p.name, &dir);
        }
        if tier == Some("API key") {
            api_key = true;
            tier = None;
        }
    }
    let account = if sign_in == "signed_in" || tier.is_some() {
        json!({"email":null,"plan":tier})
    } else {
        Value::Null
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    json!({
        "id":p.id,"name":p.name,"vendor":p.vendor,"website":p.website,"providerId":null,"interface":interface,
        "installation":{"status":if found.is_some(){"installed"}else{"missing"},
            "path":null,"version":release,"source":source,
            "desktopApp":if source==Some("desktop_app") || desktop {Some(p.name)}else{None}},
        "installer":null,"commands":{"run":p.run,"signIn":p.login},
        "signIn":{"status":sign_in,"account":account,"methods":[]},
        "operation":null,"updatedAt":now,"version":now.to_string(),"desktopInstalled":desktop,"apiKey":api_key
    })
}

fn machine() -> Result<Machine> {
    Ok(Machine {
        home: dirs::home_dir().context("无法找到用户目录")?,
        local: dirs::data_local_dir().context("无法找到应用目录")?,
        config: dirs::config_dir().context("无法找到配置目录")?,
        bins: env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| local_path(p))
            .collect(),
    })
}
pub(super) fn trusted(tool: &str) -> Result<PathBuf> {
    let p = PROVIDERS
        .iter()
        .find(|p| p.id == tool)
        .context("UNSUPPORTED")?;
    let (exe, source) = machine()?.discover(p).context("UNSUPPORTED")?;
    ensure!(
        source != "other" && (!cfg!(windows) || exe.extension().is_some_and(|s| s == "exe")),
        "UNSUPPORTED"
    );
    Ok(exe)
}
pub(super) fn scan() -> Result<Value> {
    let machine = machine()?;
    let mut runtimes = vec![];
    for (name, cmd, exe, dir) in [
        (
            "Ollama",
            "ollama",
            "Ollama/ollama app.exe",
            location("OLLAMA_MODELS", machine.home.join(".ollama/models")).join("manifests"),
        ),
        (
            "LM Studio",
            "lms",
            "LM Studio/LM Studio.exe",
            machine.home.join(".lmstudio/models"),
        ),
    ] {
        let cli = machine.bins.iter().any(|p| command(p, cmd))
            || command(&machine.home.join(".lmstudio/bin"), cmd)
            || command(Path::new("/usr/local/bin"), cmd);
        let desktop = machine.desktop(name, exe);
        let mut files = vec![];
        let mut budget = 2048;
        models(&dir, 3, name == "LM Studio", &mut budget, &mut files);
        files.sort();
        runtimes.push(
            json!({"name":name,"cli":cli,"desktop":desktop,"models":files,"limited":budget==0}),
        );
    }
    let rows = tokio::runtime::Handle::current().block_on(async {
        let mut pending = tokio::task::JoinSet::new();
        let shared = std::sync::Arc::new(machine);
        for (i, p) in PROVIDERS.iter().enumerate() {
            let m = shared.clone();
            pending.spawn(async move { (i, provider(&m, p).await) });
        }
        let mut rows = vec![Value::Null; PROVIDERS.len()];
        while let Some(result) = pending.join_next().await {
            let (index, row) = result?;
            rows[index] = row;
        }
        Ok::<_, anyhow::Error>(rows)
    })?;
    Ok(json!({"providerClis":rows,"localModels":runtimes}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn missing_cli_is_not_ready() {
        let m = Machine {
            home: PathBuf::new(),
            local: PathBuf::new(),
            config: PathBuf::new(),
            bins: vec![],
        };
        for id in ["codex", "antigravity"] {
            assert_eq!(capability(&m, id, None).await, Some("missing"));
        }
    }
    #[test]
    fn cli_status() {
        assert_eq!(status("codex", false, "Not logged in").0, "signed_out");
        assert_eq!(
            status("codex", true, "Logged in using ChatGPT").0,
            "signed_in"
        );
        assert_eq!(
            status(
                "claude",
                true,
                r#"{"loggedIn":true,"subscriptionType":"max","email":"ignored"}"#
            ),
            ("signed_in", Some("Max"))
        );
        assert_eq!(status("claude", false, "unexpected").0, "unknown");
        assert_eq!(
            status("antigravity", false, "Please sign in").0,
            "signed_out"
        );
        assert_eq!(version("codex-cli 1.2.3"), Some("1.2.3"));
    }
    #[test]
    fn local_metadata_only() {
        let dir = env::temp_dir().join(format!("vibe-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("auth.json");
        for (tier, expected) in [
            ("plus", Some("Plus")),
            ("prolite", Some("ProLite")),
            ("private-data", None),
        ] {
            let payload = URL_SAFE_NO_PAD.encode(
                json!({"https://api.openai.com/auth":{"chatgpt_plan_type":tier}}).to_string(),
            );
            fs::write(
                &file,
                json!({"tokens":{"id_token":format!("x.{payload}.x")}}).to_string(),
            )
            .unwrap();
            assert_eq!(plan("Codex", &dir), expected);
        }
        fs::write(&file, "{").unwrap();
        assert_eq!(plan("Codex", &dir), None);
        fs::write(
            dir.join(".credentials.json"),
            r#"{"claudeAiOauth":{"subscriptionType":"max"}}"#,
        )
        .unwrap();
        assert_eq!(plan("Claude Code", &dir), Some("Max"));
        fs::write(dir.join("test.gguf"), "").unwrap();
        let mut names = vec![];
        models(&dir, 3, true, &mut 20, &mut names);
        assert_eq!(names, ["test.gguf"]);
        let model = dir.join("registry/library/test");
        fs::create_dir_all(&model).unwrap();
        fs::write(model.join("latest"), r#"{"layers":[]}"#).unwrap();
        names.clear();
        models(&dir, 3, false, &mut 20, &mut names);
        assert_eq!(names, ["test:latest"]);
        models(&dir, 3, false, &mut 0, &mut names);
        assert_eq!(names.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
