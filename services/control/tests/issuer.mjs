// Loopback-only test provider. Keys, subjects and authorization codes exist for one test.
import { createServer } from "node:http";
import { generateKeyPairSync, createHash, randomBytes, sign } from "node:crypto";
import assert from "node:assert/strict";

const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
const encode = (o) => Buffer.from(JSON.stringify(o)).toString("base64url");
const client = "skillto-n-vibe";
const callback = "http://127.0.0.1:38179/oidc/callback";
const codes = new Map(), issued = new Map();
let issuer;
function token(typ, sub, nonce) {
  const body = encode({alg:"RS256",kid:"isolated"}) + "." + encode({
    typ, nonce, iss:issuer, sub, aud:client, exp:Math.floor(Date.now()/1000)+180
  });
  return body + "." + sign("RSA-SHA256", Buffer.from(body), privateKey).toString("base64url");
}
const server = createServer(async (req, res) => {
  const url = new URL(req.url, issuer);
  const send = obj => {
    res.writeHead(200, {"Content-Type":"application/json"});
    res.end(JSON.stringify(obj));
  };
  const q = url.searchParams;
  switch(url.pathname) {
    case "/.well-known/openid-configuration":
      return send({issuer, authorization_endpoint:issuer+"/oauth2/authorize",
        token_endpoint:issuer+"/oauth2/token", jwks_uri:issuer+"/oauth2/jwks"});
    case "/oauth2/authorize": {
      assert.equal(q.get("client_id"),client);
      assert.equal(q.get("redirect_uri"),callback);
      assert.equal(q.get("code_challenge_method"),"S256");
      assert.equal(q.get("scope"),"openid profile");
      assert.ok(q.get("state") && q.get("nonce"));
      const code = randomBytes(24).toString("hex");
      codes.set(code,q);
      res.writeHead(302,{Location:callback+"?"+new URLSearchParams({code,state:q.get("state")})});
      return res.end();
    }
    case "/oauth2/token": {
      let body = "";
      for await (const chunk of req) body += chunk;
      const form = new URLSearchParams(body);
      const grant = codes.get(form.get("code"));
      assert.ok(grant);
      codes.delete(form.get("code"));
      assert.equal(form.get("client_id"),client);
      assert.equal(form.get("redirect_uri"),callback);
      assert.equal(form.get("grant_type"),"authorization_code");
      assert.equal(createHash("sha256").update(form.get("code_verifier")).digest("base64url"),
        grant.get("code_challenge"));
      const sub = grant.get("test_account") || "test-subject";
      const access_token = token("access_token", sub);
      issued.set("Bearer "+access_token, sub);
      return send({access_token,id_token:token("id_token",sub,grant.get("nonce"))});
    }
    case "/oauth2/jwks":
      return send({keys:[{...publicKey.export({format:"jwk"}),kid:"isolated"}]});
    case "/oauth2/userinfo":
      assert.ok(issued.has(req.headers.authorization));
      return send({sub:issued.get(req.headers.authorization),username:"Integration"});
    default:
      res.writeHead(404); res.end();
  }
});
server.listen(0, "127.0.0.1", () => {
  issuer = "http://127.0.0.1:"+server.address().port;
  console.log(issuer);
});
setTimeout(() => process.exit(1), 60000).unref();
