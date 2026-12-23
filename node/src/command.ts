#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import process from "node:process";

const USAGE = `usage: stophwright install             download Chromium, once
       stophwright install chrome      install Google Chrome
       stophwright install-deps        install the system libraries a Linux server lacks`;
const USAGE_ERROR = 2;
const INSTALLS = ["install", "install-deps"];

process.exitCode = main(process.argv.slice(2));

/** Playwright runs every command that is not ours. */
function main(args: string[]): number {
  const [command, ...rest] = args;
  if (command === undefined) {
    process.stderr.write(`${USAGE}\n`);
    return USAGE_ERROR;
  }
  const named = rest.some((arg) => !arg.startsWith("-"));
  if (named || !INSTALLS.includes(command)) return playwright(...args);
  return playwright(...args, "chromium", ...(command === "install" ? ["--no-shell"] : []));
}

function playwright(...args: string[]): number {
  const manifest = createRequire(import.meta.url).resolve("playwright-core/package.json");
  const command = [join(dirname(manifest), "cli.js"), ...args];
  return spawnSync(process.execPath, command, { stdio: "inherit" }).status ?? 1;
}
