// Test double only. No vendor packages, subprocess, HTTP or model discovery.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";

export function query({ prompt, options }) {
  assert.deepEqual(options.tools, []);
  assert.deepEqual(options.plugins, []);
  assert.deepEqual(options.settingSources, []);
  assert.deepEqual(options.mcpServers, {});
  assert.equal(options.strictMcpConfig, true);
  assert.equal(options.env.CLAUDE_CODE_MAX_RETRIES, "0");
  assert.equal(options.maxTurns, 1);
  assert.equal(options.persistSession, true);
  assert.equal(options.model, "fixture");
  return {
    close() {},
    supportedModels() { throw Error("no automatic enumeration"); },
    async *[Symbol.asyncIterator]() {
      const {value} = await prompt.next();
      const variant = value.message.content;
      const session_id = options.resume || randomUUID();
      const init = { type:"system", subtype:"init", session_id, tools:[], plugins:[], mcp_servers:[] };
      if (variant === "plugins") init.plugins = Array(5).fill({ name:"private-plugin" });
      if (variant === "missing") delete init.plugins;
      if (variant === "mcp") init.mcp_servers.push({name:"private-mcp"});
      if (variant === "tools") init.tools.push("private-tool");
      if (variant !== "early") yield init;
      yield {
        type:"result", subtype:"success", session_id,
        result: variant==="clean" ? (options.resume?"continued":"created") : "NEVER_FORWARD"
      };
    }
  };
}
