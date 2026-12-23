import process from "node:process";

/**
 * Without these variables Chromium turns translation off, and links lose `hrefTranslate`. The caller's own
 * would do too, but the browser would send them to Google. Google Chrome has them built in.
 */
export const BRAND_KEYS: Readonly<Record<string, string>> = {
  GOOGLE_API_KEY: "no",
  GOOGLE_DEFAULT_CLIENT_ID: "no",
  GOOGLE_DEFAULT_CLIENT_SECRET: "no",
};

/** Playwright's default switches that a page can measure. */
export const OBSERVABLE: readonly string[] = [
  "--disable-back-forward-cache",
  "--disable-component-extensions-with-background-pages",
  "--disable-field-trial-config",
  "--disable-ipc-flooding-protection",
  "--disable-popup-blocking",
  "--hide-scrollbars",
];

/**
 * Chromium reads only the last `--disable-features`, so this list replaces Playwright's. It leaves
 * out `ThirdPartyStoragePartitioning`, which a page can measure, and adds three that cost a renderer
 * each: `SpareRendererForSitePerProcess`, kept ready for a site nobody asked for,
 * `ApiContextualTasksPrivate`, an extension page of its own for every context, and
 * `TrackEmptyRendererProcessesForReuse`, which keeps the renderer of every closed page.
 * `NetworkServiceSandbox`, a trial on Windows and off in Chromium's releases, cancels the first load
 * of a new profile.
 */
const FEATURES_OFF = [
  "AvoidUnnecessaryBeforeUnloadCheckSync",
  "DestroyProfileOnBrowserClose",
  "HttpsUpgrades",
  "HttpsFirstBalancedModeAutoEnable",
  "LensOverlay",
  "MediaRouter",
  "PaintHolding",
  "AvoidCorsURLLoaderRestartOnRedirect",
  "TcpPortRandomizationWin",
  "OptimizationHints",
  "OptimizationGuideModelDownloading",
  "Translate",
  "AutofillServerCommunication",
  "CertificateTransparencyComponentUpdater",
  "LiveCaption",
  "HeavyAdIntervention",
  "NetworkTimeServiceQuerying",
  "AimEnabled",
  "PreconnectToSearch",
  "SpareRendererForSitePerProcess",
  "ApiContextualTasksPrivate",
  "NetworkServiceSandbox",
  "TrackEmptyRendererProcessesForReuse",
];

/** Resource limits that do not alter any web-exposed API. */
const RESOURCE_LIMITS = [
  "--disk-cache-size=16777216",
  "--media-cache-size=16777216",
  "--num-raster-threads=2",
];

/** Parts of the toolbar that take a renderer of their own, off where nobody sees the window. */
const UNSEEN_TOOLBAR = ["WebUIOmniboxPopup", "WebUIReloadButton"];

/**
 * A window whose page area is 1280 by 720, the size of Playwright's default viewport. Windows counts
 * an unseen border of 8 pixels at the sides and the bottom.
 */
const WINDOW = `--window-size=${process.platform === "win32" ? "1296,815" : "1280,807"}`;

/** A common desktop screen with a taskbar. Headless Chromium's own is 800 by 600. */
const SCREEN = "--screen-info={0,0 1920x1080 workAreaBottom=48}";

/** Asks the filter in `driver/` to take this browser. It removes the switch before the start. */
const FILTERED = "--stophwright";

/** Leaves `navigator.webdriver` false, as in a browser that a person started. */
const NOT_AUTOMATED = "--disable-blink-features=AutomationControlled";

export const WEBRTC_POLICY: RegExp = /^--(?:force-)?webrtc-ip-handling-policy=/u;

/**
 * Keeps WebRTC from going around a proxy, which would show a page the machine's own address. It is
 * on without a proxy too, as a context may bring one after the browser has started. The second is
 * for `chrome-headless-shell`, which takes no notice of the first.
 */
export const WEBRTC_PROXY_ONLY: readonly string[] = [
  "--webrtc-ip-handling-policy=disable_non_proxied_udp",
  "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
];

export function switches({ headless }: { headless: boolean }): string[] {
  const features = headless ? [...FEATURES_OFF, ...UNSEEN_TOOLBAR] : FEATURES_OFF;
  const window = headless ? [WINDOW, SCREEN] : [WINDOW];
  return [
    FILTERED,
    NOT_AUTOMATED,
    ...RESOURCE_LIMITS,
    `--disable-features=${features.join(",")}`,
    ...window,
  ];
}
