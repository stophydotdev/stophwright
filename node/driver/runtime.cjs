"use strict";

const { Bindings } = require("./bindings.cjs");
const { contextOf, Contexts } = require("./contexts.cjs");
const { History, holds, leave } = require("./history.cjs");
const { atMost } = require("./limit.cjs");
const { Session, UTILITY_WORLD_NAME } = require("./session.cjs");

/** With the name Playwright gives it, as the content itself may hold such a tag. */
const SET_CONTENT_TAG = /"k":"tag","v":"(?<tag>--playwright--set--content--[\w-]+--)"/u;
const PLAYWRIGHT_BINDING = "__playwright__binding__";
const EVALUATE_SCRIPT = "module.exports.f()";

/** A page that finds the function behind `expose_function` can call it with anything, and
 * Playwright ends its driver over a call it cannot read. The script's own sessions get any call. */
function isBindingCall(payload) {
  try {
    return typeof JSON.parse(payload).name === "string";
  } catch {
    return false;
  }
}

/**
 * Keeps the DevTools Runtime domain off: it runs a page's getters whenever the page logs an
 * object, which the page can count. Playwright learns script contexts from it, so those are
 * found another way until the script listens for messages.
 *
 * `handlesCommand` and `handlesEvent` return whether the message must not be passed on.
 */
class Runtime {
  constructor(pipe, capture) {
    this.pipe = pipe;
    this.capture = capture;
    this.targets = new Map();
    this.sessions = new Map();
    this.bindings = new Bindings(pipe);
    this.history = new History(pipe, this);
    this.lookups = new Contexts(pipe, (sessionId, context) => this.report(sessionId, context));
    this.commands = {
      "Page.addScriptToEvaluateOnNewDocument": (text) => this.addScript(text),
      "Page.createIsolatedWorld": (text) => this.createWorld(text),
      "Runtime.addBinding": (text) => this.addBinding(text),
      "Runtime.callFunctionOn": (text) => this.callFunction(text),
      "Runtime.evaluate": (text) => this.evaluate(text),
      "Runtime.enable": (text) => this.start(text),
      "Target.attachToTarget": (text) => this.exemptSession(text),
    };
    this.events = {
      "Page.frameAttached": (event, frame) => this.frameAttached(event, frame),
      "Page.frameDetached": (event) => this.frameDetached(event),
      "Page.frameNavigated": (event, frame) => this.frameNavigated(event, frame),
      "Page.frameStartedNavigating": (event) => this.navigationStarted(event),
      "Runtime.bindingCalled": (event, frame) => this.bindingCalled(event, frame),
      "Runtime.consoleAPICalled": (event) => this.messageLogged(event),
      "Runtime.exceptionThrown": (event, frame) => this.errorThrown(event, frame),
      "Runtime.executionContextCreated": (event, frame) => this.contextCreated(event, frame),
      "Runtime.executionContextDestroyed": (event) => this.contextDestroyed(event),
      "Runtime.executionContextsCleared": (event) => this.contextsCleared(event),
      "Target.attachedToTarget": (event, frame) => this.targetAttached(event, frame),
      "Target.detachedFromTarget": (event) => this.targetDetached(event),
    };
  }

  handlesCommand(name, text) {
    return this.commands[name]?.(text) ?? false;
  }

  handlesEvent(name, parse, frame) {
    return this.events[name]?.(parse(), frame) ?? false;
  }

  /** Leaves Runtime alone in a session the caller's script opened for itself. */
  exemptSession(text) {
    this.pipe.replies.set(JSON.parse(text).id, ({ result }) => {
      this.targets.delete(result?.sessionId);
    });
    return false;
  }

  start(text) {
    const { id, sessionId } = JSON.parse(text);
    const target = this.targets.get(sessionId);
    if (!target) return false;
    const session = new Session(target);
    this.sessions.set(sessionId, session);
    session.enabled = this.capture.on;
    if (session.enabled) return false;
    if (session.isWorker) this.listContexts(text, sessionId);
    else queueMicrotask(() => this.pipe.emit({ id, result: {}, sessionId }));
    return true;
  }

  /** A worker has its one context before its script runs, so Runtime is off again by then. */
  listContexts(enable, sessionId) {
    this.pipe.write(enable);
    this.pipe.send(sessionId, "Runtime.disable");
  }

  /** Playwright names its own world once per session, before the first page loads. */
  addScript(text) {
    if (!text.includes(UTILITY_WORLD_NAME))
      return this.bindings.handlesCommand(text, this.sessions);
    const { params, sessionId } = JSON.parse(text);
    const session = this.sessions.get(sessionId);
    if (session) session.worldName = params.worldName;
    return false;
  }

  /** Playwright's function for `expose_function` would be on `window` until its script runs. */
  addBinding(text) {
    const { id, params, sessionId } = JSON.parse(text);
    if (params.name !== PLAYWRIGHT_BINDING || !this.sessions.has(sessionId)) return false;
    this.pipe.emit({ id, result: {}, sessionId });
    return true;
  }

  createWorld(text) {
    const { id, params, sessionId } = JSON.parse(text);
    if (!this.isQuiet(sessionId)) return false;
    const session = this.sessions.get(sessionId);
    session.worldName = params.worldName;
    const opened = session.openDocument(params.frameId);
    this.pipe.replies.set(id, ({ result }) => {
      const utility = result?.executionContextId;
      if (utility) {
        session.track(this.lookups.finish(sessionId, session, opened, utility));
      } else {
        session.track(this.lookups.find(sessionId, session, opened));
      }
    });
    this.pipe.write(text);
    return true;
  }

  /** `set_content()` waits for a message it logs itself, which only Runtime would pass on. */
  callFunction(text) {
    const tag = SET_CONTENT_TAG.exec(text)?.groups.tag;
    if (!tag) return this.bindings.handlesCommand(text, this.sessions);
    const { params, sessionId } = JSON.parse(text);
    if (!this.isQuiet(sessionId)) return false;
    this.pipe.emit({
      method: "Runtime.consoleAPICalled",
      params: {
        type: "debug",
        args: [{ type: "string", value: tag }],
        executionContextId: contextOf(params),
        timestamp: Date.now(),
      },
      sessionId,
    });
    return false;
  }

  /** Names the page as the source of Playwright's own script, which shows in the page's stacks. */
  evaluate(text) {
    if (this.bindings.handlesCommand(text, this.sessions)) return true;
    if (!text.includes(EVALUATE_SCRIPT)) return false;
    const command = JSON.parse(text);
    const address = this.sessions.get(command.sessionId)?.addressOf(command.params.contextId);
    if (!address) return false;
    command.params.expression += `\n//# sourceURL=${address}`;
    this.pipe.write(JSON.stringify(command));
    return true;
  }

  isQuiet(sessionId) {
    return this.sessions.get(sessionId)?.enabled === false;
  }

  find(sessionId, frameId, url) {
    const session = this.sessions.get(sessionId);
    session.openDocument(frameId, url);
    this.lookUp(sessionId, session, frameId);
  }

  lookUp(sessionId, session, frameId) {
    const opened = session.documents.get(frameId);
    if (session.worldName) session.track(this.lookups.find(sessionId, session, opened));
  }

  report(sessionId, context) {
    const session = this.sessions.get(sessionId);
    if (!session || session.contexts.has(context.id)) return;
    session.addContext(context);
    const { isRestored } = session.documents.get(context.auxData.frameId);
    this.bindings[isRestored ? "restore" : "connect"](sessionId, session, context.id);
    this.pipe.emit({ method: "Runtime.executionContextCreated", params: { context }, sessionId });
    for (const call of session.takeEarlyCalls(context.id)) this.pipe.forward(call);
  }

  /** Enables Runtime in every session for good. A stuck page holds this up only briefly. */
  async enableEverywhere({ pastErrors }) {
    const errorsSince = pastErrors ? 0 : Date.now();
    if (pastErrors) this.reportPastErrors();
    const enabled = [...this.sessions]
      .filter(([, session]) => !session.enabled)
      .map(([sessionId, session]) => {
        Object.assign(session, { enabled: true, errorsSince });
        return new Promise((resolve) => {
          this.pipe.send(sessionId, "Runtime.enable", {}, resolve);
        });
      });
    await atMost(Promise.all(enabled));
  }

  reportPastErrors() {
    for (const session of this.sessions.values()) {
      for (const error of session.pastErrors.splice(0)) this.pipe.forward(error);
    }
  }

  targetAttached({ params, sessionId }, frame) {
    this.targets.set(params.sessionId, params.targetInfo);
    return holds(this.sessions.get(sessionId), params, frame);
  }

  targetDetached({ params, sessionId }) {
    leave(this.sessions.get(sessionId), params.targetId);
    this.targets.delete(params.sessionId);
    this.sessions.delete(params.sessionId);
    this.pipe.forgetReplies(params.sessionId);
    return false;
  }

  frameAttached({ params, sessionId }, frame) {
    if (!this.isQuiet(sessionId)) return false;
    this.pipe.forward(frame);
    this.find(sessionId, params.frameId);
    return true;
  }

  frameDetached({ params, sessionId }) {
    const session = this.sessions.get(sessionId);
    if (session) this.endContexts(sessionId, session.removeFrame(params.frameId));
    return false;
  }

  navigationStarted({ params, sessionId }) {
    this.history.started(this.sessions.get(sessionId), params);
    return false;
  }

  frameNavigated({ params, sessionId }, frame) {
    const { id, url } = params.frame;
    const session = this.sessions.get(sessionId);
    if (!session) return false;
    const isRoot = id === session.rootFrameId;
    if (isRoot) session.documents.clear();
    if (!session.enabled) this.endContexts(sessionId, session.dropContexts(params.frame));
    this.pipe.forward(frame);
    session.openDocument(id, url);
    if (isRoot) this.history.arrived(sessionId, session, params.type);
    if (!session.enabled) this.lookUp(sessionId, session, id);
    return true;
  }

  endContexts(sessionId, ids) {
    for (const executionContextId of ids) {
      this.pipe.emit({
        method: "Runtime.executionContextDestroyed",
        params: { executionContextId },
        sessionId,
      });
    }
  }

  contextCreated({ params: { context }, sessionId }, frame) {
    const session = this.sessions.get(sessionId);
    if (!session) return false;
    session.returning?.contexts.push({ frameId: context.auxData?.frameId, frame });
    if (session.contexts.has(context.id)) return true;
    session.addContext(context);
    this.bindings.connect(sessionId, session, context.id);
    return false;
  }

  contextDestroyed({ params, sessionId }) {
    this.sessions.get(sessionId)?.contexts.delete(params.executionContextId);
    return false;
  }

  contextsCleared({ sessionId }) {
    this.sessions.get(sessionId)?.contexts.clear();
    return false;
  }

  /** The first page of a popup keeps its context's id, and calls before that id is found again. */
  bindingCalled({ params, sessionId }, frame) {
    const { executionContextId: contextId } = params;
    const session = this.sessions.get(sessionId);
    if (!session) return false;
    if (!isBindingCall(params.payload)) return true;
    if (!this.isQuiet(sessionId) || session.contexts.has(contextId)) return false;
    session.earlyCalls.push({ contextId, frame });
    return true;
  }

  messageLogged({ sessionId }) {
    return this.isQuiet(sessionId);
  }

  /** Chromium repeats a page's errors once Runtime is on, and Playwright would give a listener that
   * was just added the old ones too. They are kept for a script that asks for past errors. */
  errorThrown({ params, sessionId }, frame) {
    const session = this.sessions.get(sessionId);
    if (!session) return false;
    if (session.enabled && params.timestamp >= session.errorsSince) return false;
    if (session.enabled) session.pastErrors.push(frame);
    return true;
  }
}

module.exports = { Runtime };
