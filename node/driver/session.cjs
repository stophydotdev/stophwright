"use strict";

const PAGE_WORLD = "page";
const UTILITY_WORLD = "utility";
const UTILITY_WORLD_NAME = "__playwright_utility_world";

/** What the filter knows of one DevTools session: its frames, and the script contexts in them. */
class Session {
  constructor({ type, targetId }) {
    this.isWorker = type.endsWith("worker");
    this.rootFrameId = targetId;
    this.enabled = false;
    this.errorsSince = 0;
    this.worldName = undefined;
    this.hasBindings = false;
    this.contexts = new Map();
    this.documents = new Map();
    this.lookups = new Set();
    this.earlyCalls = [];
    this.pastErrors = [];
    this.bindingScripts = [];
    this.leftTargets = new Set();
    this.returning = undefined;
  }

  /** Resolves once every context that is being looked for is found, or its frame is gone. */
  async lookedUp() {
    await Promise.all(this.lookups);
  }

  async track(lookup) {
    this.lookups.add(lookup);
    await lookup;
    this.lookups.delete(lookup);
  }

  /** Takes the calls of exposed functions that came before the context they were made in. */
  takeEarlyCalls(contextId) {
    const ready = this.earlyCalls.filter((call) => call.contextId === contextId);
    this.earlyCalls = this.earlyCalls.filter((call) => call.contextId !== contextId);
    return ready.map(({ frame }) => frame);
  }

  /** Starts a new document in a frame. The returned object identifies it until the next one. */
  openDocument(frameId, url) {
    const opened = { frameId, url: url ?? this.documents.get(frameId)?.url };
    this.documents.set(frameId, opened);
    return opened;
  }

  /** Whether the frame still shows this document. */
  shows(opened) {
    return this.documents.get(opened.frameId) === opened;
  }

  /** Forgets a frame, and returns the ids of its contexts. */
  removeFrame(frameId) {
    this.documents.delete(frameId);
    return this.dropContexts({ id: frameId, parentId: this.rootFrameId });
  }

  addContext({ id, name, origin, auxData }) {
    const utility = name.startsWith(UTILITY_WORLD_NAME) ? UTILITY_WORLD : undefined;
    const world = auxData?.isDefault ? PAGE_WORLD : utility;
    this.contexts.set(id, { frameId: auxData?.frameId, origin, world });
  }

  pageContexts() {
    return [...this.contexts].filter(([, { world }]) => world === PAGE_WORLD).map(([id]) => id);
  }

  isPageContext(id) {
    return this.contexts.get(id)?.world === PAGE_WORLD;
  }

  /** Forgets the contexts a new document replaces, and returns their ids. */
  dropContexts({ id, parentId }) {
    if (!parentId) {
      this.documents.clear();
      this.earlyCalls = [];
    }
    const replaced = [...this.contexts]
      .filter(([, { frameId }]) => !parentId || frameId === id)
      .map(([contextId]) => contextId);
    for (const contextId of replaced) this.contexts.delete(contextId);
    return replaced;
  }

  /** The address of the page a context belongs to, or as much of it as is known. */
  addressOf(contextId) {
    const { frameId, origin } = this.contexts.get(contextId) ?? {};
    return this.documents.get(frameId)?.url ?? origin;
  }
}

module.exports = { Session, UTILITY_WORLD_NAME };
