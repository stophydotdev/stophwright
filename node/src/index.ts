import type {
  Browser,
  BrowserContext,
  BrowserServer,
  BrowserType,
  LaunchOptions,
} from "playwright-core";
import playwright from "playwright-core";

import { captureEveryMessage, filterDriver } from "./driver.ts";
import {
  contextOptions,
  explainMissingBrowser,
  type InputOptions,
  launchOptions,
  type Ready,
  refusal,
} from "./options.ts";
import { explainLaunchFailure } from "./sandbox.ts";

export * from "playwright-core";
export type { InputOptions } from "./options.ts";

filterDriver(playwright);

type PersistentOptions = NonNullable<Parameters<BrowserType["launchPersistentContext"]>[1]>;
type ServerOptions = NonNullable<Parameters<BrowserType["launchServer"]>[0]>;

/** Playwright's own, with `input` among the launch options. */
export interface Chromium extends BrowserType {
  launch: (options?: LaunchOptions & InputOptions) => Promise<Browser>;
  launchPersistentContext: (
    userDataDir: string,
    options?: PersistentOptions & InputOptions,
  ) => Promise<BrowserContext>;
  launchServer: (options?: ServerOptions & InputOptions) => Promise<BrowserServer>;
}

/** Launches a browser that looks like a person's. `playwright-core`'s own `chromium` stays as it is. */
export const chromium: Chromium = Object.assign(Object.create(playwright.chromium) as BrowserType, {
  launch: async (options = {}) => {
    const browser = await start(launchOptions(options), (ready) =>
      playwright.chromium.launch(ready),
    );
    return withRealWindows(browser);
  },
  launchPersistentContext: async (userDataDir, options = {}) =>
    start(contextOptions(launchOptions(options)), (ready) =>
      playwright.chromium.launchPersistentContext(userDataDir, ready),
    ),
  launchServer: async (options = {}) =>
    start(launchOptions(options), async (ready) => {
      await captureEveryMessage();
      return playwright.chromium.launchServer(ready);
    }),
} satisfies Partial<Chromium>);

/** Refuses to launch, as the filter only fits a Chromium. */
export const firefox: BrowserType = withoutLaunch(playwright.firefox);

/** Refuses to launch, as the filter only fits a Chromium. */
export const webkit: BrowserType = withoutLaunch(playwright.webkit);

const stophwright: Omit<typeof playwright, "chromium"> & { chromium: Chromium } = Object.assign(
  Object.create(playwright) as typeof playwright,
  {
    chromium,
    firefox,
    webkit,
  },
);

export default stophwright;

async function start<Options extends Ready, Started>(
  options: Options,
  launch: (options: Options) => Promise<Started>,
): Promise<Started> {
  try {
    return await launch(options);
  } catch (error) {
    const missing = explainMissingBrowser(error, options);
    throw missing ?? (options.chromiumSandbox ? explainLaunchFailure(error) : error);
  }
}

function withRealWindows(browser: Browser): Browser {
  const newContext = browser.newContext.bind(browser);
  return Object.assign(browser, {
    browserType: () => chromium,
    newContext: (options = {}) => newContext(contextOptions(options)),
  } satisfies Partial<Browser>);
}

function withoutLaunch(browser: BrowserType): BrowserType {
  const refuse = (): Promise<never> => Promise.reject(refusal(browser.name()));
  return Object.assign(Object.create(browser) as BrowserType, {
    launch: refuse,
    launchPersistentContext: refuse,
    launchServer: refuse,
  });
}
