use super::*;
use anyhow::Context;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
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
    if op == "login" && r.status() == reqwest::StatusCode::FORBIDDEN {
        let body = if r.content_length().is_some_and(|len| len <= 1024) {
            r.json::<V>().await.unwrap_or_default()
        } else {
            V::Null
        };
        let detail = match body["error"].as_str() {
            Some("device_challenge_expired") => "本次设备登录已过期，请从客户端重新发起登录。",
            Some("device_bound_to_other_account") => "本机已绑定其他账号，请使用原绑定账号登录。",
            Some("device_login_disabled") => "账号或设备的登录权限已停用，请联系管理员。",
            _ => "请从客户端重新发起登录。若仍失败，请联系管理员查验设备登录记录。",
        };
        anyhow::bail!("浏览器授权已返回，控制服务拒绝设备登录 (403 Forbidden)。{detail}");
    }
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
    save_session: impl FnOnce(&V) -> Result<()>,
) -> Result<V> {
    signin_with_identity(base, issuer, name, |_| Ok((key, None)), open, save_session).await
}

pub async fn signin_with_identity(
    base: &str,
    issuer: &str,
    name: &str,
    identity: impl FnOnce(&str) -> Result<([u8; 32], Option<[u8; 32]>)>,
    open: impl FnOnce(&str) -> Result<()>,
    save_session: impl FnOnce(&V) -> Result<()>,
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
        ("prompt", "login"),
        ("state", &state),
        ("nonce", n),
        ("code_challenge", &digest),
        ("code_challenge_method", "S256"),
    ]);
    open(url.as_str())?;
    let (mut browser, code) =
        tokio::time::timeout(Duration::from_secs(150), receive_callback(&listener, &state))
            .await
            .context("等待浏览器授权超时，请从客户端重新发起登录。")??;
    drop(listener);

    let result = async {
        let code = code.context("浏览器取消或拒绝了登录授权。")?;
        let exchange = http.post(strval(&meta, "token_endpoint")?).form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", CLIENT),
            ("redirect_uri", CALLBACK),
            ("code_verifier", &verifier),
        ]);
        let response = send(exchange, "验证官网登录授权", false).await?;
        ensure!(
            response.status().is_success(),
            "官网未能兑换本次登录授权 ({})，请从客户端重新发起登录。",
            response.status()
        );
        let tok: V = response.json().await.context("官网返回的登录响应无效。")?;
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
        let claims = verify_token(id, issuer, &jwks, Some(n)).context("无法验证官网返回的登录授权。")?;
        let sub = strval(&claims, "sub")?;
        ensure!(!sub.is_empty(), "missing account identity");
        let (key, alternative) = identity(sub)?;
        let proof = |bytes: &[u8; 32]| {
            let sk = SigningKey::from_bytes(bytes);
            json!({
                "signature": hex::encode(sk.sign(n.as_bytes()).to_bytes()),
                "key": hex::encode(sk.verifying_key().as_bytes())
            })
        };
        let mut request = proof(&key);
        request["id_token"] = json!(id);
        request["name"] = json!(name);
        request["challenge"] = json!(n);
        if let Some(bytes) = alternative {
            request["account_identity"] = proof(&bytes);
        }
        let session = post(base, "login", strval(&tok, "access_token")?, &request).await?;
        ensure!(session["used_account_identity"] != true || alternative.is_some());
        save_session(&session)?;
        Ok(session)
    }
    .await;

    // A browser closed during verification must not undo the desktop result.
    let (status, body) = if result.is_ok() {
        ("200 OK", "登录完成，请返回 skillto-n-vibe。\nSign-in complete. Return to skillto-n-vibe.")
    } else {
        ("400 Bad Request", "客户端未能完成登录，请返回 skillto-n-vibe 查看原因。\nSign-in failed. Return to skillto-n-vibe for details.")
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = tokio::time::timeout(Duration::from_secs(1), browser.write_all(response.as_bytes())).await;
    result
}

async fn receive_callback(listener: &TcpListener, state: &str) -> Result<(TcpStream, Option<String>)> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let mut line = Vec::new();
        let mut request = BufReader::new(&mut stream).take(8192);
        let complete = tokio::time::timeout(Duration::from_secs(3), async {
            request.read_until(b'\n', &mut line).await?;
            let mut header = Vec::new();
            loop {
                if request.read_until(b'\n', &mut header).await? == 0 {
                    return Ok::<_, std::io::Error>(false);
                }
                if header == b"\r\n" {
                    return Ok(true);
                }
                header.clear();
            }
        })
        .await;
        if !matches!(complete, Ok(Ok(true))) {
            continue;
        }
        let raw = String::from_utf8_lossy(&line);
        let mut parts = raw.split_whitespace();
        if parts.next() != Some("GET") {
            continue;
        }
        let Some(path) = parts.next().filter(|path| path.starts_with("/oidc/callback?")) else {
            continue;
        };
        let url = url::Url::parse(&format!("http://127.0.0.1:38179{path}"))?;
        let fields: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        if fields.get("state").map(String::as_str) == Some(state) {
            let code = fields.get("code").filter(|code| !code.is_empty()).cloned();
            return Ok((stream, code));
        }
    }
}

pub fn expired(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>()
        .and_then(|e| e.status())
        .is_some_and(|s| s.as_u16() == 401)
}
