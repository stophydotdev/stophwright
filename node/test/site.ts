import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import process from "node:process";
import { after } from "node:test";

import { chromium } from "stophwright";

const PAGES: Record<string, string> = {
  "/favicon.ico": "",
  "/": `<!doctype html><title>Shop</title><body style="height:3000px"><h1>Welcome</h1>
    <button onclick="document.title='Clicked'">Buy</button><a href="/report.txt" download>Report</a>
    <script>console.log("ready"); window.stock = 3</script>`,
  "/next": "<!doctype html><title>Next</title>",
  "/report.txt": "total 12",
  "/shared.js": `onconnect = async ({ ports: [port] }) => port.postMessage([
    (await navigator.userAgentData.getHighEntropyValues(["architecture"])).architecture,
    navigator.languages.join(), Intl.DateTimeFormat().resolvedOptions().timeZone])`,
  "/noisy": `<!doctype html><title>Noisy</title><script>console.log("early");
    setTimeout(() => { console.log("late"); throw new Error("broken") }, 100)</script>`,
  "/unasked": `<script>const popup = open("about:blank");
    for (let n = 0; n < 1000; n++) history.replaceState(n, "");
    window.seen = [popup === null, history.state < 999]</script>`,
};

const TYPES: Record<string, string> = { ".js": "text/javascript", ".txt": "text/plain" };

/** The page of a window that fills the headless screen. Windows counts an unseen border. */
export const PAGE_SIZE: readonly number[] =
  process.platform === "win32" ? [1904, 937] : [1920, 945];

/** Serves the test pages on this machine until the tests end, as a proxy too. */
export async function site(): Promise<string> {
  const server = createServer((request, response) => {
    const { pathname } = new URL(request.url ?? "", "http://127.0.0.1");
    const body = PAGES[pathname];
    const type = TYPES[extname(pathname)] ?? "text/html";
    response.writeHead(body === undefined ? 404 : 200, { "content-type": type }).end(body);
  });
  await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready));
  after(() => server.close());
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}

/** A folder that is removed when the tests end. */
export function folder(): string {
  const path = mkdtempSync(join(tmpdir(), "stophwright-"));
  after(() => rmSync(path, { recursive: true, force: true }));
  return path;
}

/** Skips a test on a machine with no browser. */
export const needsBrowser: { skip: string | false } = {
  skip: !existsSync(chromium.executablePath()) && "needs `stophwright install`",
};
