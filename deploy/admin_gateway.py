"""Loopback-only OIDC gateway for the nvibe Caddy site."""
import base64
import hashlib
import os
import secrets
import threading
import time
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlsplit

import jwt
import requests

ISSUER = "https://www.skillto.ai"
ORIGIN = "https://nvibe.skillto.ai"
CALLBACK = ORIGIN + "/admin/callback"
CLIENT = "skillto-n-vibe-admin"
SESSION = "__Host-nvadmin"
FLOW = "__Host-nvflow"
ROLES = (10, 100)
ALLOWED = {"overview", "grant", "policy", "stop", "revoke"}
lock = threading.Lock()
pending = {}
sessions = {}


def remember(store, lifetime, value):
    key = secrets.token_urlsafe(32)
    with lock:
        now = time.time()
        for old in list(store):
            if store[old][0] <= now:
                del store[old]
        if len(store) >= 2048:
            raise OverflowError
        store[key] = (now + lifetime, value)
    return key


def lookup(store, key, consume=False):
    with lock:
        item = store.pop(key, None) if consume else store.get(key)
        if item and item[0] > time.time():
            return item[1]


def oidc(path, **kwargs):
    response = requests.request("POST" if "data" in kwargs else "GET",
                                ISSUER + "/oauth2/" + path, timeout=6,
                                allow_redirects=False, **kwargs)
    if response.status_code in (400, 401, 403):
        raise PermissionError
    if response.status_code != 200:
        raise ConnectionError
    return response.json()


def check_role(subject, access):
    user = oidc("userinfo", headers={"Authorization": "Bearer " + access})
    if user.get("sub") != subject or user.get("role") not in ROLES:
        raise PermissionError


def exchange(code, verifier, nonce):
    tokens = oidc("token", data=dict(grant_type="authorization_code", code=code,
                  redirect_uri=CALLBACK, client_id=CLIENT, code_verifier=verifier))
    identity = tokens["id_token"]
    kid = jwt.get_unverified_header(identity)["kid"]
    keys = jwt.PyJWKSet.from_dict(oidc("jwks"))
    claims = jwt.decode(identity, keys[kid].key, algorithms=["RS256"],
                        audience=CLIENT, issuer=ISSUER,
                        options={"require": ["exp", "iat", "sub"], "strict_aud": True})
    if (claims.get("typ") != "id_token" or claims.get("nonce") != nonce
            or claims.get("role") not in ROLES or not claims["sub"]):
        raise PermissionError
    user = (claims["sub"], tokens["access_token"])
    check_role(*user)
    ttl = min(900, int(claims["exp"] - time.time()))
    if ttl <= 0:
        raise PermissionError
    return remember(sessions, ttl, user), ttl


class Gateway(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass  # Never log callback codes or request headers.

    def reply(self, status, body=b"", mime="text/plain; charset=utf-8", location=None, cookies=()):
        self.send_response(status)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        if location:
            self.send_header("Location", location)
        for name, value, ttl in cookies:
            self.send_header("Set-Cookie", f"{name}={value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={ttl}")
        self.end_headers()
        self.wfile.write(body)

    def start_login(self):
        state, nonce, verifier = (secrets.token_urlsafe(32) for _ in range(3))
        flow = remember(pending, 300, (state, nonce, verifier))
        digest = hashlib.sha256(verifier.encode()).digest()
        query = urlencode(dict(client_id=CLIENT, redirect_uri=CALLBACK,
                          response_type="code", scope="openid profile", state=state,
                          nonce=nonce, code_challenge_method="S256", prompt="login",
                          code_challenge=base64.urlsafe_b64encode(digest).decode().rstrip("=")))
        self.reply(302, location=ISSUER + "/oauth2/authorize?" + query,
                   cookies=[(FLOW, flow, 300)])

    def dispatch(self):
        url = urlsplit(self.path)
        cookies = SimpleCookie(self.headers.get("Cookie", ""))
        sid = cookies[SESSION].value if SESSION in cookies else ""
        if self.command == "GET":
            if url.path == "/admin/callback":
                query = parse_qs(url.query)
                flow = lookup(pending, cookies[FLOW].value, True) if FLOW in cookies else None
                if not flow or query.get("state") != [flow[0]] or len(query.get("code", [])) != 1:
                    return self.reply(400, "登录已失效，请重新打开 /admin".encode())
                key, ttl = exchange(query["code"][0], flow[2], flow[1])
                lookup(sessions, sid, True)
                return self.reply(303, location="/admin", cookies=[(FLOW, "", 0), (SESSION, key, ttl)])
            if url.path == "/admin/signed-out":
                return self.reply(200, "已退出企业控制台。".encode())
            if url.path in ("/admin", "/admin/"):
                if not lookup(sessions, sid):
                    return self.start_login()
                return self.reply(200, Path("index.html").read_bytes(), "text/html; charset=utf-8")
            if url.path == "/admin/admin.js" and lookup(sessions, sid):
                return self.reply(200, Path("admin.js").read_bytes(), "text/javascript")
            return self.reply(404)

        if self.headers.get("Origin") != ORIGIN:
            return self.reply(403)
        if url.path == "/admin/logout":
            lookup(sessions, sid, True)
            return self.reply(204, cookies=[(SESSION, "", 0)])
        op = url.path.removeprefix("/admin/api/")
        if op not in ALLOWED or self.headers.get_content_type() != "application/json":
            return self.reply(404)
        user = lookup(sessions, sid)
        if not user:
            return self.reply(401)
        size = int(self.headers.get("Content-Length", "-1"))
        if not 0 < size <= 16384:
            return self.reply(400)
        body = self.rfile.read(size)
        try:
            check_role(*user)
        except PermissionError:
            lookup(sessions, sid, True)
            raise
        if not lookup(sessions, sid):
            return self.reply(401)
        response = requests.post("http://127.0.0.1:8844/api/v1/admin-" + op,
                                 data=body, headers={"Content-Type": "application/json",
                                 "Authorization": "Bearer " + os.environ["SNV_ADMIN_TOKEN"]},
                                 timeout=8, allow_redirects=False)
        if op != "overview":
            print("admin", user[0], op, response.status_code, flush=True)
        self.reply(response.status_code, response.content, "application/json")

    def do_GET(self):
        try:
            self.dispatch()
        except (PermissionError, jwt.InvalidTokenError):
            self.reply(403, "仅允许 SkillTo.ai 管理员访问，请返回 /admin 重新登录。".encode())
        except OverflowError:
            self.reply(429)
        except Exception as error:
            print(type(error).__name__, flush=True)
            self.reply(502, "服务暂时不可用，请稍后重试。".encode())

    do_POST = do_GET


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", 8845), Gateway).serve_forever()
