//! Artifacts can originate only from a validated, completed Codex image event.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
pub const ID: &str = "codex:image_generation";
const LIMIT: usize = 16 * 1024 * 1024;
const CHUNK: usize = 48 * 1024;
pub(super) fn allowed(tool: &str, m: &V) -> bool {
    tool == "codex"
        && m["id"] == ID
        && m["mode"] == "agent"
        && m["source"] == "builtin"
        && m["capabilities"] == json!(["image"])
        && m["evidence"] == "modelProvider/capabilities/read"
        && m["baseModelId"].as_str().is_some_and(|id| !id.is_empty())
        && m["requiresApproval"] == true
}
pub(super) fn decode(item: &V) -> Result<Vec<u8>> {
    ensure!(
        item["type"] == "imageGeneration"
            && item["status"] == "completed"
            && item["failure"].is_null()
            && (item["inputImages"].is_null() || item["inputImages"] == json!([])),
        "PROVIDER_FAILED"
    );
    // No filesystem, fileId dereferencing or URL fallback, including on old protocols.
    let encoded = item["result"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("UNSUPPORTED")?;
    let bytes = STANDARD.decode(
        encoded
            .strip_prefix("data:image/png;base64,")
            .unwrap_or(encoded),
    )?;
    ensure!(bytes.len() <= LIMIT, "RESPONSE_TOO_LARGE");
    let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info()?;
    let size = reader.output_buffer_size().context("UNSUPPORTED")?;
    ensure!(
        size <= 64 * 1024 * 1024 && reader.info().animation_control.is_none(),
        "RESPONSE_TOO_LARGE"
    );
    reader.next_frame(&mut vec![0; size])?;
    Ok(bytes)
}
impl Host {
    pub(super) fn save_image(&self, id: &str, bytes: Vec<u8>) -> Result<()> {
        let aid = network::nonce();
        let mut s = self.state.lock().unwrap();
        ensure!(s.jobs.contains_key(id), "AUTH_CHANGED");
        let tx = s.db.transaction()?;
        tx.execute(
            "INSERT INTO native_images(task,aid,content) VALUES(?,?,?)",
            params![id, aid, bytes],
        )?;
        Self::record(
            &tx,
            id,
            json!({"type":"artifact","artifactId":aid,"name":"output.png","mime":"image/png","size":bytes.len()}),
        )?;
        tx.commit()?;
        Ok(())
    }
}
pub(super) fn artifacts(db: &Connection, id: &str, a: &V) -> Result<V> {
    let item = db
        .query_row(
            "SELECT aid,length(content) FROM native_images WHERE task=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?;
    if a["artifactId"].is_null() {
        return Ok(
            json!({"items":item.map(|(aid,n)|json!({"artifactId":aid,"name":"output.png","mime":"image/png","size":n})).into_iter().collect::<Vec<_>>()}),
        );
    }
    let (aid, size) = item.context("PERMISSION_DENIED")?;
    ensure!(a["artifactId"] == aid, "PERMISSION_DENIED");
    let offset = if a["offset"].is_null() {
        0
    } else {
        a["offset"].as_i64().context("INVALID_ARGUMENT")?
    };
    ensure!((0..size).contains(&offset), "INVALID_ARGUMENT");
    let bytes = db.query_row(
        "SELECT substr(content,?,?) FROM native_images WHERE task=?",
        params![offset + 1, CHUNK as i64, id],
        |r| r.get::<_, Vec<u8>>(0),
    )?;
    let next = offset + bytes.len() as i64;
    Ok(json!({"base64":STANDARD.encode(bytes),"nextOffset":(next<size).then_some(next)}))
}
