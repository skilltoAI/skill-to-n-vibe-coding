use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const SIZE: usize = 5;

fn label(text: &str) -> String {
    let s = text.trim();
    if s.lines().count() > 1
        || [
            "sk-",
            "Bearer ",
            "-----BEGIN",
            "token=",
            "password=",
            "api_key=",
            "://",
        ]
        .iter()
        .any(|x| s.to_ascii_lowercase().contains(&x.to_ascii_lowercase()))
        || s.split_whitespace().any(|w| w.len() > 32 && w.is_ascii())
    {
        return String::new();
    }
    s.chars().filter(|c| !c.is_control()).take(96).collect()
}

fn page(items: Vec<Value>, more: bool, partial: bool) -> Value {
    json!({"items":items,"more":more,"partial":partial})
}

fn sql_page(db: &Connection, codex: bool, project: Option<&str>, offset: usize) -> Result<Value> {
    sql_index_page(db, codex, project, offset, false)
}
fn sql_index_page(
    db: &Connection,
    codex: bool,
    project: Option<&str>,
    offset: usize,
    wide: bool,
) -> Result<Value> {
    indexed(db, codex, project, offset, wide, SIZE)
}
fn indexed(
    db: &Connection,
    codex: bool,
    project: Option<&str>,
    offset: usize,
    wide: bool,
    limit: usize,
) -> Result<Value> {
    let view = if codex {
        if db
            .prepare("SELECT name,updated_at_ms FROM threads LIMIT 0")
            .is_ok()
        {
            "SELECT id, cwd AS folder, coalesce(updated_at_ms,updated_at*1000) AS stamp, name AS title FROM threads WHERE archived=0 AND agent_role IS NULL"
        } else {
            "SELECT id, cwd AS folder, updated_at*1000 AS stamp, title FROM threads WHERE archived=0 AND agent_role IS NULL"
        }
    } else {
        "SELECT conversation_id AS id, coalesce(workspace_uris,'') AS folder, cast(round((julianday(last_modified_time)-2440587.5)*86400000) AS integer) AS stamp, title FROM conversation_summaries"
    };
    let view = if wide && codex && project.is_some() {
        view.replace("archived=0 AND ", "")
    } else {
        view.to_owned()
    };
    // A full local snapshot uses one grouped read of native rows. Workspace-less
    // Antigravity entries are not projects and must not invalidate other tools.
    if !wide && project.is_none() && limit == 100_000 {
        let mut groups = BTreeMap::<String,Vec<Value>>::new();
        let sql = format!("WITH native AS ({view}) SELECT folder,id,stamp,substr(title,1,256) FROM native WHERE folder IS NOT NULL AND folder<>'' ORDER BY stamp DESC,id LIMIT ?1");
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([(limit+1) as i64])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            ensure!(count<=limit,"INCOMPLETE_INDEX");
            let title: Option<String> = row.get(3)?;
            groups.entry(row.get(0)?).or_default().push(json!({
                "id":row.get::<_,String>(1)?, "updatedAt":row.get::<_,Option<i64>>(2)?,
                "title":label(title.as_deref().unwrap_or_default())
            }));
        }
        let mut top = indexed(db,codex,None,0,false,limit+1)?;
        let projects = top["items"].as_array_mut().unwrap();
        projects.retain(|p| p["key"].as_str().is_some_and(|key|!key.is_empty()));
        for p in projects {
            let key = p["key"].as_str().unwrap();
            p["sessions"] = json!(groups.remove(key).ok_or_else(||anyhow::anyhow!("INCOMPLETE_INDEX"))?);
        }
        ensure!(groups.is_empty(),"INCOMPLETE_INDEX");
        return Ok(top);
    }
    let query = if project.is_some() {
        format!(
            "WITH native AS ({view}) SELECT id,stamp,substr(title,1,256),count(*) OVER() FROM native WHERE folder=?1 ORDER BY stamp DESC,id LIMIT ?3 OFFSET ?2"
        )
    } else {
        format!(
            "WITH native AS ({view}) SELECT folder,max(stamp),null,count(*) OVER() FROM native WHERE ?1 IS NULL GROUP BY folder ORDER BY max(stamp) DESC,folder LIMIT ?3 OFFSET ?2"
        )
    };
    let mut stmt = db.prepare(&query)?;
    let mut rows = stmt.query(rusqlite::params![project, offset as i64, limit as i64])?;
    let mut items = vec![];
    let mut more = false;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let stamp: Option<i64> = row.get(1)?;
        more = row.get::<_, i64>(3)? > (offset + limit) as i64;
        items.push(if project.is_some() {
            let title: Option<String> = row.get(2)?;
            json!({"id":key,"title":label(title.as_deref().unwrap_or_default()),"updatedAt":stamp})
        } else {
            let path = if codex {
                key.trim_start_matches(r"\\?\").to_string()
            } else {
                let paths =
                    serde_json::from_str::<Vec<String>>(&key).unwrap_or_else(|_| vec![key.clone()]);
                paths
                    .iter()
                    .filter_map(|s| {
                        if Path::new(s).is_absolute() {
                            Some(s.clone())
                        } else {
                            tauri::Url::parse(s)
                                .ok()?
                                .to_file_path()
                                .ok()
                                .map(|p| p.display().to_string())
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            json!({"key":key,"path":path,"updatedAt":stamp})
        });
    }
    Ok(page(items, more, false))
}

// Read only bounded metadata windows, never return message bodies.
fn fields(path: &Path, tail: bool) -> Result<(Option<String>, Option<String>)> {
    let mut f = fs::File::open(path)?;
    let start = if tail {
        f.metadata()?.len().saturating_sub(32768)
    } else {
        0
    };
    f.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    f.take(if tail { 32768 } else { 65536 })
        .read_to_end(&mut bytes)?;
    let mut cwd = None;
    let mut title = None;
    for line in bytes.split(|b| *b == b'\n').skip(usize::from(start > 0)) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if v["type"] == "custom-title" || v["type"] == "ai-title" {
            if let Some(s) = v["customTitle"].as_str().or_else(|| v["aiTitle"].as_str()) {
                title = Some(label(s));
            }
        }
        if !tail && let Some(s) = v["cwd"].as_str().filter(|s| Path::new(s).is_absolute()) {
            cwd = Some(s.to_owned());
            break;
        }
    }
    Ok((cwd, title))
}

fn claude(
    root: &Path,
    project: Option<&str>,
    offset: usize,
    limit: usize,
    local: bool,
) -> Result<Value> {
    let mut groups = BTreeMap::new();
    let mut by_project=BTreeMap::<String,Vec<Value>>::new();
    let mut sessions = vec![];
    let mut partial = false;
    for dir in root.read_dir()? {
        let dir = dir?;
        if !dir.file_type()?.is_dir() || (local && !local_entry(&dir.path())) {
            continue;
        }
        let Ok(files) = dir.path().read_dir() else {
            partial = true;
            continue;
        };
        for entry in files.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "jsonl")
                || !entry.file_type()?.is_file()
                || (local && !local_entry(&path))
            {
                continue;
            }
            let Ok((Some(cwd), title)) = fields(&path, false) else {
                partial = true;
                continue;
            };
            let Ok(time) = entry.metadata().and_then(|m| m.modified()) else {
                partial = true;
                continue;
            };
            let stamp = time
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if let Some(key) = project {
                if cwd == key {
                    sessions.push((std::cmp::Reverse(stamp), path, title));
                }
            } else {
                if limit==100_000 {
                    let id=path.file_stem().unwrap_or_default().to_string_lossy();
                    by_project.entry(cwd.clone()).or_default().push(json!({"id":id,"title":title.unwrap_or_default(),"updatedAt":stamp}));
                }
                let last = groups.entry(cwd).or_insert(0u64);
                *last = (*last).max(stamp);
            }
        }
    }
    if project.is_some() {
        sessions.sort();
        let more = sessions.len() > offset + limit;
        let items = sessions
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(time, path, title)| {
                let id = path.file_stem().unwrap_or_default().to_string_lossy();
                let title = fields(&path, true)
                    .ok()
                    .and_then(|v| v.1)
                    .or(title)
                    .unwrap_or_default();
                json!({"id":id,"title":title,"updatedAt":time.0})
            })
            .collect();
        Ok(page(items, more, partial))
    } else {
        let mut rows: Vec<_> = groups.into_iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1));
        let more = rows.len() > offset + limit;
        let items = rows
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(path,time)|{
                let mut p=json!({"key":path,"path":path,"updatedAt":time});
                if let Some(mut rows)=by_project.remove(&path){
                    rows.sort_by_key(|r|std::cmp::Reverse(r["updatedAt"].as_u64()));
                    p["sessions"]=json!(rows);
                }
                p
            })
            .collect();
        Ok(page(items, more, partial))
    }
}

pub(super) fn read(data: &Value) -> Result<Value> {
    read_scope(data, false)
}
pub(super) fn read_scope(data: &Value, wide: bool) -> Result<Value> {
    read_limit(data, wide, SIZE, false)
}
pub(super) fn sync_index(data:&Value)->Result<Value>{
    read_limit(data,true,100000,false)
}
pub(super) fn local_index(data: &Value, limit: usize) -> Result<Value> {
    read_limit(data, false, limit, true)
}
fn read_limit(data: &Value, wide: bool, limit: usize, local: bool) -> Result<Value> {
    let home = dirs::home_dir().ok_or_else(|| anyhow::anyhow!("home"))?;
    let offset = data["offset"].as_u64().unwrap_or(0) as usize;
    let project = data["project"].as_str();
    ensure!(offset <= 1_000_000 && offset % SIZE == 0 && project.is_none_or(|s| s.len() <= 32768));
    let tool = data["tool"].as_str().unwrap_or_default();
    let path =
        match tool {
            "claude" => super::local_vibe::location("CLAUDE_CONFIG_DIR", home.join(".claude"))
                .join("projects"),
            "codex" => super::local_vibe::location("CODEX_HOME", home.join(".codex"))
                .join("state_5.sqlite"),
            "antigravity" => home.join(".gemini/antigravity/conversation_summaries.db"),
            _ => anyhow::bail!("unsupported"),
        };
    if local {
        ensure!(local_index_path(&path), "PERMISSION_DENIED");
    }
    if !path.try_exists()? {
        return Ok(page(vec![], false, false));
    }
    if tool == "claude" {
        return claude(&path, project, offset, limit, local);
    }
    ensure!(path.symlink_metadata()?.is_file());
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_millis(300))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
    if local {
        let tx = db.unchecked_transaction()?;
        let page = indexed(&tx, tool == "codex", project, offset, false, limit)?;
        tx.commit()?;
        Ok(page)
    } else if wide && limit!=SIZE {
        indexed(&db,tool=="codex",project,offset,true,limit)
    } else if wide {
        sql_index_page(&db, tool == "codex", project, offset, true)
    } else {
        sql_page(&db, tool == "codex", project, offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_index_paths() {
        assert!(!local_index_path(Path::new(r"\\example\index")));
        assert!(!local_index_path(Path::new("relative")));
        #[cfg(windows)]
        assert!(local_index_path(Path::new(r"C:\Windows")));
    }
    #[test]
    fn workspace_less_sessions_do_not_block_snapshot() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT,workspace_uris TEXT,last_modified_time TEXT,title TEXT);
            INSERT INTO conversation_summaries VALUES('a','','2020-01-01','a'),('b',NULL,'2020-02-01','b'),('c','/lab','2020-03-01','c');").unwrap();
        let page = indexed(&db,false,None,0,false,100_000).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(),1);
        assert_eq!(page["items"][0]["sessions"][0]["id"],"c");
    }
    #[test]
    fn native_pages() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,cwd TEXT,title TEXT,updated_at INTEGER,archived INTEGER,agent_role TEXT)").unwrap();
        assert_eq!(sql_page(&db, true, None, 0).unwrap()["items"], json!([]));
        for i in 0..7 {
            for j in 0..8 {
                db.execute(
                    "INSERT INTO threads VALUES(?1,?2,'test',?3,0,NULL)",
                    rusqlite::params![format!("{i}-{j}"), format!("/{i}/repo"), i * 10 + j],
                )
                .unwrap();
            }
        }
        db.execute(
            "INSERT INTO threads VALUES('archive','/6/repo','test',99,1,NULL)",
            [],
        )
        .unwrap();
        assert_eq!(
            sql_index_page(&db, true, Some("/6/repo"), 0, true).unwrap()["items"][0]["id"],
            "archive"
        );
        for (key, first, next, left) in [
            (None, "/6/repo", "/1/repo", 2),
            (Some("/6/repo"), "6-7", "6-2", 3),
        ] {
            let field = if key.is_some() { "id" } else { "key" };
            let a = sql_page(&db, true, key, 0).unwrap();
            let b = sql_page(&db, true, key, 5).unwrap();
            assert_eq!(a["items"].as_array().unwrap().len(), 5);
            assert_eq!(a["items"][0][field], first);
            assert_eq!(a["more"], true);
            assert_eq!(b["items"][0][field], next);
            assert_eq!(b["items"].as_array().unwrap().len(), left);
            assert_eq!(b["more"], false);
        }
        assert!(read(&json!({"tool":"../../"})).is_err());
        assert_eq!(label("Bearer secret"), "");
    }
}

fn local_entry(path: &Path) -> bool {
    let Ok(m) = path.symlink_metadata() else {
        return false;
    };
    if m.is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}
fn local_index_path(path: &Path) -> bool {
    if !path.is_absolute()
        || path.to_string_lossy().starts_with(r"\\")
        || path.to_string_lossy().starts_with("//")
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let Some(root) = path.ancestors().last() else {
            return false;
        };
        let name: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
        if !matches!(unsafe { GetDriveTypeW(name.as_ptr()) }, 2 | 3 | 6) {
            return false;
        }
    }
    for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let Ok(m) = p.symlink_metadata() else {
            continue;
        };
        if m.is_symlink() {
            return false;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
    }
    true
}
