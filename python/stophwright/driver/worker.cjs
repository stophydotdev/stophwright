"use strict";

const { atMost } = require("./limit.cjs");

/** The worker of the extension behind `chrome.runtime` on `google.com`. */
const WORKER = "chrome-extension://admccjkmockfdflocgggjfgdacdodkdf/background.js";

const ACTIVATES_WITHIN_MS = 10_000;

/** Settles once the worker activated. Chromium starts again a worker that ends before then. */
const ACTIVATED = `new Promise((done) => {
  const look = () => self.serviceWorker.state === "activated" && done(true);
  self.serviceWorker.addEventListener("statechange", look);
  look();
})`;

/**
 * Ends the extension worker that starts with every new profile, holds a renderer of its own and has
 * nothing to do. Pages keep `chrome.runtime`: Chromium starts the worker again when one sends it a
 * message, and that one stays. Playwright only lets go of this worker, so it never learns of it. That
 * also happens here to one that fails to say it activated.
 */
class IdleWorker {
  constructor(pipe) {
    this.pipe = pipe;
    this.sessionId = undefined;
  }

  /** Returns whether the event must not be passed on. */
  handlesEvent(name, parse) {
    if (name === "Target.attachedToTarget" && !this.sessionId) return this.end(parse().params);
    if (name !== "Target.detachedFromTarget" || !this.sessionId) return false;
    return parse().params.sessionId === this.sessionId;
  }

  end({ sessionId, targetInfo: { targetId, url } }) {
    if (url !== WORKER) return false;
    this.sessionId = sessionId;
    this.pipe.send(sessionId, "Runtime.runIfWaitingForDebugger");
    const activated = { expression: ACTIVATED, awaitPromise: true };
    const answer = new Promise((done) => {
      this.pipe.send(sessionId, "Runtime.evaluate", activated, done);
    });
    atMost(answer, ACTIVATES_WITHIN_MS).then((reply) => {
      this.pipe.forgetReplies(sessionId);
      if (reply?.result?.result?.value) {
        this.pipe.send(undefined, "Target.closeTarget", { targetId });
      } else this.pipe.send(undefined, "Target.detachFromTarget", { sessionId });
    });
    return true;
  }
}

module.exports = { IdleWorker };
