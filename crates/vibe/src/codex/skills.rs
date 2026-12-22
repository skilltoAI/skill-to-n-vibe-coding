//! Native skill paths never cross the provider boundary.
use super::*;
use std::collections::BTreeMap;

pub(crate) fn valid(name: &str) -> bool {
    name.split(':').count() <= 2 && name.split(':').all(part)
}
fn part(name: &str) -> bool {
    name.len() <= 100
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"._-".contains(&x))
}

fn same_dir(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    fn native(s: &str) -> &Path {
        let plain = s
            .strip_prefix(r"\\?\")
            .filter(|p| p.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(s);
        Path::new(plain)
    }
    #[cfg(not(windows))]
    fn native(s: &str) -> &Path {
        Path::new(s)
    }
    native(a) == native(b)
}

fn enabled(response: &V, cwd: &str) -> BTreeMap<String, String> {
    let mut rows = list(&response["data"])
        .iter()
        .filter(|r| r["cwd"].as_str().is_some_and(|s| same_dir(s, cwd)));
    let mut result = BTreeMap::new();
    let Some(row) = rows.next() else {
        return result;
    };
    if rows.next().is_some()
        || !row["errors"]
            .as_array()
            .is_some_and(|errors| errors.iter().all(|e| e["path"].is_string()))
    {
        return result;
    }
    let mut seen = std::collections::HashSet::new();
    let mut ambiguous = std::collections::HashSet::new();
    for s in list(&row["skills"]) {
        let Some(name) = s["name"].as_str().filter(|n| valid(n)) else {
            continue;
        };
        if s["enabled"] != true {
            continue;
        }
        let mut label = name.to_string();
        if let Some(plugin) = s["pluginId"].as_str() {
            let ns = plugin.split('@').next().unwrap_or("");
            if !part(ns) {
                continue;
            }
            if !label.contains(':') {
                label = format!("{ns}:{name}");
            }
            if !label.starts_with(&format!("{ns}:")) {
                continue;
            }
        } else if !s["pluginId"].is_null() {
            continue;
        }
        let key = label.to_ascii_lowercase();
        if !seen.insert(key.clone()) {
            ambiguous.insert(key);
            continue;
        }
        if !matches!(
            s["scope"].as_str(),
            Some("user" | "repo" | "system" | "admin")
        ) || !(s["dependencies"].is_null()
            || s["dependencies"]["tools"]
                .as_array()
                .is_some_and(Vec::is_empty))
        {
            continue;
        }
        let Some(path) = s["path"].as_str() else {
            continue;
        };
        if list(&row["errors"])
            .iter()
            .any(|e| e["path"].as_str().is_some_and(|bad| same_dir(bad, path)))
        {
            continue;
        }
        let file = Path::new(path);
        if !file.is_absolute()
            || file.file_name().and_then(|f| f.to_str()) != Some("SKILL.md")
            || file
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        result.insert(label, path.to_owned());
    }
    result.retain(|name, _| !ambiguous.contains(&name.to_ascii_lowercase()));
    result
}

async fn query(rpc: &mut Rpc, dirs: &[String], reload: bool) -> Result<V> {
    rpc.request(
        151,
        "skills/list",
        json!({"cwds":dirs,"forceReload":reload}),
    )
    .await
}

// Resolve each project in its own native working directory.
pub async fn decorate(exe: &Path, page: &mut V) {
    let Some(items) = page["items"].as_array_mut() else {
        return;
    };
    for row in items {
        if row["toolId"] != "codex" || !row["skills"].is_array() {
            continue;
        }
        let Some(cwd) = row["path"].as_str().map(str::to_owned) else {
            continue;
        };
        let Ok(Ok((data, tools, servers))) = tokio::time::timeout(Duration::from_secs(17), async {
            let mut rpc = Rpc::spawn_mode(exe, false, Some(Path::new(&cwd))).await?;
            ensure!(rpc.signed_in().await?, "LOGIN_REQUIRED");
            let data = query(&mut rpc, std::slice::from_ref(&cwd), false).await?;
            let (tools, servers) =
                tokio::time::timeout(Duration::from_secs(12), inventory(&mut rpc))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
            Ok::<_, anyhow::Error>((data, tools, servers))
        })
        .await
        else {
            continue;
        };
        publish(row, &data, &cwd, &tools, &servers);
    }
}
fn publish(row: &mut V, data: &V, cwd: &str, tools: &[V], servers: &[V]) {
    let mut plugins = BTreeMap::new();
    let names: Vec<_> = enabled(&data, &cwd)
        .into_keys()
        .take(1024)
        .map(|name| {
            if let Some((ns, _)) = name.split_once(':') {
                plugins.insert(ns.to_owned(), json!({"name":ns}));
                json!({"name":name,"pluginId":ns})
            } else {
                json!({"name":name})
            }
        })
        .collect();
    row["skills"] = json!(names);
    row["agentCapabilities"] = json!({"autoSelect":true,"skills":names,"plugins":plugins.into_values().collect::<Vec<_>>(),"tools":tools,"mcpServers":servers});
}
// Only the managed local directory owns this scanner. No execution RPC is pooled here.
struct Scan {
    stamp: String,
    exe: PathBuf,
    rpc: Rpc,
    _dir: tempfile::TempDir,
    config: String,
    tools: Vec<V>,
    servers: Vec<V>,
    pages: BTreeMap<String, V>,
    last: std::time::Instant,
}
static LOCAL: tokio::sync::Mutex<Option<Scan>> = tokio::sync::Mutex::const_new(None);

async fn config_id(rpc: &mut Rpc, cwd: &str) -> Result<String> {
    let response = rpc
        .request(181, "config/read", json!({"cwd":cwd,"includeLayers":true}))
        .await?;
    ensure!(
        response["config"].is_object() && response["layers"].is_array(),
        "CONFIG_UNVERIFIED"
    );
    Ok(hash(&response.to_string()))
}

async fn start_scan(exe: &Path, stamp: &str) -> Result<Scan> {
    let dir = tempfile::tempdir()?;
    let mut rpc = Rpc::spawn_mode(exe, false, Some(dir.path())).await?;
    ensure!(rpc.signed_in().await?, "LOGIN_REQUIRED");
    let config = config_id(&mut rpc, dir.path().to_str().context("INVALID_PATH")?).await?;
    let (tools, servers) = inventory(&mut rpc).await?;
    Ok(Scan {
        stamp: stamp.into(),
        exe: exe.to_owned(),
        rpc,
        _dir: dir,
        config,
        tools,
        servers,
        pages: BTreeMap::new(),
        last: std::time::Instant::now(),
    })
}

async fn fill(scan: &mut Scan, items: &mut [V]) -> Result<()> {
    let mut dirs = vec![];
    for row in items.iter_mut() {
        if row["toolId"] != "codex" || row["readOnly"] == true || !row["skills"].is_array() {
            continue;
        }
        let Some(cwd) = row["path"]
            .as_str()
            .filter(|p| Path::new(p).is_absolute())
            .map(str::to_owned)
        else {
            continue;
        };
        if !Path::new(&cwd).is_dir() {
            continue;
        }
        if let Some(caps) = scan.pages.get(&cwd) {
            row["skills"] = caps["skills"].clone();
            row["agentCapabilities"] = caps.clone();
        } else if !dirs.contains(&cwd) && config_id(&mut scan.rpc, &cwd).await? == scan.config {
            dirs.push(cwd);
        }
    }
    if dirs.is_empty() {
        return Ok(());
    }
    let data = query(&mut scan.rpc, &dirs, false).await?;
    for row in items {
        if row["toolId"] != "codex" || row["readOnly"] == true || !row["skills"].is_array() {
            continue;
        }
        let Some(cwd) = row["path"]
            .as_str()
            .filter(|p| dirs.iter().any(|d| d == p))
            .map(str::to_owned)
        else {
            continue;
        };
        if list(&data["data"])
            .iter()
            .filter(|r| r["cwd"].as_str().is_some_and(|s| same_dir(s, &cwd)))
            .count()
            != 1
        {
            continue;
        }
        publish(row, &data, &cwd, &scan.tools, &scan.servers);
        if scan.pages.len() < 256 {
            scan.pages.insert(cwd, row["agentCapabilities"].clone());
        }
    }
    Ok(())
}

pub async fn local_page(exe: &Path, stamp: &str, data: &mut V) {
    let Some(items) = data["items"].as_array_mut() else {
        return;
    };
    if !items
        .iter()
        .any(|row| row["toolId"] == "codex" && row["readOnly"] != true && row["skills"].is_array())
    {
        return;
    }
    let mut lock = LOCAL.lock().await;
    let old = lock
        .take()
        .filter(|s| s.stamp == stamp && s.exe == exe && s.last.elapsed() < Duration::from_secs(60));
    let fresh = old.is_none();
    let result = async {
        let mut scan = match old {
            Some(s) => s,
            None => start_scan(exe, stamp).await?,
        };
        fill(&mut scan, items).await?;
        scan.last = std::time::Instant::now();
        Ok::<_, anyhow::Error>(scan)
    }
    .await;
    if let Ok(scan) = result {
        if fresh {
            let generation = stamp.to_owned();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    let mut slot = LOCAL.lock().await;
                    let Some(s) = slot.as_ref().filter(|s| s.stamp == generation) else {
                        break;
                    };
                    if s.last.elapsed() >= Duration::from_secs(60) {
                        *slot = None;
                        break;
                    }
                }
            });
        }
        *lock = Some(scan);
    }
}

pub(super) async fn inventory(rpc: &mut Rpc) -> Result<(Vec<V>, Vec<V>)> {
    let mut tools = vec![];
    let mut servers = vec![];
    let mut cursor = V::Null;
    for page in 0..8 {
        let d = rpc
            .request(
                170 + page,
                "mcpServerStatus/list",
                json!({"detail":"toolsAndAuthOnly","cursor":cursor}),
            )
            .await?;
        for server in list(&d["data"]) {
            let Some(ns) = server["name"].as_str().filter(|s| part(s)) else {
                continue;
            };
            let Some(entries) = server["tools"].as_object().filter(|x| !x.is_empty()) else {
                continue;
            };
            servers.push(json!({"name":ns}));
            for name in entries.keys().filter(|s| part(s)) {
                tools.push(json!({"name":format!("{ns}:{name}")}));
                if tools.len() == 1024 {
                    return Ok((tools, servers));
                }
            }
        }
        cursor = d["nextCursor"].clone();
        if !cursor.is_string() {
            break;
        }
    }
    Ok((tools, servers))
}

pub(super) async fn input(rpc: &mut Rpc, cwd: &Path, name: &str) -> Result<V> {
    let cwd = cwd.to_str().context("SKILL_UNAVAILABLE")?;
    let data = tokio::time::timeout(Duration::from_secs(6), query(rpc, &[cwd.to_owned()], true))
        .await
        .context("SKILL_UNAVAILABLE")?
        .context("SKILL_UNAVAILABLE")?;
    resolve(&data, cwd, name)
}

fn resolve(data: &V, cwd: &str, name: &str) -> Result<V> {
    let path = enabled(data, cwd)
        .remove(name)
        .context("SKILL_UNAVAILABLE")?;
    let native = list(&data["data"])
        .iter()
        .flat_map(|r| list(&r["skills"]))
        .find(|s| s["path"] == path && s["enabled"] == true)
        .context("SKILL_UNAVAILABLE")?;
    Ok(json!({"type":"skill","name":native["name"],"path":path}))
}

#[test]
fn native_input_is_scoped_and_unambiguous() {
    #[cfg(windows)]
    assert!(same_dir(r"\\?\C:\test", "C:/test"));
    let cwd = std::env::temp_dir();
    let path = cwd.join("example/SKILL.md");
    let s = json!({"name":"demo.v2-test","enabled":true,"path":path,"scope":"user","description":"private"});
    let mut v = json!({"data":[{"cwd":cwd,"errors":[],"skills":[s]}]});
    let c = cwd.to_str().unwrap();
    let n = "demo.v2-test";
    assert_eq!(
        resolve(&v, c, n).unwrap(),
        json!({"type":"skill","name":n,"path":path})
    );
    assert!(resolve(&v, "other", n).is_err());
    for bad in ["", "../x", "a/b", "a b", "/demo", "a:b:c"] {
        assert!(!valid(bad))
    }
    for (key, val) in [
        ("enabled", json!(false)),
        ("pluginId", json!("plugin")),
        ("scope", json!("plugin")),
        ("dependencies", json!({"tools":[{}]})),
        ("path", json!("relative/SKILL.md")),
    ] {
        let mut t = v.clone();
        t["data"][0]["skills"][0][key] = val;
        assert!(resolve(&t, c, n).is_err());
    }
    v["data"][0]["errors"] = json!([{"path":cwd.join("other/SKILL.md")}]);
    assert!(resolve(&v, c, n).is_ok());
    v["data"][0]["errors"] = json!([{"path":path}]);
    assert!(resolve(&v, c, n).is_err());
    v["data"][0]["errors"] = json!([]);
    let mut plugin = v.clone();
    plugin["data"][0]["skills"][0]["pluginId"] = json!("plug@vendor");
    assert!(resolve(&plugin, c, "plug:demo.v2-test").is_ok());
    v["data"][0]["skills"] = json!([s, s]);
    assert!(resolve(&v, c, n).is_err());
}
#[tokio::test]
#[ignore = "local Codex inventory only; never start a turn"]
async fn local_scan_probe() -> Result<()> {
    let exe = PathBuf::from(std::env::var("SNV_PROBE_CODEX")?);
    let root = tempfile::tempdir()?;
    let mut items = vec![];
    for i in 0..6 {
        let cwd = root.path().join(format!("p{i}"));
        let dir = cwd.join(format!(".agents/skills/fixture-{i}"));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: fixture-{i}\ndescription: Temporary example\n---\nExample."),
        )?;
        items.push(json!({"toolId":"codex","path":cwd,"skills":[],"readOnly":false}));
    }
    for (stamp, range) in [("one", 0..5), ("one", 5..6), ("one", 0..1), ("two", 0..1)] {
        let mut page = json!({"items":&items[range.clone()]});
        let start = std::time::Instant::now();
        local_page(&exe, stamp, &mut page).await;
        eprintln!(
            "page {:?} {:?} skills {} tools {}",
            range,
            start.elapsed(),
            list(&page["items"][0]["skills"]).len(),
            list(&page["items"][0]["agentCapabilities"]["tools"]).len()
        );
        for (i, row) in range.clone().zip(list(&page["items"])) {
            let names: Vec<_> = list(&row["skills"])
                .iter()
                .filter_map(|s| s["name"].as_str())
                .filter(|n| n.starts_with("fixture-"))
                .collect();
            if stamp == "two" {
                assert!(names.is_empty())
            } else {
                assert_eq!(names, [format!("fixture-{i}")])
            }
        }
        if range.end == 5 {
            std::fs::remove_file(root.path().join("p0/.agents/skills/fixture-0/SKILL.md"))?;
        }
    }
    *LOCAL.lock().await = None;
    Ok(())
}
