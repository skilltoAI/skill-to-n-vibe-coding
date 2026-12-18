//! A short-lived device pairing proof. Only public SPAKE messages and confirmation tags travel.
use anyhow::{Context, Result, ensure};
use ring::hmac;
use serde_json::{Value as V, json};
use spake2::{Ed25519Group, Identity, Password, Spake2};
type Exchange = Spake2<Ed25519Group>;
pub struct Challenges(Vec<(Exchange, V)>);
fn confirmation(g: &V) -> String {
    let mut g = g.clone();
    g.sort_all_objects();
    format!("host:{g}")
}
fn proof(key: &[u8], context: &str) -> String {
    hex::encode(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), context.as_bytes()).as_ref())
}
fn verify(key: &[u8], context: &str, v: &V) -> bool {
    let Some(tag) = v.as_str().and_then(|s| hex::decode(s).ok()) else {
        return false;
    };
    hmac::verify(
        &hmac::Key::new(hmac::HMAC_SHA256, key),
        context.as_bytes(),
        &tag,
    )
    .is_ok()
}
fn identities(id: &str, index: usize) -> (Identity, Identity) {
    (
        Identity::new(format!("snv/pair/v2/{id}/{index}").as_bytes()),
        Identity::new(b"snv/device"),
    )
}
pub fn challenge(id: &str, slots: Vec<(String, V)>) -> Result<(Challenges, V)> {
    ensure!(slots.len() <= 32);
    let mut states = vec![];
    let mut out = vec![];
    for (i, (pass, grant)) in slots.into_iter().enumerate() {
        let (a, b) = identities(id, i);
        let (s, m) = Exchange::start_b(&Password::new(pass.as_bytes()), &a, &b);
        states.push((s, grant));
        out.push(hex::encode(m));
    }
    Ok((Challenges(states), json!(out)))
}
pub struct Answers(Vec<Vec<u8>>);
pub fn answer(id: &str, pass: &str, v: &V) -> Result<(Answers, V)> {
    let list = v.as_array().context("invalid challenge")?;
    ensure!(!list.is_empty() && list.len() <= 32);
    let mut states = vec![];
    let mut response = vec![];
    for (i, m) in list.iter().enumerate() {
        let (a, b) = identities(id, i);
        let (s, msg) = Exchange::start_a(&Password::new(pass.as_bytes()), &a, &b);
        let key = s
            .finish(&hex::decode(m.as_str().context("challenge")?)?)
            .map_err(|_| anyhow::anyhow!("invalid challenge"))?;
        response.push(json!([hex::encode(msg), proof(&key, "client")]));
        states.push(key);
    }
    Ok((Answers(states), json!(response)))
}
impl Challenges {
    pub fn finish(self, v: &V) -> Result<V> {
        let mut result = None;
        for (i, (s, g)) in self.0.into_iter().enumerate() {
            let key = s
                .finish(&hex::decode(v[i][0].as_str().context("proof")?)?)
                .map_err(|_| anyhow::anyhow!("invalid proof"))?;
            if verify(&key, "client", &v[i][1]) {
                ensure!(result.is_none(), "ambiguous");
                result = Some(json!({"index":i,"grant":g,"tag":proof(&key,&confirmation(&g))}));
            }
        }
        result.context("invalid passcode")
    }
}
impl Answers {
    pub fn confirm(&self, v: &V) -> Result<V> {
        let k = self
            .0
            .get(v["index"].as_u64().context("denied")? as usize)
            .context("index")?;
        ensure!(
            verify(k, &format!("host:{}", &v["grant"]), &v["tag"]),
            "invalid confirmation"
        );
        Ok(v["grant"].clone())
    }
}
#[test]
fn proof_is_bound_to_pair_and_permissions() {
    let slots = || {
        vec![
            ("first".into(), json!({"id":"a"})),
            ("second".into(), json!({"id":"b"})),
        ]
    };
    let (host, c) = challenge("x", slots()).unwrap();
    let (client, a) = answer("x", "second", &c).unwrap();
    let mut r = host.finish(&a).unwrap();
    assert_eq!(client.confirm(&r).unwrap()["id"], "b");
    r["grant"]["id"] = json!("a");
    assert!(client.confirm(&r).is_err());
    for (id, pwd) in [("x", "wrong"), ("y", "first")] {
        let (h, c) = challenge("x", slots()).unwrap();
        assert!(h.finish(&answer(id, pwd, &c).unwrap().1).is_err())
    }
}
