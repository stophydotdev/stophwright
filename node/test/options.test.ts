import assert from "node:assert/strict";
import { test as it } from "node:test";
import playwright, { type LaunchOptions } from "playwright-core";
import stophwright, { chromium, firefox, webkit } from "stophwright";
import { contextOptions, explainMissingBrowser, launchOptions } from "../src/options.ts";
import { BRAND_KEYS, OBSERVABLE, WEBRTC_PROXY_ONLY } from "../src/switches.ts";

it("a missing browser is one line that names the command", () => {
  const missing = { message: "Chromium is not installed. Run this once: npx stophwright install" };
  const none = new Error("Executable doesn't exist at /x\nRun playwright install");
  assert.throws(() => {
    throw explainMissingBrowser(none, launchOptions({}));
  }, missing);
  assert.equal(
    explainMissingBrowser(new Error("No usable sandbox!"), launchOptions({})),
    undefined,
  );
  const smaller = launchOptions({ channel: "chromium-headless-shell" });
  assert.equal(explainMissingBrowser(none, smaller), undefined);
});

it("without a browser of their own the caller gets all of Chromium", () => {
  const plain = launchOptions<LaunchOptions>({});
  assert.equal(plain.channel, "chromium");
  assert.equal(plain.env?.["GOOGLE_API_KEY"], "no");
  assert(plain.args.includes("--disable-blink-features=AutomationControlled"));
  assert.deepEqual(launchOptions<LaunchOptions>({ env: {} }).env, BRAND_KEYS);
  for (const own of [{ channel: "chrome" }, { executablePath: "/chrome" }]) {
    const { args, ignoreDefaultArgs, chromiumSandbox, ...rest } = launchOptions(own);
    assert.deepEqual(rest, own);
    assert(args.length > 0 && ignoreDefaultArgs !== undefined && chromiumSandbox);
  }
});

it("the caller's launch options stay and their switches come last", () => {
  const given = {
    proxy: { server: "http://127.0.0.1:1" },
    env: { TZ: "Asia/Tokyo", TMPDIR: "/mine", GOOGLE_API_KEY: "mine" },
    headless: false,
    args: ["--lang=de"],
    ignoreDefaultArgs: ["--mute-audio"],
  };
  const ready = launchOptions(given);
  assert.deepEqual(ready.args.slice(-3), [...WEBRTC_PROXY_ONLY, "--lang=de"]);
  assert.equal(
    ready.args.some((arg) => arg.startsWith("--screen-info")),
    false,
  );
  assert.deepEqual(ready.ignoreDefaultArgs, [...OBSERVABLE, "--mute-audio"]);
  assert.equal(ready.chromiumSandbox, true);
  assert.deepEqual(ready.env, { ...BRAND_KEYS, TZ: "Asia/Tokyo", TMPDIR: "/mine" });
  assert.deepEqual([ready.proxy, ready.headless], [given.proxy, false]);
  const everything = launchOptions({ executablePath: "/chrome", ignoreDefaultArgs: true });
  assert.equal(everything.ignoreDefaultArgs, true);
  const own = launchOptions({ args: ["--webrtc-ip-handling-policy=default"] });
  const observable = launchOptions({ args: OBSERVABLE.slice(0, 1) });
  assert.deepEqual(observable.ignoreDefaultArgs, OBSERVABLE.slice(1));
  for (const { args } of [everything, own]) {
    assert.equal(
      WEBRTC_PROXY_ONLY.some((arg) => args.includes(arg)),
      false,
    );
  }
});

it("only a context with no size of its own uses the real window", () => {
  assert.deepEqual(contextOptions({ locale: "de-DE" }), { locale: "de-DE", viewport: null });
  assert.deepEqual(contextOptions({ recordVideo: { dir: "/films" } }).recordVideo, {
    dir: "/films",
    size: { width: 800, height: 450 },
    fps: 60,
  });
  for (const sized of [
    { viewport: { width: 1, height: 1 } },
    { deviceScaleFactor: 2 },
    { viewport: null },
  ]) {
    assert.deepEqual(contextOptions(sized), sized);
  }
});

it("a video has 60 pictures a second unless the caller chose", () => {
  const viewport = { width: 1, height: 1 };
  for (const [own, fps] of [
    [{}, 60],
    [{ fps: 25 }, 25],
  ] as const) {
    const recordVideo = { dir: "/films", ...own };
    assert.equal(contextOptions({ recordVideo }).recordVideo.fps, fps);
    assert.deepEqual(contextOptions({ viewport, recordVideo }), {
      viewport,
      recordVideo: { dir: "/films", fps },
    });
  }
});

it("browsers that are not a Chromium refuse to launch, and playwright itself is untouched", async () => {
  for (const other of [firefox, webkit]) {
    const refused = new RegExp(`For ${other.name()}, import from playwright`, "u");
    await assert.rejects(other.launch(), refused);
    await assert.rejects(other.launchPersistentContext(""), refused);
  }
  await assert.rejects(
    chromium.launch({ channel: "moz-firefox" }),
    /For channel "moz-firefox", import from playwright/u,
  );
  assert.equal(stophwright.chromium, chromium);
  assert.notEqual(playwright.chromium, chromium);
  assert.equal(Object.hasOwn(playwright.chromium, "launch"), false);
});
