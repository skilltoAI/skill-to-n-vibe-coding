//! Provider-only routing index. It never supplies an identity or authorizes a link.
use super::*;

pub(super) fn init(db:&Connection)->Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS directories(g TEXT,peer TEXT,stamp TEXT,body TEXT,PRIMARY KEY(g,peer));
    CREATE TABLE IF NOT EXISTS routes(g TEXT,project TEXT,sid TEXT,native TEXT,body TEXT,PRIMARY KEY(g,project,sid));
    CREATE UNIQUE INDEX IF NOT EXISTS native_route ON routes(g,project,native);")?;
    Ok(())
}

impl Host {
    pub fn install_directory(&self, g:&str,peer:&str, mut scope:V)->Result<V>{
        ensure!(scope["id"]==g,"AUTH_CHANGED");
        let mut state=self.state.lock().unwrap();
        ensure!(!state.revoked.contains(g),"AUTH_CHANGED");
        let tx=state.db.transaction()?;
        let rev=network::nonce();
        scope["catalogRevision"]=json!(rev);
        let mut more=scope["extra"].take();
        for r in std::iter::once(&mut scope).chain(more.as_array_mut().into_iter().flatten()){
            let tool=field(r,"toolId")?.to_owned();
            for p in r["projects"].as_array_mut().into_iter().flatten(){
                let project=project_key(&tool,field(p,"path")?);
                tx.execute("DELETE FROM routes WHERE g=? AND project=?",params![g,project])?;
                for item in list(&p["sessions"]){
                    let n=field(item,"id")?;
                    tx.execute("INSERT OR REPLACE INTO routes VALUES(?,?,?,?,?)",params![g,project,opaque(g,n),n,item.to_string()])?;
                }
                p["sessions"]=json!([]);
            }
        }
        scope["extra"]=more;
        tx.execute("INSERT OR REPLACE INTO directories VALUES(?,?,?,?)",params![g,peer,rev,scope.to_string()])?;
        tx.commit()?;
        Ok(scope)
    }
    pub fn directory(&self,g:&str,peer:&str)->Result<V>{
        let state=self.state.lock().unwrap();
        ensure!(!state.revoked.contains(g),"AUTH_CHANGED");
        let body:String=state.db.query_row("SELECT body FROM directories WHERE g=? AND peer=?",(g,peer),|r|r.get(0)).optional()?.context("CATALOG_REQUIRED")?;
        Ok(serde_json::from_str(&body)?)
    }
    pub(super) fn routes_for(&self,g:&str,p:&V,project:&str,a:&V,native:Option<&str>,all:bool)->Result<Vec<V>>{
        let sid=native.map(|n|opaque(g,n)).or_else(||a["sessionId"].as_str().map(String::from));
        if !all && sid.is_none(){return Ok(vec![]);}
        let mut rows=if all { self.sessions(g,p,&V::Null,project)? } else {
            list(&p["sessions"]).iter().filter(|r| r["id"].as_str().is_some_and(|id|Some(opaque(g,id))==sid)).cloned().collect()
        };
        let s=self.state.lock().unwrap();
        let mut q=s.db.prepare(if all {"SELECT body FROM routes WHERE g=?1 AND project=?2 AND ?3 IS NULL"}else{"SELECT body FROM routes WHERE g=?1 AND project=?2 AND sid=?3"})?;
        let mut known:HashSet<String>=rows.iter().filter_map(|r|r["id"].as_str().map(String::from)).collect();
        for x in q.query_map(params![g,project,if all{None}else{sid.as_deref()}],|r|r.get::<_,String>(0))?{
            let row:V=serde_json::from_str(&x?)?;
            if known.insert(field(&row,"id")?.to_owned()){rows.push(row);}
        }
        for r in &mut rows{
            r["sessionId"]=json!(opaque(g,field(r,"id")?));
            if let Some(o)=r.as_object_mut(){o.remove("actions");}
            if r["version"].is_null(){r["version"]=json!("1");}
        }
        Ok(rows)
    }
}


pub(super) fn remember(db:&Connection,id:&str,n:&str)->Result<()>{
 let (g,p,t):(String,String,i64)=db.query_row("SELECT g,project,stamp FROM tasks WHERE id=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
 db.execute("INSERT OR IGNORE INTO routes VALUES(?,?,?,?,?)",params![g,p,opaque(&g,n),n,json!({"id":n,"updatedAt":t,"title":format!("Vibe · {}",&opaque(&g,n)[..8])}).to_string()])?;
 Ok(())
}
