import process from "node:process";

import type { BrowserContextOptions, LaunchOptions } from "playwright-core";

import { BRAND_KEYS, OBSERVABLE, switches, WEBRTC_POLICY, WEBRTC_PROXY_ONLY } from "./switches.ts";

export type Ready = Pick<LaunchOptions, "channel"> &
  Required<Pick<LaunchOptions, "args" | "ignoreDefaultArgs" | "chromiumSandbox">>;

/** The size of Playwright's videos for its default viewport. It scales a viewport of the caller's to fit into 800 by 800. */
const VIDEO_SIZE = { width: 800, height: 450 };

/** As many pictures a second as a page draws. Playwright records 25. */
const VIDEO_FPS = 60;

/** How the names of the channels start that are a Chromium. */
const CHANNELS = ["chrome", "chromium"];

/**
 * The caller's `args` come last, as Chromium lets the last of two switches win. Playwright leaves
 * out an ignored switch even where the caller gives it, so those are not ignored.
 */
export function launchOptions<Given extends LaunchOptions>(given: Given): Given & Ready {
  const { channel, ...rest } = given;
  if (channel && !CHANNELS.some((name) => channel.startsWith(name))) {
    throw refusal(`channel "${channel}"`);
  }
  const headless = given.headless !== false;
  const ignored: LaunchOptions["ignoreDefaultArgs"] = given.ignoreDefaultArgs;
  const own = given.args ?? [];
  const chosen = ignored === true || own.some((arg) => WEBRTC_POLICY.test(arg));
  return {
    ...(rest as Given),
    ...browser(given),
    args: [...switches({ headless }), ...(chosen ? [] : WEBRTC_PROXY_ONLY), ...own],
    ignoreDefaultArgs: ignored === true || [
      ...OBSERVABLE.filter((name) => !own.includes(name)),
      ...(ignored || []),
    ],
    chromiumSandbox: given.chromiumSandbox ?? true,
  };
}

/**
 * Drops Playwright's default viewport, which emulates a screen smaller than the window on it. The
 * window that `launchOptions` opens has the same page area for real. Videos get `VIDEO_FPS`.
 */
export function contextOptions<Given extends BrowserContextOptions>(given: Given): Given {
  const { viewport, screen, deviceScaleFactor, isMobile } = given;
  const sized = [viewport, screen, deviceScaleFactor, isMobile].some((size) => size !== undefined);
  const { recordVideo } = given;
  const film = recordVideo && { ...recordVideo, fps: recordVideo.fps ?? VIDEO_FPS };
  if (sized) return { ...given, ...(film && { recordVideo: film }) };
  return {
    ...given,
    viewport: null,
    ...(film && { recordVideo: { size: VIDEO_SIZE, ...film } }),
  };
}

export const refusal = (name: string): Error =>
  new Error(
    `stophwright starts Chromium and Google Chrome. For ${name}, import from playwright instead.`,
  );

/** Starts all of Chromium: Playwright's default without a window is a smaller browser. */
function browser({ channel, env, executablePath }: LaunchOptions): LaunchOptions {
  if (channel) return { channel };
  if (executablePath) return {};
  return { channel: "chromium", env: { ...(env ?? process.env), ...BRAND_KEYS } };
}

/** Turns a launch that found no Chromium into an error that names the command. */
export function explainMissingBrowser(
  error: unknown,
  { channel }: Pick<Ready, "channel">,
): Error | undefined {
  const text = error instanceof Error ? error.message : String(error);
  if (channel !== "chromium" || !text.includes("Executable doesn't exist")) return undefined;
  return new Error("Chromium is not installed. Run this once: npx stophwright install", {
    cause: error,
  });
}
