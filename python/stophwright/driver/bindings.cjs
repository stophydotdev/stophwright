"use strict";

const { randomBytes } = require("node:crypto");

const { atMost } = require("./limit.cjs");
const { connectBindings, startsBindings, usesBindings } = require("./scripts.cjs");

const NAME_BYTES = 8;
const INIT_SCRIPT = '"method":"Page.addScriptToEvaluateOnNewDocument"';

/**
 * Carries calls of `expose_function` from a page to the driver. Chromium adds the function behind
 * them to every new page only while Runtime is on, so each page gets one of its own.
 */
class Bindings {
  constructor(pipe) {
    this.pipe = pipe;
  }

  /** Playwright adds a function to a page's later documents, then to the contexts it knows of, and
   * leaves out the others without a word. So its first command is answered once it knows them all. */
  handlesCommand(text, sessions) {
    if (!usesBindings(text)) return false;
    const { id, params, sessionId } = JSON.parse(text);
    const session = sessions.get(sessionId);
    if (!session) return false;
    if (text.includes(INIT_SCRIPT)) session.bindingScripts.push(params.source);
    if (!startsBindings(text)) return false;
    session.hasBindings = true;
    if (text.includes(INIT_SCRIPT)) this.pipe.replies.set(id, () => atMost(session.lookedUp()));
    this.pipe.write(text);
    for (const contextId of session.pageContexts()) this.connect(sessionId, session, contextId);
    return true;
  }

  /** A page that Chromium shows again lacks the functions added since it was left. */
  restore(sessionId, session, contextId) {
    if (!session.isPageContext(contextId)) return;
    for (const expression of session.bindingScripts) {
      const params = { contextId, expression, includeCommandLineAPI: true };
      this.pipe.send(sessionId, "Runtime.evaluate", params);
    }
    this.connect(sessionId, session, contextId);
  }

  connect(sessionId, session, executionContextId) {
    if (!(session.hasBindings && session.isPageContext(executionContextId))) return;
    const name = `f${randomBytes(NAME_BYTES).toString("hex")}`;
    this.pipe.send(sessionId, "Runtime.addBinding", { name, executionContextId });
    this.pipe.send(sessionId, "Runtime.evaluate", {
      ...connectBindings(name),
      contextId: executionContextId,
    });
  }
}

module.exports = { Bindings };
