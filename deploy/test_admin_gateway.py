import json
import threading
import time
import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

import jwt
import requests
from cryptography.hazmat.primitives.asymmetric import rsa

import admin_gateway as gateway


class AdminTest(unittest.TestCase):
    def test_login_and_revocation(self):
        server = gateway.ThreadingHTTPServer(("127.0.0.1", 0), gateway.Gateway)
        self.addCleanup(server.server_close)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        root = "http://127.0.0.1:%d/admin" % server.server_port
        key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
        pub = json.loads(jwt.algorithms.RSAAlgorithm.to_jwk(key.public_key()))
        pub["kid"] = "test"
        role = 1

        def provider(path, **kwargs):
            if path == "jwks":
                return {"keys": [pub]}
            if path == "userinfo":
                return {"role": role, "sub": "test"}
            self.assertEqual(path, "token")
            claims = dict(iss=gateway.ISSUER, sub="test", role=role, typ="id_token",
                          aud=gateway.CLIENT, nonce=params["nonce"][0],
                          exp=int(time.time()) + 60, iat=int(time.time()))
            token = jwt.encode(claims, key, algorithm="RS256", headers={"kid": "test"})
            return {"id_token": token, "access_token": "test"}

        with patch.object(gateway, "oidc", provider):
            for role in (1, 10, 100):
                start = requests.get(root, allow_redirects=False)
                params = parse_qs(urlsplit(start.headers["Location"]).query)
                result = requests.get(root + "/callback", allow_redirects=False,
                                      cookies=start.cookies.get_dict(),
                                      params={"state": params["state"][0], "code": "test"})
                if role == 1:
                    self.assertEqual(result.status_code, 403)
                    self.assertNotIn(gateway.SESSION, result.cookies)
                    continue
                self.assertEqual(result.status_code, 303)
                cookies = result.cookies.get_dict()
                self.assertEqual(requests.get(root, cookies=cookies).status_code, 200)
                role = 1
                denied = requests.post(root + "/api/overview", cookies=cookies,
                                       headers={"Origin": gateway.ORIGIN}, json={})
                self.assertEqual(denied.status_code, 403)
                self.assertIsNone(gateway.lookup(gateway.sessions, cookies[gateway.SESSION]))


if __name__ == "__main__":
    unittest.main()
