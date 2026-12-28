import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, truncateSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import process from "node:process";
import { test as it, mock } from "node:test";

import { chromium, type Page } from "stophwright";

import { folder, needsBrowser, site } from "./site.ts";

const url = await site();

async function inPage(run: (page: Page) => Promise<void>): Promise<void> {
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage();
    await page.goto(`${url}/noisy`);
    await run(page);
  } finally {
    await browser.close();
  }
}

/** Resolves after the timer of `/noisy` ran, however slow the machine: it was set first, for as long. */
const quiet = (page: Page) => page.evaluate(() => new Promise((done) => setTimeout(done, 100)));

it("an exposed function is all that a page gets", needsBrowser, () =>
  inPage(async (page) => {
    const names = () => page.evaluate(() => Object.getOwnPropertyNames(window));
    const before = new Set(await names());
    await page.exposeFunction("double", (number: number) => number * 2);
    assert.deepEqual(
      (await names()).filter((name) => !before.has(name)),
      ["double"],
    );
    assert.equal(await page.evaluate("double(21)"), 42);
    await page.setContent("<p>new</p>");
    assert.equal(await page.evaluate("double(4)"), 8);
  }),
);

it("going back shows the page as it was left", needsBrowser, () =>
  inPage(async (page) => {
    await page.exposeFunction("double", (number: number) => number * 2);
    await page.evaluate(() => {
      addEventListener("pageshow", (event) => {
        document.title = `restored: ${String(event.persisted)}`;
      });
    });
    await page.goto(url);
    await page.exposeFunction("triple", (number: number) => number * 3);
    assert.equal(await page.goBack(), null);
    assert.equal(await page.title(), "restored: true");
    assert.deepEqual(await page.evaluate("Promise.all([double(5), triple(5)])"), [10, 15]);
  }),
);

it("a listener does not keep a script from reading past messages", needsBrowser, () =>
  inPage(async (page) => {
    await quiet(page);
    page.on("console", String);
    const messages = await page.consoleMessages();
    assert.deepEqual(
      messages.map((message) => message.text()),
      ["early", "late"],
    );
  }),
);

it(
  "messages and errors reach a script that asks late and one that listens",
  needsBrowser,
  async () => {
    await inPage(async (page) => {
      await quiet(page);
      assert.deepEqual(
        (await page.consoleMessages()).map((message) => message.text()),
        ["early", "late"],
      );
      assert.deepEqual(
        (await page.pageErrors()).map((error) => error.message),
        ["broken"],
      );
    });
    await inPage(async (page) => {
      await quiet(page);
      const heard: string[] = [];
      page.on("pageerror", (error) => heard.push(error.message));
      page.on("console", (message) => heard.push(message.text()));
      await page.reload();
      for (let tries = 0; heard.length < 3 && tries < 50; tries += 1)
        await page.waitForTimeout(100);
      assert.deepEqual(heard, ["early", "late", "broken"]);
    });
  },
);

it("every rewrite still fits a script of the installed Playwright", () => {
  const require = createRequire(import.meta.url);
  const bundle = readFileSync(
    join(dirname(require.resolve("playwright-core/package.json")), "lib/coreBundle.js"),
    "utf8",
  );
  const { REWRITTEN } = require("../driver/scripts.cjs") as { REWRITTEN: string[] };
  assert.deepEqual(
    REWRITTEN.filter((text) => !bundle.includes(text)),
    [],
  );
});

it("a browser that dies during a long answer takes nothing with it", needsBrowser, async () => {
  const [dying, healthy] = await Promise.all([chromium.launchServer(), chromium.launch()]);
  const page = await (await chromium.connect(dying.wsEndpoint())).newPage();
  const answer = page.evaluate("'x'.repeat(2e8)").then(
    () => "answered",
    () => "failed",
  );
  await page.waitForTimeout(500).catch(() => undefined);
  await dying.kill();
  assert.equal(await answer, "failed");
  assert.equal(await (await healthy.newPage()).evaluate("1 + 1"), 2);
  await healthy.close();
});

it("a worker that fails to answer is let go of", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const { IdleWorker } = createRequire(import.meta.url)("../driver/worker.cjs");
  const sentAfter = async (settle: (reply?: (message: object) => void) => void) => {
    const sent: string[] = [];
    let answer: ((message: object) => void) | undefined;
    const pipe = {
      forgetReplies: (sessionId: string) => sent.push(`forget ${sessionId}`),
      send: (_: unknown, method: string, __: object, onReply?: typeof answer) => {
        sent.push(method);
        answer ??= onReply;
      },
    };
    const worker = "chrome-extension://admccjkmockfdflocgggjfgdacdodkdf/background.js";
    const params = { sessionId: "S", targetInfo: { targetId: "T", url: worker } };
    new IdleWorker(pipe).handlesEvent("Target.attachedToTarget", () => ({ params }));
    settle(answer);
    await new Promise(setImmediate);
    return sent.slice(2);
  };
  const letGo = ["forget S", "Target.detachFromTarget"];
  const thrown = { result: { result: { type: "object" }, exceptionDetails: {} } };
  assert.deepEqual(await sentAfter((reply) => reply?.(thrown)), letGo);
  assert.deepEqual(await sentAfter(() => mock.timers.tick(10_000)), letGo);
  mock.timers.reset();
});

it("a macOS version has three numbers, as in Chromium", () => {
  const { threeNumbers } = createRequire(import.meta.url)("../driver/disguise.cjs") as {
    threeNumbers: (version: string) => string;
  };
  assert.deepEqual(["26", "15.5", "15.5.1"].map(threeNumbers), ["26.0.0", "15.5.0", "15.5.1"]);
});

it("a browser is asked for its version once, and a script that hides which every time", {
  skip: process.platform === "win32" && "Windows reads the version from a folder",
}, () => {
  const home = folder();
  const file = join(home, "chrome");
  const asked = join(home, "asked");
  const script = `#!/bin/sh\necho >> "${asked}"\necho "Google Chrome 159.0.8154.112"\nexit\n`;
  const filter = createRequire(import.meta.url).resolve("../driver/disguise.cjs");
  const name = `const args = ["--headless", "end"];
      require(${JSON.stringify(filter)}).hideHeadless(${JSON.stringify(file)}, args, [{ name: "chromium", revision: "1" }]);
      console.log(args[1])`;
  const start = () =>
    execFileSync(process.execPath, ["-e", name], {
      encoding: "utf8",
      env: { ...process.env, STOPHWRIGHT_HOME: home },
    });
  const write = (path: string, text: string, size = text.length) => {
    writeFileSync(path, text, { mode: 0o755 });
    truncateSync(path, size);
  };
  const askedBy = () => {
    writeFileSync(asked, "");
    for (const agent of [start(), start()]) assert.match(agent, /Chrome\/159\.0\.0\.0/u);
    return readFileSync(asked, "utf8").length;
  };
  write(file, script, 60_000_000);
  assert.equal(askedBy(), 1);
  write(file, script);
  assert.equal(askedBy(), 2);
  const browser = join(home, "browser");
  write(browser, script, 60_000_000);
  write(file, `#!/bin/sh\n# starts the browser\nexec ${browser} "$@"\n`);
  assert.equal(askedBy(), 1);
  write(browser, script, 60_000_001);
  assert.equal(askedBy(), 1, "an update of the browser went unnoticed");
});
