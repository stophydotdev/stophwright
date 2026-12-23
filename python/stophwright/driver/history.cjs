"use strict";

const { atMost } = require("./limit.cjs");

const RESTORED = "BackForwardCacheRestore";
const TO_ANOTHER_DOCUMENT = "historyDifferentDocument";
const MOST_LEFT = 1000;
const ATTACH = { autoAttach: true, flatten: true, waitForDebuggerOnStart: true };

/** Remembers an embedded site or worker of a page that was left. It keeps its id. */
function leave(session, targetId) {
  if (!(session && targetId)) return;
  session.leftTargets.add(targetId);
  if (session.leftTargets.size <= MOST_LEFT) return;
  const [oldest] = session.leftTargets;
  session.leftTargets.delete(oldest);
}

/** Whether to keep the news of this target until the page it belongs to is back. */
function holds(session, { sessionId, targetInfo }, frame) {
  const isBack = session?.leftTargets.delete(targetInfo.targetId);
  if (!(isBack && session.returning)) return false;
  session.returning.targets.push({ frame, sessionId });
  return true;
}

/**
 * Tells Playwright about a page that Chromium shows again as it was left. Chromium only says that
 * the page is back: not that it has loaded, nor which frames it has. It names the page's embedded
 * sites and script contexts before the page itself, where Playwright drops them.
 */
class History {
  constructor(pipe, runtime) {
    this.pipe = pipe;
    this.runtime = runtime;
  }

  /** From here until the page changes, what Chromium names too early is kept. */
  started(session, { frameId, navigationType }) {
    if (!session || frameId !== session.rootFrameId) return;
    this.release(session);
    if (navigationType === TO_ANOTHER_DOCUMENT) session.returning = { contexts: [], targets: [] };
  }

  /** Passes on what was kept. */
  release(session) {
    const targets = session.returning?.targets ?? [];
    session.returning = undefined;
    for (const { frame } of targets) this.pipe.forward(frame);
  }

  /** Runs once Playwright knows of the new page in the session's own frame. */
  async arrived(sessionId, session, type) {
    if (type !== RESTORED) {
      this.release(session);
      return;
    }
    const opened = session.documents.get(session.rootFrameId);
    opened.isRestored = true;
    for (const contextId of session.pageContexts()) {
      this.runtime.bindings.restore(sessionId, session, contextId);
    }
    const sites = session.returning?.targets.map((site) => this.framesOf(site.sessionId)) ?? [];
    const page = await this.framesOf(sessionId);
    const embedded = (await atMost(Promise.all(sites))) ?? [];
    if (!(page && session.shows(opened))) return;
    this.addFrames(sessionId, session, page);
    this.addFrames(sessionId, session, {
      childFrames: embedded.filter(Boolean).map(({ frame }) => ({ frame })),
    });
    this.release(session);
    await this.ask(sessionId, "Target.setAutoAttach", ATTACH);
    if (session.shows(opened)) this.finish(sessionId, page);
  }

  async framesOf(sessionId) {
    const answer = await this.ask(sessionId, "Page.getFrameTree");
    return answer?.frameTree;
  }

  ask(sessionId, method, params) {
    return this.runtime.lookups.call(sessionId, method, params);
  }

  addFrames(sessionId, session, { childFrames = [] }) {
    for (const child of childFrames) {
      if (!session.documents.has(child.frame.id)) this.addFrame(sessionId, session, child.frame);
      this.addFrames(sessionId, session, child);
    }
  }

  addFrame(sessionId, session, frame) {
    const { id: frameId, parentId: parentFrameId } = frame;
    const attached = { frameId, parentFrameId };
    this.pipe.emit({ method: "Page.frameAttached", params: attached, sessionId });
    const navigated = { frame, type: "Navigation" };
    this.pipe.emit({ method: "Page.frameNavigated", params: navigated, sessionId });
    session.openDocument(frameId, frame.url).isRestored = true;
    if (!session.enabled) this.runtime.lookUp(sessionId, session, frameId);
    for (const context of session.returning?.contexts ?? []) {
      if (context.frameId === frameId) this.pipe.forward(context.frame);
    }
  }

  /** The frames of a page finish before the page. */
  finish(sessionId, { childFrames = [], frame }) {
    for (const child of childFrames) this.finish(sessionId, child);
    for (const name of ["DOMContentLoaded", "load"]) {
      const params = { frameId: frame.id, loaderId: frame.loaderId, name, timestamp: 0 };
      this.pipe.emit({ method: "Page.lifecycleEvent", params, sessionId });
    }
  }
}

module.exports = { History, holds, leave };
