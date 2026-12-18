//! Relative paths are interpreted by the receiving OS within an explicit directory capability.
use super::{link::*, *};
use anyhow::Context;
use cap_std::fs::Dir;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
};
use tokio::sync::Mutex;
pub fn root(path: &Path) -> Result<Dir> {
    std::fs::create_dir_all(path)?;
    Ok(Dir::open_ambient_dir(path, cap_std::ambient_authority())?)
}
fn path<'a>(v: &'a V, key: &str) -> Result<&'a str> {
    let name = v[key].as_str().context("path")?;
    ensure!(
        name.len() < 1024
            && !name.is_empty()
            && !name.contains([':', '\\', '\0'])
            && !name.starts_with('/')
            && !name.split('/').any(|p| p == "..")
    );
    Ok(name)
}
pub fn file_op(root: &Dir, v: &V, write: bool) -> Result<(V, Vec<u8>)> {
    let name = path(v, "path")?;
    let cmd = v["op"].as_str().context("operation")?;
    if cmd == "list" {
        let mut entries = Vec::new();
        for item in root.read_dir(name)?.take(1024) {
            let file = item?;
            let ft = file.file_type()?;
            if ft.is_symlink() {
                continue;
            }
            entries.push(json!({"name":file.file_name().to_string_lossy(),"dir":ft.is_dir(),"size":file.metadata()?.len()}));
        }
        return Ok((json!({"files":entries}), vec![]));
    }
    if cmd == "hash" || cmd == "read" {
        ensure!(!write, "read access required");
        let mut f = root.open(name)?;
        let len = f.metadata()?.len();
        if cmd == "hash" {
            let mut h = Sha256::new();
            std::io::copy(&mut f, &mut h)?;
            return Ok((
                json!({"sha256":hex::encode(h.finalize()),"size":len}),
                vec![],
            ));
        }
        let offset = v["offset"].as_u64().unwrap_or(0);
        ensure!(offset <= len);
        f.seek(SeekFrom::Start(offset))?;
        let mut data = vec![0; 65536];
        let n = f.read(&mut data)?;
        data.truncate(n);
        return Ok((json!({"size":len}), data));
    }
    ensure!(write, "read-only");
    match cmd {
        "mkdir" => root.create_dir(name)?,
        "rename" => root.rename(name, root, path(v, "to")?)?,
        "delete" => {
            if root.symlink_metadata(name)?.is_dir() {
                root.remove_dir(name)?
            } else {
                root.remove_file(name)?
            }
        }
        _ => anyhow::bail!("unsupported"),
    }
    Ok((json!({"ok":true}), vec![]))
}
struct FileStream {
    stream: Stream,
    keys: Arc<Keys>,
    id: u64,
    tx: u64,
    rx: u64,
}
impl FileStream {
    async fn put(&mut self, b: Vec<u8>) -> Result<()> {
        let sealed = self.keys.seal(self.id, self.tx, b)?;
        self.tx += 1;
        send(&mut self.stream.0, &sealed).await
    }
    async fn get(&mut self) -> Result<Vec<u8>> {
        let b = read(&mut self.stream.1, 131072).await?;
        let b = self.keys.open(self.id, self.rx, b)?;
        self.rx += 1;
        Ok(b)
    }
    async fn say(&mut self, v: V) -> Result<()> {
        self.put(serde_json::to_vec(&v)?).await
    }
    async fn hear(&mut self) -> Result<V> {
        let v: V = serde_json::from_slice(&self.get().await?)?;
        ensure!(v.get("error").is_none(), "file request rejected");
        Ok(v)
    }
}
fn partial(dir: &Dir, name: &str) -> Result<(String, cap_std::fs::File)> {
    let tmp = format!("{name}.snv-part");
    ensure!(!dir.try_exists(name)?, "目标已存在");
    let f = dir.open_with(
        &tmp,
        cap_std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .read(true),
    )?;
    Ok((tmp, f))
}
async fn receive(s: &mut FileStream, dir: &Dir, name: &str) -> Result<V> {
    let (tmp, mut f) = partial(dir, name)?;
    let n = f.metadata()?.len();
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    s.say(json!({"offset":n})).await?;
    loop {
        let data = s.get().await?;
        if data.is_empty() {
            break;
        }
        f.write_all(&data)?;
        h.update(&data);
    }
    let manifest = s.hear().await?;
    ensure!(
        manifest["sha256"] == hex::encode(h.finalize()) && manifest["size"] == f.metadata()?.len(),
        "SHA-256 mismatch"
    );
    f.sync_all()?;
    drop(f);
    ensure!(!dir.try_exists(name)?);
    dir.rename(tmp, dir, name)?;
    s.say(manifest.clone()).await?;
    Ok(manifest)
}
async fn transmit(s: &mut FileStream, dir: &Dir, name: &str) -> Result<V> {
    let mut f = dir.open(name)?;
    let len = f.metadata()?.len();
    let mut offset = s.hear().await?["offset"].as_u64().context("offset")?;
    ensure!(offset <= len);
    let mut buf = vec![0; 65536];
    let mut h = Sha256::new();
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        let skip = offset.min(n as u64);
        offset -= skip;
        if n > skip as usize {
            s.put(buf[skip as usize..n].to_vec()).await?;
        }
    }
    s.put(vec![]).await?;
    s.say(json!({"size":len,"sha256":hex::encode(h.finalize())}))
        .await?;
    s.hear().await
}
pub struct Files {
    pub channel: Channel,
    pub write: bool,
    counter: Mutex<u64>,
}
impl Files {
    pub fn new(channel: Channel, write: bool) -> Self {
        Self {
            channel,
            write,
            counter: Mutex::new(1),
        }
    }
    async fn next(&self) -> Result<FileStream> {
        let mut counter = self.counter.lock().await;
        let id = *counter;
        *counter += 1;
        let stream = if self.channel.outgoing {
            self.channel.conn.open_bi().await?
        } else {
            self.channel.conn.accept_bi().await?
        };
        Ok(FileStream {
            stream,
            keys: self.channel.keys.clone(),
            id,
            rx: 0,
            tx: 0,
        })
    }
    pub async fn serve(&self, dir: &Dir) -> Result<()> {
        loop {
            let mut s = self.next().await?;
            let req = s.hear().await?;
            let name = path(&req, "path")?;
            let res = match req["op"].as_str() {
                Some("download") if !self.write => transmit(&mut s, dir, name).await,
                Some("upload") if self.write => receive(&mut s, dir, name).await,
                _ => match file_op(dir, &req, self.write) {
                    Ok((mut v, bytes)) => {
                        if req["op"] == "read" {
                            v["text"] = json!(String::from_utf8_lossy(&bytes[..bytes.len().min(16384)]));
                            v["truncated"] = json!(bytes.len()>16384);
                        }
                        s.say(v).await.map(|_| V::Null)
                    },
                    Err(e) => Err(e),
                },
            };
            if res.is_err() {
                let _ = s.say(json!({"error":"denied"})).await;
            }
            let _ = s.stream.0.finish();
        }
    }
    pub async fn request(&self, dir: &Dir, req: V) -> Result<V> {
        let mut s = self.next().await?;
        s.say(req.clone()).await?;
        let res = match req["op"].as_str() {
            Some("upload") if self.write => transmit(&mut s, dir, path(&req, "local")?).await,
            Some("download") if !self.write => receive(&mut s, dir, path(&req, "local")?).await,
            _ => s.hear().await,
        };
        let _ = s.stream.0.finish();
        res
    }
}
