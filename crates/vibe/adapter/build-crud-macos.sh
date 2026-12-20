#!/bin/sh
# Build in the extracted test source tree, without installing or opening any service.
set -eu
umask 077
cd "$(dirname "$0")/../../.."
test "$(uname -s)" = Darwin
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
export CARGO_TARGET_DIR="$PWD/target/crud-lab"
export CARGO_PROFILE_DEV_DEBUG=0
out="$PWD/target/crud-kit"
mkdir -p "$out"
cargo build --locked --manifest-path apps/snv-mcp/Cargo.toml
cargo test --locked -p skillto-n-vibe-control --no-run --message-format=json > "$CARGO_TARGET_DIR/compiled.jsonl"
python3 -I - "$CARGO_TARGET_DIR/compiled.jsonl" "$out" <<'PY'
from pathlib import Path
import json,sys,shutil
listing, out = map(Path,sys.argv[1:])
artifacts = (json.loads(line) for line in listing.read_text().splitlines())
lab, = [row["executable"] for row in artifacts if row.get("executable")
        and row["target"]["name"] == "skillto-n-vibe-control" and row["profile"]["test"]]
shutil.copy2(lab, out/"snv-crud-lab")
shutil.copy2(listing.parent/"debug/snv-mcp", out/"snv-mcp")
shutil.copy2("crates/vibe/adapter/crud-smoke.py",out/"crud-smoke.py")
PY
for bin in "$out/snv-mcp" "$out/snv-crud-lab"; do
 codesign --force --sign - "$bin"
 codesign --verify --strict "$bin"
done
(cd "$out" && shasum -a 256 snv-mcp snv-crud-lab crud-smoke.py >SHA256SUMS.txt)
printf '%s\n' "$out"
