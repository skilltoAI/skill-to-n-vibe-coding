#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
(cd apps/admin && npm ci --no-fund --no-audit && npm run build)
test -s apps/admin/dist/admin.js
cargo test --locked -p skillto-n-vibe-control
cargo build --locked --release -p skillto-n-vibe-control
mkdir -p release/linux
cp deploy/Caddyfile.example deploy/install.sh deploy/skillto-n-vibe.service "${CARGO_TARGET_DIR:-target}/release/skillto-n-vibe-control" release/linux/
chmod 755 release/linux/install.sh release/linux/skillto-n-vibe-control
tar czf release/skillto-n-vibe-linux-x64.tar.gz -C release/linux .
