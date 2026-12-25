import assert from "node:assert/strict";
import { test as it } from "node:test";

import { chromium, type Page } from "stophwright";

import { folder, needsBrowser, site } from "./site.ts";

const url = await site();

const WINDOW = `({
  inner: [innerWidth, innerHeight],
  windowFitsScreen: outerWidth <= screen.width && outerHeight <= screen.height,
  frame: outerHeight > innerHeight && [0, 16].includes(outerWidth - innerWidth),
  screen: [screen.width, screen.height, screen.availHeight],
  scrollbar: innerWidth - document.documentElement.clientWidth,
  webdriver: navigator.webdriver,
  headless: /Headless/.test(navigator.userAgent),
})`;

const DESKTOP = {
  inner: [1280, 720],
  windowFitsScreen: true,
  frame: true,
  screen: [1920, 1080, 1032],
  scrollbar: 15,
  webdriver: false,
  headless: false,
};

const CHROME_159 = `[
  'hrefTranslate' in HTMLAnchorElement.prototype,
  'globalPrivacyControl' in Navigator.prototype,
  ['fence', 'Fence', 'FencedFrameConfig', 'HTMLFencedFrameElement'].some((name) => name in window),
]`;

const SHARED = `new Promise((done) => {
  new SharedWorker("/shared.js").port.onmessage = ({ data }) => done(data);
})`;
const ARCHITECTURE = `navigator.userAgentData.getHighEntropyValues(["architecture"])
  .then(({ architecture }) => architecture)`;

const FRAME_MS = `new Promise((done) => {
  const start = performance.now();
  let frames = 0;
  const next = () => ++frames < 10
    ? requestAnimationFrame(next) : done((performance.now() - start) / 10);
  next();
})`;

async function check(page: Page): Promise<void> {
  await page.goto(url);
  assert.deepEqual(await page.evaluate(WINDOW), DESKTOP);
}

it("every kind of page has a window that fits its screen", needsBrowser, async () => {
  const browser = await chromium.launch();
  await check(await browser.newPage());
  const context = await browser.newContext({ locale: "de-DE" });
  await check(await context.newPage());
  await check(await context.newPage());
  await browser.close();
  const persistent = await chromium.launchPersistentContext(folder());
  const [page] = persistent.pages();
  assert(page);
  await check(page);
  await persistent.close();
});

it("a page finds the names that Chrome has and none that it dropped", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.goto(url);
  assert.deepEqual(await page.evaluate(CHROME_159), [true, true, false]);
  await browser.close();
});

it("a closed page leaves no renderer behind", needsBrowser, async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext();
  for (let opened = 0; opened < 5; opened += 1) {
    const page = await context.newPage();
    await page.goto(url);
    await page.close();
  }
  const session = await browser.newBrowserCDPSession();
  const { processInfo } = await session.send("SystemInfo.getProcessInfo");
  assert(processInfo.filter(({ type }) => type === "renderer").length < 4);
  await browser.close();
});

it("a popup has the size and place its page asked for", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.goto(url);
  const opened = page.waitForEvent("popup");
  await page.evaluate("void open('/next', '', 'width=400,height=300,left=100,top=120')");
  const popup = await opened;
  assert.deepEqual(await popup.evaluate("[innerWidth, screenX, screenY]"), [400, 100, 120]);
  await browser.close();
});

it("a shared worker sees what its page sees", needsBrowser, async () => {
  const browser = await chromium.launch();
  for (const country of [
    { locale: "de-DE", timezoneId: "Europe/Berlin" },
    { locale: "ja-JP", timezoneId: "Asia/Tokyo" },
  ]) {
    const context = await browser.newContext(country);
    const page = await context.newPage();
    await page.goto(url);
    const seen = await page.evaluate(SHARED);
    assert.deepEqual(seen, [await page.evaluate(ARCHITECTURE), ...Object.values(country)]);
  }
  await browser.close();
});

it("every page of a context draws at full speed after clicks", needsBrowser, async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext();
  const pages = [await context.newPage(), await context.newPage(), await context.newPage()];
  for (const page of pages) await page.goto(url);
  for (const page of pages) {
    await page.click("button");
    await page.click("h1");
  }
  for (const page of pages) {
    const frame = await page.evaluate<number>(FRAME_MS);
    assert.ok(frame < 200, `a frame took ${frame} ms`);
  }
  await browser.close();
});

const HAND = `<button style="position:absolute;left:900px;top:600px">x</button><input><script>
  let moves = 0, down, held = Infinity;
  onpointermove = () => { moves++; };
  onpointerdown = ({ timeStamp }) => { down = timeStamp; };
  onpointerup = ({ timeStamp }) => { held = Math.min(held, timeStamp - down); };
</script>`;

it("the mouse and keys act as a hand does unless asked to be fast", needsBrowser, async () => {
  for (const input of ["human", "fast"] as const) {
    const browser = await chromium.launch({ input });
    const page = await browser.newPage();
    await page.setContent(HAND);
    await page.click("button");
    await page.locator("input").pressSequentially("Hello");
    assert.equal(await page.inputValue("input"), "Hello");
    await page.click("button");
    const seen = await page.evaluate("[held >= 38, moves > 5]");
    assert.deepEqual(seen, input === "human" ? [true, true] : [false, false]);
    await browser.close();
  }
});

it("popups and floods are stopped", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.goto(`${url}/unasked`);
  assert.deepEqual(await page.evaluate("window.seen"), [true, true]);
  await browser.close();
});

it("a site embedded in another gets its own storage", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.goto(url);
  await page.evaluate("localStorage.setItem('id', '1')");
  await page.goto(url.replace("127.0.0.1", "localhost"));
  await page.setContent(`<iframe src="${url}/next"></iframe>`);
  const frame = page.frameLocator("iframe").locator("html");
  assert.equal(await frame.evaluate(() => localStorage.getItem("id")), null);
  await browser.close();
});

it("the caller's viewport and switches win", needsBrowser, async () => {
  const browser = await chromium.launch({ args: ["--window-size=900,700"] });
  const sized = await browser.newPage({ viewport: { width: 800, height: 600 } });
  assert.equal(await sized.evaluate("innerWidth"), 800);
  const page = await browser.newPage();
  assert.equal(await page.evaluate("outerWidth"), 900);
  await page.setViewportSize({ width: 700, height: 500 });
  assert.equal(await page.evaluate("innerWidth"), 700);
  await browser.close();
});

it("evaluate looks like the page's own script", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  const body = `<h1>x</h1><script>
    const find = document.querySelector.bind(document);
    document.querySelector = (tag) => { window.stack = new Error().stack; return find(tag); };
  </script>`;
  await page.route("**/stack", (route) => route.fulfill({ body, contentType: "text/html" }));
  await page.goto(`${url}/stack`);
  await page.evaluate("document.querySelector('h1').textContent");
  const stack = await page.evaluate<string>("window.stack");
  const sources = [...stack.matchAll(/\((?<source>.+?):\d+:\d+\)/gu)].map(
    ({ groups }) => groups?.["source"],
  );
  assert.deepEqual([...new Set(sources)], [`${url}/stack`]);
  await browser.close();
});

const LOGS = `<script>
  window.reads = 0;
  const watched = new Error();
  Object.defineProperty(watched, "name", { get() { window.reads += 1; return "Error"; } });
  console.debug(watched);
  window.leaks = Object.keys(window).filter((name) => /playwright|binding/i.test(name));
</script>`;

it("a script leaves nothing a page can find", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.exposeFunction("double", (number: number) => number * 2);
  await page.route("**/logs", (route) => route.fulfill({ body: LOGS, contentType: "text/html" }));
  await page.goto(`${url}/logs`);
  assert.deepEqual(await page.evaluate("[window.reads, window.leaks]"), [1, []]);
  assert.equal(await page.evaluate("double(21)"), 42);
  await page.setContent("<h1>Set</h1>");
  assert.equal(await page.innerText("h1"), "Set");
  await browser.close();
});
