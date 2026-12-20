import test from "node:test";
import assert from "node:assert/strict";
import { readScan } from "../src/lib/localVibe.ts";

test("desktop-only Antigravity does not imply an ACP command", () => {
  const [tool] = readScan({
    providerClis: [
      {
        id: "antigravity",
        name: "Antigravity",
        desktopInstalled: true,
        installation: {
          status: "missing",
          desktopApp: "Antigravity",
          source: null,
          version: null,
        },
        interface: "missing",
        signIn: { status: "unknown", account: null },
      },
    ],
  });
  assert.equal(tool.desktop, true);
  assert.equal(tool.cli, false);
  assert.equal(tool.capability, "missing");
});

const codex = {
  id: "codex",
  name: "Codex",
  installation: {
    status: "installed",
    version: "1.2.3",
    source: "standalone",
    desktopApp: null,
  },
  signIn: { status: "signed_in", account: { email: "hidden", plan: "Plus" } },
};

test("reads Happy providerClis and skips unknown ids and private account fields", () => {
  const rows = readScan({ providerClis: [{ id: "future" }, codex] });
  assert.equal(rows.length, 1);
  assert.equal(rows[0].version, "1.2.3");
  assert.equal(rows[0].plan, "Plus");
  assert.equal(JSON.stringify(rows).includes("hidden"), false);
});

test("desktop, CLI, sign-in and model files are independent", () => {
  const rows = readScan({
    providerClis: [
      {
        ...codex,
        desktopInstalled: true,
        installation: {
          status: "missing",
          source: null,
          version: null,
          desktopApp: null,
        },
        signIn: { ...codex.signIn, status: "signed_out" },
      },
    ],
    localModels: [
      {
        name: "Ollama",
        cli: false,
        desktop: false,
        models: ["test:latest"],
        limited: false,
      },
    ],
  });
  assert.equal(rows[0].desktop, true);
  assert.equal(rows[0].cli, false);
  assert.equal(rows[0].plan, null);
  assert.deepEqual(rows[1].models, ["test:latest"]);
});
