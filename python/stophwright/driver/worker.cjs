"use strict";

/**
 * Ends the idle service worker of the extension behind `chrome.runtime` on `google.com`.
 * Chromium starts it with every fresh profile and keeps a renderer alive for it; once it has
 * activated, closing its target frees that renderer while pages keep `chrome.runtime`.
 */
const EXTENSION_WORKER = "chrome-extension://admccjkmockfdflocgggjfgdacdodkdf/background.js";
const ACTIVATED =
  "new Promise(done => { const look = () => self.serviceWorker.state === 'activated' && done(true); self.serviceWorker.addEventListener('statechange', look); look(); })";
const FIRST_PROBE_MS = 150;
const SECOND_PROBE_MS = 500;
const PROBE_DELAYS_MS = [0, FIRST_PROBE_MS, SECOND_PROBE_MS];

class IdleWorker {
  constructor(pipe) {
    this.pipe = pipe;
    this.ended = false;
    this.timers = [];
    for (const delay of PROBE_DELAYS_MS) {
      const timer = setTimeout(() => this.probe(), delay);
      timer.unref?.();
      this.timers.push(timer);
    }
  }

  observe(event, parse) {
    if (this.ended) return;
    if (event !== "Target.targetCreated" && event !== "Target.attachedToTarget") return;
    const { targetInfo } = parse().params ?? {};
    if (targetInfo?.url === EXTENSION_WORKER) this.stop(targetInfo.targetId);
  }

  probe() {
    if (this.ended) return;
    this.pipe.send(
      undefined,
      "Target.getTargets",
      { filter: [{ type: "service_worker" }] },
      ({ result }) => {
        const found = result?.targetInfos?.find((info) => info.url === EXTENSION_WORKER);
        if (found) this.stop(found.targetId);
      },
    );
  }

  stop(targetId) {
    if (this.ended || !targetId) return;
    this.ended = true;
    this.close();
    this.pipe.send(
      undefined,
      "Target.attachToTarget",
      { targetId, flatten: true },
      ({ result }) => {
        const sessionId = result?.sessionId;
        if (!sessionId) return;
        this.pipe.send(
          sessionId,
          "Runtime.evaluate",
          { expression: ACTIVATED, awaitPromise: true },
          () => {
            this.pipe.send(undefined, "Target.closeTarget", { targetId });
          },
        );
      },
    );
  }

  close() {
    for (const timer of this.timers.splice(0)) clearTimeout(timer);
  }
}

module.exports = { IdleWorker };
