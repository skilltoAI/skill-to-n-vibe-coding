#!/bin/sh
set -eu
cd "$(dirname "$0")"
test "$(id -u)" -eq 0 || { echo "Run as root" >&2; exit 1; }
install -d -m 0755 /opt/skillto-n-vibe
install -d -m 0700 /etc/skillto-n-vibe
conf=/etc/skillto-n-vibe/service.env
if [ ! -e "$conf" ]; then
  umask 077
  printf '%s\n' "SNV_ADMIN_TOKEN=$(openssl rand -hex 32)" > "$conf"
  cat >> "$conf" <<'ENV'
SNV_BIND=0.0.0.0:8838
SNV_RELAY=REPLACE_WITH_PUBLIC_IP:8838
SNV_HTTP=127.0.0.1:8844
SNV_ISSUER=https://www.skillto.ai
# For subscription checkout and order-status only. Set these to the platform's test environment first.
# SNV_WALLET=https://test.example.org/api/skillto-v2/network
# SNV_WALLET_TOKEN=REPLACE_WITH_TEST_TOKEN
ENV
fi
if grep -q '^SNV_RELAY=REPLACE' "$conf"; then
  echo "Set SNV_RELAY and test environment in $conf, then run again." >&2
  exit 2
fi
test -x ./skillto-n-vibe-control
install -m 0755 skillto-n-vibe-control /opt/skillto-n-vibe/skillto-n-vibe-control.new
mv -f /opt/skillto-n-vibe/skillto-n-vibe-control.new /opt/skillto-n-vibe/skillto-n-vibe-control
install -m 0644 skillto-n-vibe.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable skillto-n-vibe.service
systemctl restart skillto-n-vibe.service
systemctl is-active skillto-n-vibe.service
