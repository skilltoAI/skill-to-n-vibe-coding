use super::*;
use anyhow::Context;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
pub const CLIENT: &str = "skillto-n-vibe";
const CALLBACK: &str = "http://127.0.0.1:38179/oidc/callback";
fn strval<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str().context("missing field")
}
pub fn verify_token(token: &str, issuer: &str, keys: &V, challenge: Option<&str>) -> Result<V> {
    let (data, sig) = token.rsplit_once('.').context("token")?;
    let (h, c) = data.split_once('.').context("claims")?;
    let header: V = serde_json::from_slice(&B64.decode(h)?)?;
    ensure!(header["alg"] == "RS256" && header["kid"].is_string());
    let key = keys["keys"]
        .as_array()
        .context("jwks")?
        .iter()
        .find(|k| k["kid"] == header["kid"] && k["kty"] == "RSA")
        .context("signing key")?;
    RsaPublicKeyComponents {
        n: B64.decode(strval(key, "n")?)?,
        e: B64.decode(strval(key, "e")?)?,
    }
    .verify(
        &RSA_PKCS1_2048_8192_SHA256,
        data.as_bytes(),
        &B64.decode(sig)?,
    )
    .map_err(|_| anyhow::anyhow!("bad signature"))?;
    let claims: V = serde_json::from_slice(&B64.decode(c)?)?;
    ensure!(
        claims["iss"] == issuer
            && claims["aud"] == CLIENT
            && claims["exp"].as_u64().unwrap_or(0) > now()
            && claims["sub"].is_string()
    );
    if let Some(n) = challenge {
        ensure!(claims["typ"] == "id_token" && claims["nonce"] == n)
    } else {
        ensure!(claims["typ"] == "access_token")
    }
    Ok(claims)
}
fn client() -> Result<&'static reqwest::Client> {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(http) = HTTP.get() {
        return Ok(http);
    }
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    Ok(HTTP.get_or_init(|| http))
}

async fn send(
    request: reqwest::RequestBuilder,
    stage: &str,
    replay_safe: bool,
) -> Result<reqwest::Response> {
    // Only a connection failure before transmission permits retrying a write.
    let mut attempt = 0;
    loop {
        let result = request.try_clone().context("请求无法重建")?.send().await;
        let retry = match &result {
            Ok(response) => replay_safe && matches!(response.status().as_u16(), 502..=504),
            Err(err) => err.is_connect() || (replay_safe && (err.is_timeout() || err.is_request())),
        };
        if !retry || attempt == 2 {
            return result.map_err(|err| {
                let reason = if err.is_timeout() {
                    "连接超时"
                } else {
                    "网络连接失败"
                };
                anyhow::anyhow!(
                    "{stage}时{reason}（已尝试 {} 次），请检查网络和系统代理后重试。",
                    attempt + 1
                )
            });
        }
        attempt += 1;
        tokio::time::sleep(Duration::from_millis(350 * attempt)).await;
    }
}

pub async fn post(base: &str, op: &str, token: &str, data: &V) -> Result<V> {
    ensure!(base.starts_with("https://") || base.starts_with("http://127.0.0.1:"));
    let request = client()?
        .post(format!("{base}/api/v1/{op}"))
        .bearer_auth(token)
        .json(data);
    let r = send(request, "连接企业控制服务", op == "challenge").await?;
    if r.status().as_u16() == 401 {
        r.error_for_status_ref()?;
    }
    ensure!(
        r.status().is_success(),
        "请求被拒绝或授权过期 ({})",
        r.status()
    );
    Ok(r.json().await?)
}
pub async fn signin(
    base: &str,
    issuer: &str,
    name: &str,
    key: [u8; 32],
    open: impl FnOnce(&str) -> Result<()>,
) -> Result<V> {
    use ed25519_dalek::{Signer, SigningKey};
    ensure!(issuer.starts_with("https://") || issuer.starts_with("http://127.0.0.1:"));
    let http = client()?;
    let discovery = http.get(format!("{issuer}/.well-known/openid-configuration"));
    let meta: V = send(discovery, "读取官网登录配置", true)
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(meta["issuer"] == issuer);
    let challenge = post(base, "challenge", "", &json!({})).await?;
    let n = strval(&challenge, "challenge")?;
    let listener = TcpListener::bind("127.0.0.1:38179").await?;
    let verifier = nonce();
    let state = nonce();
    let digest = B64.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = url::Url::parse(strval(&meta, "authorization_endpoint")?)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", CLIENT),
        ("redirect_uri", CALLBACK),
        ("response_type", "code"),
        ("scope", "openid profile"),
        ("state", &state),
        ("nonce", n),
        ("code_challenge", &digest),
        ("code_challenge_method", "S256"),
    ]);
    open(url.as_str())?;
    let code=tokio::time::timeout(Duration::from_secs(150),async{
 loop{
 let(mut stream,_)=listener.accept().await?;
 let mut buf=[0;8192];let Ok(Ok(n))=tokio::time::timeout(Duration::from_secs(3),stream.read(&mut buf)).await else{continue};
 let raw=String::from_utf8_lossy(&buf[..n]);let Some(path)=raw.split_whitespace().nth(1)else{continue};
 if !path.starts_with("/oidc/callback?"){continue}
 let u=url::Url::parse(&format!("http://127.0.0.1:38179{path}"))?;
 let q:std::collections::HashMap<_,_>=u.query_pairs().into_owned().collect();
 if q.get("state")!=Some(&state){continue}
 let code=q.get("code").context("登录取消")?.clone();
 stream.write_all(b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nReturn to skillto-n-vibe.").await?;
 return Ok::<_,anyhow::Error>(code)
 }
 }).await??;
    let exchange = http.post(strval(&meta, "token_endpoint")?).form(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("client_id", CLIENT),
        ("redirect_uri", CALLBACK),
        ("code_verifier", &verifier),
    ]);
    let tok: V = send(exchange, "验证官网登录授权", false)
        .await?
        .error_for_status()?
        .json()
        .await?;
    let jwks: V = send(
        http.get(strval(&meta, "jwks_uri")?),
        "读取官网签名公钥",
        true,
    )
    .await?
    .error_for_status()?
    .json()
    .await?;
    let id = strval(&tok, "id_token")?;
    verify_token(id, issuer, &jwks, Some(n))?;
    let sk = SigningKey::from_bytes(&key);
    post(base,"login",strval(&tok,"access_token")?,&json!({"id_token":id,"name":name,"challenge":n,"signature":hex::encode(sk.sign(n.as_bytes()).to_bytes()),"key":hex::encode(sk.verifying_key().as_bytes())})).await
}

pub fn expired(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>()
        .and_then(|e| e.status())
        .is_some_and(|s| s.as_u16() == 401)
}
