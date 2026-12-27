import assert from "node:assert/strict";
import { test as it } from "node:test";

import { chromium, type Page } from "stophwright";

import { folder, needsBrowser, PAGE_SIZE, site } from "./site.ts";

const url = await site();

const WINDOW = `({
  inner: [innerWidth, innerHeight],
  windowFitsScreen: screenX >= 0 && screenX + outerWidth <= screen.availWidth
    && screenY >= 0 && screenY + outerHeight <= screen.availHeight,
  frame: outerHeight > innerHeight && [0, 16].includes(outerWidth - innerWidth),
  screen: [screen.width, screen.height, screen.availHeight],
  scrollbar: innerWidth - document.documentElement.clientWidth,
  webdriver: navigator.webdriver,
  headless: /Headless/.test(navigator.userAgent),
})`;

const DESKTOP = {
  inner: PAGE_SIZE,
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

const COLOURS = Array.from(
  { length: 40 },
  (_, row) =>
    `<p style="background:linear-gradient(90deg,hsl(${row * 9} 70% 60%),white)">${row}</p>`,
).join("");
/** On macOS a page can hear one `resize` up to 0.2 seconds after its window opened. */
const SETTLES_MS = 1000;
const WATCH = `window.seen = [];
  for (const type of ["resize", "blur", "focus"]) addEventListener(type, () => seen.push(type));
  document.addEventListener("visibilitychange", () => seen.push("visibility"));`;
const SAME_PIXELS = `async (pictures) => {
  const [one, other] = await Promise.all(pictures.map(async (data) => {
    const image = new Image();
    image.src = "data:image/png;base64," + data;
    await image.decode();
    const canvas = new OffscreenCanvas(image.width, image.height).getContext("2d");
    canvas.drawImage(image, 0, 0);
    return canvas.getImageData(0, 0, image.width, image.height).data;
  }));
  return one.length === other.length && one.every((value, at) => value === other[at]);
}`;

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

it("a new browser soon ends the worker that no page asked for", needsBrowser, async () => {
  const browser = await chromium.launch();
  const session = await browser.newBrowserCDPSession();
  const workers = async () => {
    const { targetInfos } = await session.send("Target.getTargets", { filter: [{}] });
    return targetInfos.filter(({ type }) => type === "service_worker").length;
  };
  const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
  await wait(1500);
  for (let tries = 0; (await workers()) > 0 && tries < 50; tries += 1) await wait(100);
  assert.equal(await workers(), 0);
  const page = await browser.newPage();
  await page.route("**/*", (route) =>
    route.fulfill({ body: "<p>x</p>", contentType: "text/html" }),
  );
  await page.goto("https://www.google.com/");
  assert.equal(await page.evaluate("typeof chrome.runtime?.sendMessage"), "function");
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
  const usual = await browser.newPage({ viewport: { width: 1280, height: 720 } });
  const seen = await usual.evaluate("[innerWidth, innerHeight, screen.width]");
  assert.deepEqual(seen, [1280, 720, 1280]);
  assert(await usual.evaluate("outerWidth >= innerWidth && outerHeight > innerHeight"));
  const sized = await browser.newPage({ viewport: { width: 800, height: 600 } });
  assert.equal(await sized.evaluate("innerWidth"), 800);
  const page = await browser.newPage();
  assert.equal(await page.evaluate("outerWidth"), 900);
  await page.setViewportSize({ width: 700, height: 500 });
  assert.equal(await page.evaluate("innerWidth"), 700);
  await browser.close();
});

it("the caller's place for a window wins", needsBrowser, async () => {
  const place = async (args: string[], asked: object) => {
    const browser = await chromium.launch({ args });
    const session = await browser.newBrowserCDPSession();
    const target = { url: "about:blank", newWindow: true, ...asked };
    const { targetId } = await session.send("Target.createTarget", target);
    const { bounds } = await session.send("Browser.getWindowForTarget", { targetId });
    await browser.close();
    return [bounds.left, bounds.top, bounds.width, bounds.height];
  };
  const corner = "--window-position=0,0";
  assert.deepEqual(await place([], { left: 40, top: 50 }), [40, 50, 1920, 1032]);
  assert.deepEqual(await place(["--window-position=30,20"], {}), [30, 20, 1920, 1032]);
  assert.deepEqual(await place(["--window-size=900,700", corner], {}), [0, 0, 900, 700]);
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

it("a fast picture has the same pixels, and its page hears nothing", needsBrowser, async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.setContent(COLOURS);
  await page.waitForTimeout(SETTLES_MS);
  await page.evaluate(WATCH);
  const session = await page.context().newCDPSession(page);
  const take = async (choice: object) =>
    (await session.send("Page.captureScreenshot", { format: "png", ...choice })).data;
  const small = await take({ optimizeForSpeed: false });
  const fast = await take({});
  assert.equal(fast.length, (await take({ optimizeForSpeed: true })).length);
  assert(fast.length > small.length);
  const picture = (await page.screenshot()).toString("base64");
  assert(picture.length > small.length);
  assert.deepEqual(await page.evaluate("window.seen"), []);
  for (const other of [fast, picture]) {
    assert.equal(await page.evaluate(`(${SAME_PIXELS})(${JSON.stringify([small, other])})`), true);
  }
  await browser.close();
});
