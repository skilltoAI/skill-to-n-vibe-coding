#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
(cd apps/admin && npm ci --no-fund --no-audit && npm run build)
test -s apps/admin/dist/admin.js
cargo test --locked -p skillto-n-vibe-control
cargo build --locked --release -p skillto-n-vibe-control
mkdir -p release/linux
cp deploy/Caddyfile.example deploy/install.sh deploy/skillto-n-vibe.service "${CARGO_TARGET_DIR:-target}/release/skillto-n-vibe-control" release/linux/
mkdir -p release/linux/admin
(cd apps/admin && npm run build -- --base=/admin/ --outDir=dist/web)
cp deploy/admin* deploy/test_admin_gateway.py deploy/nvibe-admin.service apps/admin/dist/web/admin.js apps/admin/dist/web/index.html release/linux/admin/
cp migrations/*.sql LICENSE release/linux/
cp third_party/airhand/LICENSE release/linux/Airhand-LICENSE
chmod 755 release/linux/install.sh release/linux/skillto-n-vibe-control
tar czf release/skillto-n-vibe-linux-x64.tar.gz -C release/linux .
