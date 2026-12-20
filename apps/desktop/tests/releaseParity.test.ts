import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (file: string) => readFileSync(new URL(file, import.meta.url), "utf8");
const json = (file: string) => JSON.parse(read(file));

test("desktop, platform bundles and bundled MCP share the same version", () => {
  const version = json("../package.json").version;
  assert.equal(json("../package-lock.json").packages[""].version, version);
  const base = json("../src-tauri/tauri.conf.json");
  assert.equal(base.version, version);
  for (const os of ["windows", "macos"]) {
    const override = json(`../src-tauri/tauri.${os}.conf.json`);
    assert.equal(override.version ?? base.version, version);
    assert.equal(override.build?.frontendDist ?? base.build.frontendDist, "../dist");
    assert.deepEqual(override.bundle?.externalBin ?? base.bundle.externalBin, ["binaries/snv-mcp"]);
  }
  for (const dir of ["../src-tauri", "../../snv-mcp"]) {
    const manifest = read(`${dir}/Cargo.toml`).split("[package]")[1].split("[")[0];
    const name = manifest.match(/^name\s*=\s*"([^"]+)"/m)?.[1];
    assert.ok(name);
    assert.equal(manifest.match(/^version\s*=\s*"([^"]+)"/m)?.[1], version);
    const locked = read(`${dir}/Cargo.lock`).split("[[package]]")
      .find((entry) => entry.includes(`name = "${name}"`));
    assert.equal(locked?.match(/^version = "([^"]+)"/m)?.[1], version);
  }
});
