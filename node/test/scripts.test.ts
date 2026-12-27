import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test as it } from "node:test";

import { type Browser, chromium, devices, errors } from "stophwright";

import { folder, needsBrowser, PAGE_SIZE, site } from "./site.ts";

const url = await site();

it("a page is read, clicked and captured", needsBrowser, async () => {
  const browser: Browser = await chromium.launch();
  const page = await browser.newPage();
  const messages: string[] = [];
  page.on("console", (message) => messages.push(message.text()));
  await page.goto(url);
  assert.equal(await page.evaluate("window.stock"), 3);
  await page.getByRole("button", { name: "Buy" }).click();
  assert.equal(await page.title(), "Clicked");
  const picture = await page.screenshot();
  assert.deepEqual([picture.readUInt32BE(16), picture.readUInt32BE(20)], PAGE_SIZE);
  await page.goto(`${url}/next`);
  await page.goBack();
  assert.equal(await page.locator("h1").innerText(), "Welcome");
  await assert.rejects(page.click("#missing", { timeout: 100 }), errors.TimeoutError);
  assert.equal(messages[0], "ready");
  await browser.close();
});

it("two contexts keep their cookies apart", needsBrowser, async () => {
  const browser = await chromium.launch({ headless: true });
  const contexts = [
    await browser.newContext(),
    await browser.newContext({ userAgent: "Mine/1.0" }),
  ] as const;
  await contexts[0].addCookies([{ name: "who", value: "first", url }]);
  const pages = await Promise.all(contexts.map((context) => context.newPage()));
  await Promise.all(pages.map((page) => page.goto(url)));
  assert.deepEqual(await Promise.all(pages.map((page) => page.evaluate("document.cookie"))), [
    "who=first",
    "",
  ]);
  assert.equal(await pages[1]?.evaluate("navigator.userAgent"), "Mine/1.0");
  await browser.close();
});

it("a persistent context keeps its storage", needsBrowser, async () => {
  const profile = folder();
  for (const expected of [null, "kept"]) {
    const context = await chromium.launchPersistentContext(profile);
    const [page] = context.pages();
    assert(page);
    await page.goto(url);
    assert.equal(await page.evaluate("localStorage.getItem('note')"), expected);
    await page.evaluate("localStorage.setItem('note', 'kept')");
    await context.close();
  }
});

it("downloads, routes, init scripts and exposed functions work", needsBrowser, async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext({ acceptDownloads: true });
  await context.addInitScript("window.early = 1");
  const page = await context.newPage();
  await page.route("**/api", (route) => route.fulfill({ body: "routed" }));
  await page.exposeFunction("double", (number: number) => number * 2);
  await page.goto(url);
  assert.equal(await page.evaluate("fetch('/api').then(answer => answer.text())"), "routed");
  assert.equal(await page.evaluate("double(21)"), 42);
  assert.equal(await page.evaluate("window.early"), 1);
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByText("Report").click(),
  ]);
  const saved = join(folder(), "report.txt");
  await download.saveAs(saved);
  assert.equal(readFileSync(saved, "utf8"), "total 12");
  await browser.close();
});

it("a device keeps its own viewport and a server can be connected to", needsBrowser, async () => {
  const server = await chromium.launchServer();
  const browser = await chromium.connect(server.wsEndpoint());
  const phone = await browser.newPage({ ...devices["Pixel 7"] });
  assert.deepEqual(phone.viewportSize(), devices["Pixel 7"]?.viewport);
  await browser.close();
  await server.close();
});
