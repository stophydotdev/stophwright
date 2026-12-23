"use strict";

const CONTEXT_OF_OBJECT = /^-?\d+\.(?<id>\d+)\./u;
const ATTACHED_DELAY_MS = 10;

/** The id of the context that a DevTools handle belongs to. */
const contextOf = (object) => {
  const id = CONTEXT_OF_OBJECT.exec(object?.objectId ?? "")?.groups.id;
  return id && Number(id);
};

/**
 * Finds a frame's two script contexts without the DevTools Runtime domain, which would describe
 * every object the page has logged, and run the page's getters to do so.
 */
class Contexts {
  constructor(pipe, onFound) {
    this.pipe = pipe;
    this.onFound = onFound;
    this.pending = new Map();
  }

  /** Defers `frameAttached` lookup briefly so an immediate `frameNavigated` cancels it. */
  schedule(sessionId, frameId, run) {
    this.cancel(sessionId, frameId);
    const key = `${sessionId}:${frameId}`;
    const timer = setTimeout(() => {
      this.pending.delete(key);
      run();
    }, ATTACHED_DELAY_MS);
    timer.unref?.();
    this.pending.set(key, timer);
  }

  cancel(sessionId, frameId) {
    const key = `${sessionId}:${frameId}`;
    const timer = this.pending.get(key);
    if (timer) {
      clearTimeout(timer);
      this.pending.delete(key);
    }
  }

  cancelSession(sessionId) {
    const prefix = `${sessionId}:`;
    for (const [key, timer] of this.pending) {
      if (key.startsWith(prefix)) {
        clearTimeout(timer);
        this.pending.delete(key);
      }
    }
  }

  /** Reports both contexts of a document, unless the frame has shown another by then. */
  async find(sessionId, session, opened) {
    const { frameId } = opened;
    const report = this.reporter(sessionId, session, opened);
    const isRoot = frameId === session.rootFrameId;
    const root = isRoot && this.ofRoot(sessionId).then((id) => report(id, true, ""));
    const world = await this.call(sessionId, "Page.createIsolatedWorld", {
      frameId,
      grantUniveralAccess: true,
      worldName: session.worldName,
    });
    const utility = world?.executionContextId;
    report(utility, false, session.worldName);
    if (utility && !isRoot) report(await this.ofFrame(sessionId, utility), true, "");
    await root;
  }

  /** Reports both contexts when the isolated world id is already known. */
  async finish(sessionId, session, opened, utility) {
    const report = this.reporter(sessionId, session, opened);
    const isRoot = opened.frameId === session.rootFrameId;
    report(utility, false, session.worldName);
    const id = isRoot ? await this.ofRoot(sessionId) : await this.ofFrame(sessionId, utility);
    report(id, true, "");
  }

  reporter(sessionId, session, opened) {
    return (id, isDefault, name) => {
      if (id && session.shows(opened)) {
        const auxData = {
          frameId: opened.frameId,
          isDefault,
          type: isDefault ? "default" : "isolated",
        };
        this.onFound(sessionId, { id, name, origin: opened.url ?? "", auxData });
      }
    };
  }

  /** The session's own frame is where a script runs when no context is named. */
  async ofRoot(sessionId) {
    const answer = await this.call(sessionId, "Runtime.evaluate", { expression: "({})" });
    return contextOf(answer?.result);
  }

  /** Any other frame shows its context in the page's own handle to its document. */
  async ofFrame(sessionId, contextId) {
    const expression = "document";
    const isolated = await this.call(sessionId, "Runtime.evaluate", { expression, contextId });
    const objectId = isolated?.result?.objectId;
    const described = objectId && (await this.call(sessionId, "DOM.describeNode", { objectId }));
    const backendNodeId = described?.node.backendNodeId;
    const own = backendNodeId && (await this.call(sessionId, "DOM.resolveNode", { backendNodeId }));
    return contextOf(own?.object);
  }

  /** Resolves to `undefined` where the browser refuses, as it does once a frame is gone. */
  call(sessionId, method, params) {
    return new Promise((resolve) => {
      this.pipe.send(sessionId, method, params, ({ result }) => resolve(result));
    });
  }
}

module.exports = { contextOf, Contexts };
