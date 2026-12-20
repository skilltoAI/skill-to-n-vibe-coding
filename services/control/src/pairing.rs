use super::*;
pub(super) struct Pair {
    src: String,
    host: String,
    sub: String,
    pub until: u64,
    phase: u8,
    payload: V,
}
impl Db {
    pub(super) fn pending(&self, id: &str) -> Vec<V> {
        self.pairs
            .iter()
            .filter(|(_, p)| p.host == id && p.until > now() && matches!(p.phase, 0 | 2))
            .map(|(key, p)| json!({"id":key,"src":p.src,"phase":p.phase,"payload":p.payload}))
            .collect()
    }
    pub(super) fn pair_call(&mut self, u: &Login, op: &str, v: &V) -> Result<V> {
        let me = &u.device;
        if op == "pair" {
            let target = field(v, "target")?;
            ensure!(
                target != me && target.len() == 9 && target.bytes().all(|c| c.is_ascii_digit())
            );
            ensure!(self.policy(target)?.1 & LOGIN != 0);
            ensure!(
                self.sql.query_row(
                    "SELECT pair_version>=2 AND last_seen>unixepoch()-15 FROM devices WHERE id=?",
                    [target],
                    |r| r.get::<_, bool>(0)
                )?,
                "offline or upgrade required"
            );
            ensure!(
                self.pairs.len() < 512
                    && self
                        .pairs
                        .values()
                        .filter(|p| p.src == *me || p.host == target)
                        .count()
                        < 5,
                "rate limited"
            );
            let id = nonce();
            self.pairs.insert(
                id.clone(),
                Pair {
                    src: me.clone(),
                    host: target.into(),
                    sub: u.sub.clone(),
                    phase: 0,
                    until: now() + 30,
                    payload: V::Null,
                },
            );
            return Ok(json!({"id":id}));
        }
        if op == "removeSharedDevice" || op == "revokeCredential" {
            let revoke = op == "revokeCredential";
            let target = if revoke {
                me.as_str()
            } else {
                field(v, "target")?
            };
            let key = if revoke { field(v, "credential")? } else { "" };
            let tx = self.sql.unchecked_transaction()?;
            if revoke {
                tx.execute(
                    "DELETE FROM vibe_pairs WHERE host=? AND credential=?",
                    (target, key),
                )?;
                tx.execute(
                    "DELETE FROM paired_access WHERE device=? AND credential=?",
                    (target, key),
                )?;
            } else {
                tx.execute(
                    "DELETE FROM vibe_pairs WHERE host=? AND recipient=? AND src=?",
                    (target, &u.sub, me),
                )?;
                tx.execute(
                    "DELETE FROM paired_access WHERE device=? AND recipient=?",
                    (target, &u.sub),
                )?;
                tx.execute(
                    "DELETE FROM device_shares WHERE device=? AND recipient=?",
                    (target, &u.sub),
                )?;
            }
            audit(&tx, me, op, target)?;
            tx.commit()?;
            self.pairs
                .retain(|_, p| p.host != target || (!revoke && p.sub != u.sub));
            let ids = self
                .live
                .iter()
                .filter(|(_, l)| {
                    l.a.request.target == target
                        && if revoke {
                            l.a.request.credential == key
                        } else {
                            l.a.src == *me
                        }
                })
                .map(|(k, _)| k.clone())
                .collect::<Vec<_>>();
            for id in ids {
                self.stop(&id, "access removed")?
            }
            return Ok(json!({}));
        }
        let id = field(v, "id")?;
        if op == "mappingReady" || op == "mappingTest" {
            let l = self.live.get(id).context("closed")?;
            ensure!(l.started && l.a.service.is_some());
            if op == "mappingReady" {
                ensure!(l.a.request.target == *me);
                self.ready.insert(id.into(), true);
            } else {
                ensure!(l.a.src == *me)
            }
            return Ok(json!({"ready":self.ready.contains_key(id)}));
        }
        let p = self
            .pairs
            .get_mut(id)
            .filter(|p| p.until > now())
            .context("expired")?;
        if op == "pairPoll" {
            ensure!(*me == p.src && p.sub == u.sub);
            return Ok(json!({"phase":p.phase,"payload":p.payload}));
        }
        ensure!(num(v, "phase")? == p.phase as u64 && p.phase < 3);
        ensure!(if p.phase == 1 {
            p.src == *me && p.sub == u.sub
        } else {
            p.host == *me
        });
        let payload = &v["payload"];
        ensure!(payload.to_string().len() < 10000);
        let mut replaced = None;
        if p.phase == 2 && !payload.is_null() {
            let credential = field(&payload["grant"], "id")?;
            ensure!(credential.starts_with("v2-") && credential_allows(credential, "desktop"));
            let tx = self.sql.unchecked_transaction()?;
            let caps = payload["grant"]["caps"].as_array().context("caps")?;
            let vibe = caps.iter().any(|s| s == "vibe");
            let standard = caps.iter().any(|s| s != "vibe");
            ensure!(vibe || standard);
            if vibe {
                ensure!(payload["grant"]["recipient"] == p.src);
                ensure!(tx.query_row("SELECT count(*) FROM users u JOIN devices d USING(sub) WHERE (d.id=? AND d.sub=? AND (d.policy & u.policy & 4096)!=0) OR (d.id=? AND (d.policy & u.policy & 8192)!=0)",params![p.src,p.sub,me],|r|r.get::<_,i64>(0))?==2,"enable Vibe first");
            }
            tx.execute("INSERT INTO vibe_pairs(host,src,recipient,credential,vibe,standard) VALUES(?,?,?,?,?,?) ON CONFLICT(host,src) DO UPDATE SET credential=excluded.credential,recipient=excluded.recipient,vibe=excluded.vibe,standard=excluded.standard,revision=excluded.revision,created=unixepoch()",params![me,p.src,p.sub,credential,vibe,standard])?;
            replaced = Some(p.src.clone());
            audit(&tx, &p.src, "paired", me)?;
            tx.commit()?;
        }
        p.payload = payload.clone();
        p.phase += 1;
        if let Some(src) = replaced {
            let ids = self
                .live
                .iter()
                .filter(|(_, l)| l.a.src == src && l.a.request.target == *me)
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            for id in ids {
                self.stop(&id, "pair replaced")?;
            }
        }
        Ok(json!({}))
    }
}
