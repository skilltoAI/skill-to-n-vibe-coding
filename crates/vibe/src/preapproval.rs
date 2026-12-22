//! Provider-local two-step authorization. Never deserialize policy from RPC arguments.
use super::*;
pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS owner_permit_audit(permit TEXT,step INTEGER,task TEXT UNIQUE,at INTEGER,PRIMARY KEY(permit,step));")?;
    Ok(())
}
// Only the provider populates this field, after clearing any credential values.
pub(super) fn owner_text(scope: &V) -> bool {
    let p = &scope["ownerTextPolicy"];
    p["scope"] == "claude-text"
        && [
            ("provider", "deviceId"),
            ("receiver", "recipient"),
            ("grant", "id"),
        ]
        .iter()
        .all(|&(k, s)| {
            p[k].as_str()
                .is_some_and(|v| !v.is_empty() && scope[s] == v)
        })
}

pub(super) fn text_model(tool: &str, m: &V) -> bool {
    tool == "claude"
        && m["available"] == true
        && m["mode"] == "agent"
        && m["capabilities"] == json!(["text"])
        && m["requiresApproval"] != true
}

pub(super) fn plain(a: &V) -> bool {
    a["prompt"].is_string()
        && a.as_object().is_some_and(|o| {
            o.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "deviceId"
                        | "grantId"
                        | "revision"
                        | "toolId"
                        | "projectId"
                        | "sessionId" | "requireOwnerAuto"
                        | "reasoningEffort"
                        | "modelId"
                        | "prompt"
                        | "requestId"
                )
            })
        })
}

pub(super) fn consume(
    db: &Connection,
    policy: &V,
    actor: &str,
    grant: &str,
    id: &str,
    cwd: &Path,
    model: &str,
    prompt: &str,
    native: Option<&str>,
) -> Result<bool> {
    if policy.is_null() {
        return Ok(false);
    }
    if policy["receiver"] != actor
        || policy["model"] != model
        || model != "haiku"
        || !policy["expires"].as_u64().is_some_and(|t| t > now())
        || policy["cwd"].as_str().map(Path::new) != Some(cwd)
        || cwd.canonicalize().ok().as_deref() != Some(cwd)
        || !std::fs::read_dir(cwd).is_ok_and(|mut entries| entries.next().is_none())
    {
        return Ok(false);
    }
    let codes = list(&policy["approvedDigests"]);
    let permit = field(policy, "permit")?;
    if permit.len() != 64 || codes.len() != 2 {
        return Ok(false);
    }
    let step = if native.is_none() { 1 } else { 2 };
    if codes[step - 1] != hash(prompt) {
        return Ok(false);
    }
    if step==2&&!db.query_row("SELECT EXISTS(SELECT 1 FROM owner_permit_audit a JOIN tasks t ON t.id=a.task WHERE a.permit=? AND step=1 AND t.g=? AND t.state='completed' AND t.native=?)",params![permit,grant,native],|r|r.get::<_,bool>(0))?{
        return Ok(false)
    }
    ensure!(
        db.execute(
            "INSERT OR IGNORE INTO owner_permit_audit VALUES(?,?,?,unixepoch())",
            params![permit, step as i64, id]
        )? == 1,
        "PERMISSION_DENIED"
    );
    Host::record(
        db,
        id,
        json!({"type":"progress","stage":"approved","source":"owner_preapproved","step":step}),
    )?;
    Ok(true)
}
#[cfg(test)]
#[test]
fn exact_order_and_identity() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    db.execute_batch("CREATE TABLE tasks(id TEXT,g TEXT,state TEXT,native TEXT);CREATE TABLE events(task TEXT,seq INTEGER,body TEXT);INSERT INTO tasks VALUES('a','g','completed','thread')")?;
    let dir = tempfile::tempdir()?;
    let cwd = dir.path().canonicalize()?;
    let p = json!({"receiver":"peer","permit":network::nonce(),"expires":now()+100,"cwd":cwd,"model":"haiku","approvedDigests":[hash("one"),hash("two")]});
    let run = |actor, grant, id, prompt, native| {
        consume(&db, &p, actor, grant, id, &cwd, "haiku", prompt, native)
    };
    assert!(!run("other", "g", "a", "one", None)?);
    assert!(!run("peer", "g", "a", "one ", None)?);
    assert!(!run("peer", "g", "b", "two", Some("thread"))?);
    assert!(run("peer", "g", "a", "one", None)?);
    assert!(run("peer", "g", "a2", "one", None).is_err());
    assert!(!run("peer", "other", "b", "two", Some("thread"))?);
    assert!(!run("peer", "g", "b", "two", Some("other"))?);
    assert!(run("peer", "g", "b", "two", Some("thread"))?);
    assert!(run("peer", "g", "b2", "two", Some("thread")).is_err());
    Ok(())
}
