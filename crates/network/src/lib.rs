use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
pub const UNIT: u64 = 100_000_000;
pub const LOGIN: u32 = 1;
pub const DIRECT: u32 = 2;
pub const PAY: u32 = 4;
pub const ACCEPT: u32 = 8;
pub const CONTROL: u32 = 16;
pub const HOST: u32 = 32;
pub const PUBLISH: u32 = 64;
pub const MAP: u32 = 128;
pub const REVERSE: u32 = 256;
pub const TERMINAL: u32 = 512;
pub const READ: u32 = 1024;
pub const WRITE: u32 = 2048;
pub const VIBE_USE: u32 = 4096;
pub const VIBE_HOST: u32 = 8192;
pub const ALL: u32 = 4095 | VIBE_USE | VIBE_HOST;
pub mod vibe;
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
pub fn nonce() -> String {
    hex::encode(rand::random::<[u8; 32]>())
}
pub fn hash(s: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(s.as_bytes()))
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Request {
    pub target: String,
    pub kind: String,
    pub route: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub credential: String,
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default)]
    pub entry: u16,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub temporary: bool,
    #[serde(default)]
    pub resume: bool,
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub limit: u64,
}
impl Request {
    pub fn check(&self, a: u32, b: u32) -> Result<()> {
        ensure!(
            self.credential.is_empty()
                || (!self.temporary && credential_allows(&self.credential, &self.kind)),
            "credential scope denied"
        );
        let (src, dst) = match self.kind.as_str() {
            "vibe" => {
                ensure!(self.credential.starts_with("v2-") && !self.temporary && self.limit == 0);
                (VIBE_USE, VIBE_HOST)
            }
            "desktop" => (CONTROL, HOST),
            "terminal" => (TERMINAL, TERMINAL),
            "files" => (READ, READ),
            "upload" => (WRITE, WRITE),
            "forward" => (MAP, PUBLISH),
            "reverse" => (MAP | PUBLISH, REVERSE),
            _ => anyhow::bail!("unknown business"),
        };
        let (s, d) = match self.route.as_str() {
            "direct" => (DIRECT, DIRECT),
            "relay" if self.confirm => (PAY, ACCEPT),
            _ => anyhow::bail!("explicit consent required"),
        };
        ensure!(
            a & (LOGIN | s | src) == LOGIN | s | src && b & (LOGIN | d | dst) == LOGIN | d | dst,
            "policy denied"
        );
        ensure!(!self.temporary || (!self.resume && !self.remember));
        ensure!(!self.resume || self.remember);

        let mapping = matches!(self.kind.as_str(), "forward" | "reverse");
        ensure!(!self.remember || mapping);
        ensure!(
            mapping == self.service.is_some() && mapping == (self.entry != 0),
            "invalid mapping"
        );
        Ok(())
    }
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Service {
    pub id: String,
    pub owner: String,
    pub protocol: String,
    pub port: u16,
    pub grantee: String,
    pub name: String,
}
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Ticket {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_secret: Option<String>,
    pub id: String,
    pub src: String,
    pub request: Request,
    pub service: Option<Service>,
    pub token: String,
    pub expires: u64,
}
impl Ticket {
    pub fn binding(&self) -> Result<String> {
        Ok(serde_json::to_string(&(
            &self.id,
            &self.src,
            &self.request,
            &self.service,
        ))?)
    }
    pub fn key(&self) -> String {
        hash(
            &serde_json::to_string(&(
                &self.src,
                &self.request.target,
                &self.request.kind,
                &self.request.service,
                self.request.entry,
            ))
            .unwrap(),
        )
    }
}
pub fn verify(key: &str, challenge: &str, sig: &str) -> Result<()> {
    use ed25519_dalek::{Signature, VerifyingKey};
    let bytes = hex::decode(key)?;
    let vk = VerifyingKey::from_bytes(bytes.as_slice().try_into()?)?;
    vk.verify_strict(
        challenge.as_bytes(),
        &Signature::from_slice(&hex::decode(sig)?)?,
    )?;
    Ok(())
}
pub mod agent;
pub mod pair;
pub fn inline_service(src: &str, r: &Request) -> Result<Option<Service>> {
    let Some(id) = r.service.as_deref().filter(|i| i.starts_with("inline:")) else {
        return Ok(None);
    };
    let parts = id.split(':').collect::<Vec<_>>();
    ensure!(
        parts.len() == 4
            && matches!(parts[1], "tcp" | "udp")
            && (parts[3] == "raw" || parts[1] == "tcp" && parts[3] == "http")
    );
    let port = parts[2].parse::<u16>()?;
    ensure!(port > 0 && r.entry > 0 && matches!(r.kind.as_str(), "forward" | "reverse"));
    let (owner, grantee) = if r.kind == "forward" {
        (r.target.as_str(), src)
    } else {
        (src, r.target.as_str())
    };
    Ok(Some(Service {
        id: id.into(),
        owner: owner.into(),
        grantee: grantee.into(),
        port,
        protocol: parts[1].into(),
        name: parts[3].into(),
    }))
}
pub mod link;
pub mod transfer;

pub mod login;

// Only public slot identifiers travel in tickets. Each slot has its own PAKE secret.
pub fn credential_allows(slot: &str, kind: &str) -> bool {
    let mapping = matches!(kind, "forward" | "reverse");
    if let Some(id) = slot.strip_prefix("v2-") {
        return id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    }
    match slot {
        "" => kind != "vibe",
        "desk" => kind == "desktop",
        "map" => mapping,
        "both" => mapping || kind == "desktop",
        _ => false,
    }
}
#[test]
fn scoped_credentials() {
    for kind in [
        "desktop", "forward", "reverse", "files", "upload", "terminal",
    ] {
        assert_eq!(credential_allows("desk", kind), kind == "desktop");
        assert_eq!(
            credential_allows("map", kind),
            matches!(kind, "forward" | "reverse")
        );
        assert_eq!(
            credential_allows("both", kind),
            matches!(kind, "desktop" | "forward" | "reverse")
        );
        assert!(!credential_allows("unknown", kind));
    }
}
