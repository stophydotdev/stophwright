import process from "node:process";

import type { BrowserContextOptions, LaunchOptions } from "playwright-core";

import {
  BRAND_KEYS,
  INPUTS,
  type Input,
  OBSERVABLE,
  switches,
  WEBRTC_POLICY,
  WEBRTC_PROXY_ONLY,
} from "./switches.ts";

/** What stophwright adds to Playwright's launch options. */
export interface InputOptions {
  /** `fast` skips the mouse's path and the time a hand holds a key. `human` by default. */
  input?: Input | undefined;
}

export type Ready = Pick<LaunchOptions, "channel"> &
  Required<Pick<LaunchOptions, "args" | "ignoreDefaultArgs" | "chromiumSandbox">>;

/** The size of Playwright's videos, which a page with no viewport would change. */
const VIDEO_SIZE = { width: 800, height: 450 };

/** How the names of the channels start that are a Chromium. */
const CHANNELS = ["chrome", "chromium"];

/**
 * The caller's `args` come last, as Chromium lets the last of two switches win. Playwright leaves
 * out an ignored switch even where the caller gives it, so those are not ignored.
 */
export function launchOptions<Given extends LaunchOptions>(
  given: Given & InputOptions,
): Omit<Given, "input"> & Ready {
  const { channel, input = "human", ...rest } = given;
  if (channel && !CHANNELS.some((name) => channel.startsWith(name))) {
    throw refusal(`channel "${channel}"`);
  }
  checkInput(input);
  const headless = given.headless !== false;
  const ignored: LaunchOptions["ignoreDefaultArgs"] = given.ignoreDefaultArgs;
  const own = given.args ?? [];
  const chosen = ignored === true || own.some((arg) => WEBRTC_POLICY.test(arg));
  return {
    ...(rest as Given),
    ...browser(given),
    args: [...switches({ headless, input }), ...(chosen ? [] : WEBRTC_PROXY_ONLY), ...own],
    ignoreDefaultArgs: ignored === true || [
      ...OBSERVABLE.filter((name) => !own.includes(name)),
      ...(ignored || []),
    ],
    chromiumSandbox: given.chromiumSandbox ?? true,
  };
}

/**
 * Drops Playwright's default viewport, which emulates a screen smaller than the window on it. The
 * window that `launchOptions` opens has the same page area for real.
 */
export function contextOptions<Given extends BrowserContextOptions>(given: Given): Given {
  const { viewport, screen, deviceScaleFactor, isMobile } = given;
  const sized = [viewport, screen, deviceScaleFactor, isMobile].some((size) => size !== undefined);
  if (sized) return given;
  const { recordVideo } = given;
  return {
    ...given,
    viewport: null,
    ...(recordVideo && { recordVideo: { size: VIDEO_SIZE, ...recordVideo } }),
  };
}

function checkInput(input: Input): void {
  if (INPUTS.includes(input)) return;
  throw new Error(`input is "${input}", but it can only be "human" or "fast".`);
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
