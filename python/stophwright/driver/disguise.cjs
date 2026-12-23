"use strict";

const { execFileSync } = require("node:child_process");
const { mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } = require("node:fs");
const { arch, homedir, platform, release } = require("node:os");
const { dirname, isAbsolute, join } = require("node:path");
const process = require("node:process");

const { brandList } = require("./brands.cjs");

const CHROME = /Google.Chrome(?! for Testing)/u;
const CHROMIUM = /Chrom/u;
const HEADLESS = /^--headless(?:=|$)/u;
const NAMED = /^--user-agent=/u;
const VERSION = /(?<full>(?<major>\d+)\.\d+\.\d+\.\d+)/u;
const OVERRIDE = "Emulation.setUserAgentOverride";
const SHOWN = new Set([OVERRIDE, "Emulation.setLocaleOverride", "Emulation.setTimezoneOverride"]);
const DETACH = "Target.detachFromTarget";
const VERSION_TIMEOUT_MS = 5000;
const SMALLEST_BROWSER = 50_000_000;

/** What Chromium reports for each Windows build, from the first build that has it. */
const WINDOWS_CONTRACTS = Object.entries({
  "10.0.0": 0,
  "14.0.0": 22_000,
  "15.0.0": 22_621,
  "19.0.0": 26_100,
});
const SYSTEMS = {
  darwin: { platform: "macOS", userAgent: "Macintosh; Intel Mac OS X 10_15_7" },
  linux: { platform: "Linux", userAgent: "X11; Linux x86_64" },
  win32: { platform: "Windows", userAgent: "Windows NT 10.0; Win64; x64" },
};

const PLAYWRIGHTS_OWN = /[/\\]chromium-(?<revision>\d+)[/\\]/u;

const described = new Map();

/** Reads the browser's own words for its version. On Windows it opens a window instead of
 * answering, so there the file or folder that carries the version is read. */
function describe(file, browsers) {
  const ask = platform() === "win32" ? listed : remembered;
  const build = `${file} ${statSync(file).mtimeMs}`;
  if (!described.has(build)) described.set(build, downloaded(file, browsers) ?? ask(file));
  return described.get(build);
}

/** Playwright knows the version of the Chromium it downloaded, and asking starts a process. */
function downloaded(file, browsers) {
  const { revision } = PLAYWRIGHTS_OWN.exec(file)?.groups ?? {};
  const own = browsers.find((browser) => browser.name === "chromium");
  return own?.revision === revision ? `Chromium ${own.browserVersion}` : undefined;
}

const attempt = (work) => {
  let done;
  try {
    done = work();
  } catch {
    done = undefined;
  }
  return done;
};

const EXEC_TARGET = /\bexec\s+(?:"(?<dq>[^"]+)"|'(?<sq>[^']+)'|(?<bare>\/\S+))/u;

function cacheTarget(file) {
  const stat = statSync(file, { bigint: true });
  if (stat.size >= SMALLEST_BROWSER) return stat;
  const text = attempt(() => readFileSync(file, "utf8"));
  const groups = text ? EXEC_TARGET.exec(text)?.groups : undefined;
  const target = groups?.dq ?? groups?.sq ?? groups?.bare;
  if (!(target && isAbsolute(target))) return;
  const targetStat = attempt(() => statSync(target, { bigint: true }));
  return targetStat && targetStat.size >= SMALLEST_BROWSER ? targetStat : undefined;
}

/** Asking starts a process, so the answer is kept for the next one, in a file the Rust crate shares.
 * A small file may be a script, which stays the same when the browser behind it is updated. */
function remembered(file) {
  const stat = cacheTarget(file);
  if (!stat) return asked(file);
  const { ino, mtimeNs, size } = stat;
  const { STOPHWRIGHT_HOME, XDG_CACHE_HOME: xdg = "" } = process.env;
  const cache = isAbsolute(xdg) ? xdg : join(homedir(), ".cache");
  const versions = join(STOPHWRIGHT_HOME || join(cache, "stophwright"), "versions");
  const kept = join(versions, `${ino}-${size}-${mtimeNs}`);
  const known = attempt(() => readFileSync(kept, "utf8"));
  if (known?.endsWith("\n") && VERSION.test(known)) return known;
  const version = asked(file);
  if (!VERSION.test(version)) return version;
  attempt(() => mkdirSync(versions, { recursive: true }));
  attempt(() => writeFileSync(kept, version));
  return version;
}

const asked = (file) =>
  execFileSync(file, ["--version"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
    timeout: VERSION_TIMEOUT_MS,
  });

const listed = (file) => {
  const version = readdirSync(dirname(file)).find((name) => VERSION.test(name));
  return `${CHROME.test(file) ? "Google Chrome" : "Chromium"} ${version}`;
};

/** Chromium always gives three numbers, where macOS calls itself 15.5. */
const threeNumbers = (version) => {
  const [major, minor = "0", patch = "0"] = version.split(".");
  return `${major}.${minor}.${patch}`;
};

let cachedSystemVersion;

const systemVersion = () => {
  if (cachedSystemVersion !== undefined) return cachedSystemVersion;
  if (platform() === "darwin") {
    const said = execFileSync("/usr/bin/sw_vers", ["-productVersion"], { encoding: "utf8" });
    cachedSystemVersion = threeNumbers(said.trim());
  } else if (platform() === "win32") {
    const build = Number(release().split(".")[2]);
    const [version] = WINDOWS_CONTRACTS.findLast(([, first]) => build >= first);
    cachedSystemVersion = version;
  } else {
    cachedSystemVersion = "";
  }
  return cachedSystemVersion;
};

function identify(description) {
  const { full, major } = VERSION.exec(description)?.groups ?? {};
  const system = SYSTEMS[platform()];
  if (!(full && system && CHROMIUM.test(description))) return;
  const brand = CHROME.test(description) ? "Google Chrome" : "Chromium";
  return {
    userAgent: `Mozilla/5.0 (${system.userAgent}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/${major}.0.0.0 Safari/537.36`,
    userAgentMetadata: {
      brands: brandList(brand, major, major),
      fullVersionList: brandList(brand, major, full),
      fullVersion: full,
      platform: system.platform,
      platformVersion: systemVersion(),
      architecture: arch() === "arm64" ? "arm" : "x86",
      bitness: "64",
      model: "",
      mobile: false,
      wow64: false,
      formFactors: ["Desktop"],
    },
  };
}

/**
 * Takes "Headless" out of the user agent of a browser about to start. The switch reaches every
 * request and worker, but empties the client hints, which the returned identity puts back.
 */
function hideHeadless(file, args, browsers) {
  const isHeadless = args.some((arg) => HEADLESS.test(arg));
  const isNamed = args.some((arg) => NAMED.test(arg));
  if (!isHeadless || isNamed) return;
  let identity;
  try {
    identity = identify(describe(file, browsers));
  } catch {
    return;
  }
  if (identity) args.splice(-1, 0, `--user-agent=${identity.userAgent}`);
  return identity;
}

/** Gives every page and worker the client hints of `identity`, and shared workers the language and
 * time zone of their context, which Playwright leaves out. */
class Disguise {
  constructor(pipe, identity) {
    this.pipe = pipe;
    this.identity = identity;
    this.owners = new Map();
    this.targetIds = new Set();
    this.sharedWorkers = new Set();
  }

  observe(event, parse) {
    if (event === "Target.attachedToTarget") this.dress(parse().params);
    if (event === "Target.detachedFromTarget") this.forget(parse().params.sessionId);
  }

  forget(sessionId) {
    const owner = this.owners.get(sessionId);
    if (owner) {
      this.owners.delete(sessionId);
      this.targetIds.delete(owner.targetId);
    }
    this.sharedWorkers.delete(sessionId);
  }

  /** Playwright leaves a shared worker as it starts, which would take what it was told away. */
  handlesCommand(name, text) {
    if (name !== DETACH || this.sharedWorkers.size === 0) return false;
    const { id, params, sessionId } = JSON.parse(text);
    if (!this.sharedWorkers.has(params.sessionId)) return false;
    this.pipe.send(params.sessionId, "Runtime.runIfWaitingForDebugger");
    queueMicrotask(() => this.pipe.emit({ id, result: {}, sessionId }));
    return true;
  }

  /** A target's first session is Playwright's. In a later one, the script's own, this would replace
   * the user agent the script chose. */
  dress({ sessionId, targetInfo: { browserContextId, targetId, type } }) {
    if (type === "browser" || this.targetIds.has(targetId)) return;
    if (this.identity) this.pipe.send(sessionId, OVERRIDE, this.identity);
    if (type === "shared_worker") this.dressSharedWorker(sessionId, browserContextId);
    this.targetIds.add(targetId);
    this.owners.set(sessionId, { context: browserContextId, shown: new Map(), targetId });
  }

  dressSharedWorker(sessionId, browserContextId) {
    this.sharedWorkers.add(sessionId);
    for (const owner of this.owners.values()) {
      if (owner.context === browserContextId && owner.shown.size > 0) {
        for (const [name, params] of owner.shown) this.pipe.send(sessionId, name, params);
        return;
      }
    }
  }

  /** Fills client hints and remembers shown overrides in one parse. */
  prepareCommand(name, text) {
    if (!SHOWN.has(name)) return text;
    const command = JSON.parse(text);
    const { params, sessionId } = command;
    let out = text;
    if (this.identity && name === OVERRIDE) {
      if (!params.userAgent) Object.assign(params, this.identity);
      else if (params.userAgentMetadata) {
        const { brands, fullVersion, fullVersionList } = this.identity.userAgentMetadata;
        const versions = { brands, fullVersion, fullVersionList };
        params.userAgentMetadata = { ...versions, ...params.userAgentMetadata };
      }
      out = JSON.stringify(command);
    }
    this.owners.get(sessionId)?.shown.set(name, params);
    return out;
  }
}

module.exports = { Disguise, hideHeadless, threeNumbers };
