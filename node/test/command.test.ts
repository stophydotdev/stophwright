import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import process from "node:process";
import { test as it } from "node:test";
import { fileURLToPath } from "node:url";

it("the command alone shows how to use it, and the rest goes to Playwright", () => {
  const command = fileURLToPath(new URL("../dist/command.js", import.meta.url));
  const run = (...args: string[]) =>
    spawnSync(process.execPath, [command, ...args], { encoding: "utf8" });
  const alone = run();
  assert.equal(alone.status, 2);
  assert.match(alone.stderr, /stophwright install/u);
  assert.match(run("--version").stdout, /1\.65/u);
  assert.match(run("install", "--dry-run").stdout, /Chrome for Testing/u);
});
