//! Local protocol v1. Never send the binding secret over the IPC transport.
use anyhow::{ensure, Context, Result};
use hmac::{Hmac, Mac};
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub fn nonce() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}
pub fn digest(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}
pub fn address() -> Result<String> {
    let base = dirs::home_dir().context("home")?;
    let id = &digest(&base.to_string_lossy())[..24];
    #[cfg(windows)]
    return Ok(format!(r"\\.\pipe\skillto-n-vibe-v1-{id}"));
    #[cfg(unix)]
    Ok(format!("/tmp/snv-{id}/v1.sock"))
}
pub async fn write<W: AsyncWrite + Unpin>(w: &mut W, v: &V) -> Result<()> {
    let b = serde_json::to_vec(v)?;
    ensure!(b.len() <= 12 * 1024 * 1024);
    w.write_u32(b.len() as u32).await?;
    w.write_all(&b).await?;
    w.flush().await?;
    Ok(())
}
pub async fn read<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> Result<V> {
    let n = r.read_u32().await? as usize;
    ensure!(n > 0 && n <= max);
    let mut b = vec![0; n];
    r.read_exact(&mut b).await?;
    Ok(serde_json::from_slice(&b)?)
}
fn mac(key: &str, kind: &str, nonce: &str, body: &str) -> Result<Hmac<Sha256>> {
    ensure!(key.len() == 64 && nonce.len() == 64);
    let mut h = Hmac::<Sha256>::new_from_slice(key.as_bytes())?;
    h.update(kind.as_bytes());
    h.update(nonce.as_bytes());
    h.update(body.as_bytes());
    Ok(h)
}
pub fn sign(key: &str, kind: &str, n: &str, v: &V) -> Result<V> {
    let b = v.to_string();
    let tag = hex::encode(mac(key, kind, n, &b)?.finalize().into_bytes());
    Ok(json!({"body":b,"tag":tag}))
}
pub fn check(key: &str, kind: &str, n: &str, v: &V) -> Result<V> {
    let b = v["body"].as_str().context("body")?;
    mac(key, kind, n, b)?.verify_slice(&hex::decode(v["tag"].as_str().context("tag")?)?)?;
    Ok(serde_json::from_str(b)?)
}
#[cfg(windows)]
pub type Client = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
pub type Client = tokio::net::UnixStream;
pub async fn connect() -> Result<Client> {
    #[cfg(windows)]
    return Ok(tokio::net::windows::named_pipe::ClientOptions::new().open(address()?)?);
    #[cfg(unix)]
    Ok(Client::connect(address()?).await?)
}
#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn rejects_replay_and_tamper() {
        let n = nonce();
        let k = nonce();
        let mut p = sign(&k, "req", &n, &json!(123)).unwrap();
        assert_eq!(check(&k, "req", &n, &p).unwrap(), json!(123));
        assert!(check(&k, "res", &n, &p).is_err());
        assert!(check(&k, "req", &nonce(), &p).is_err());
        p["body"] = json!("321");
        assert!(check(&k, "req", &n, &p).is_err());
    }
}
