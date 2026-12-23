"use strict";

const { randomBytes } = require("node:crypto");

const NAME_BYTES = 8;
const PROPERTY = "__playwright__binding__controller__";
const KEY = `e${randomBytes(NAME_BYTES).toString("hex")}`;
const FIND = `(list => () => list(performance)['${KEY}']?.[0].listener.it)(getEventListeners)`;
const CONTROLLER_START = "(globalThis, '__playwright__binding__')";
const NEW_CONTROLLER = `new (module.exports.BindingsController())${CONTROLLER_START}`;

/** What to change in a script that reaches the object by calling the function `find`. */
const bindingSource = (find) => [
  [`globalThis['${PROPERTY}']`, `${find}()`],
  ["if (!globalThis[property])", `if (!${find}())`],
  [
    `globalThis[property] = ${NEW_CONTROLLER}`,
    `performance.addEventListener('${KEY}', Object.assign(() => {}, { it: ${NEW_CONTROLLER} }))`,
  ],
  [
    "this._globalBindingName = globalBindingName;",
    "this._unsent = []; this._send = text => this._unsent.push(text); this._connect = send => { this._send = text => send(text); for (const text of this._unsent.splice(0)) send(text); };",
  ],
  ["this._global[this._globalBindingName](", "this._send("],
  [
    "addBinding(bindingName, noGlobal) {",
    "addBinding(bindingName, noGlobal) { if (this._bindings.has(bindingName)) return;",
  ],
  [
    "(...args) => this.callBinding(bindingName, ...args)",
    "Object.defineProperty(this.callBinding.bind(this, bindingName), 'name', { value: bindingName })",
  ],
];

const GIVEN_FIND = 2;

const EVALUATE_SOURCE = [
  ["var UtilityScript = class {", `var find = ${FIND};\\nvar UtilityScript = class {`],
  ["globalThis[kBindingsControllerProperty].callBinding(", "find().callBinding("],
  ["var UtilityScript = class {", "var UtilityScript = (() => class {"],
  [
    "  evaluate(isFunction, returnByValue, expression, argCount, ...argsAndHandles) {",
    "  get evaluate() { return this['']; }\\n  async [''](isFunction, returnByValue, expression, argCount, ...argsAndHandles) {",
  ],
  [
    "return void 0;\\n    }\\n  }\\n};\\nfunction isThenable(",
    "return void 0;\\n    }\\n  }\\n})();\\nfunction isThenable(",
  ],
  [
    "let result = this.global.eval(expression);",
    `await null;\\n    let result = this.global.eval(expression + '\\\\n//# sourceURL=' + this.global.location.href);\\n    if (isFunction === ${GIVEN_FIND}) result = result(find);`,
  ],
  ["UtilityScript", "f"],
];

const SCRIPT_FIELD = /"(?:expression|source)":/u;
const SCRIPT_END = "(globalThis, ";
const LONG_SCRIPT = 5000;
const MOST_SCRIPTS = 8;
const patched = new Map();

const replaceEach = (text, replacements) =>
  replacements.reduce((source, [from, to]) => source.replaceAll(from, () => to), text);

/** `getEventListeners` is a function of the DevTools console, which a page cannot see or replace. */
const withConsole = (text) => text.replace(SCRIPT_FIELD, '"includeCommandLineAPI":true,$&');

/** Makes `evaluate` look like the page's own script in the stack that a page's functions see. The
 * `await` ends the stack of the DevTools call, and `sourceURL` names the page as the source. */
function anonymizeEvaluate(text) {
  const known = EVALUATE_SOURCE.every(([from]) => text.includes(from));
  return known ? withConsole(replaceEach(text, EVALUATE_SOURCE)) : text;
}

/** Keeps the object behind `expose_function` off `window`. It hangs on a listener of an event that
 * never fires, on `performance`, which `document.open()` leaves alone. */
function hideBindings(text) {
  if (!text.includes("__playwright__binding__")) return text;
  const hidden = replaceEach(text, bindingSource(FIND));
  return hidden === text ? text : withConsole(hidden);
}

/** A function call has no console, so `evaluate` gives such a script `find`. It knows the script by
 * its `isFunction`, as a page can replace the methods of a string to watch them. */
function hideInArguments(text) {
  if (!text.includes(PROPERTY)) return text;
  const command = JSON.parse(text);
  const [, isFunction, , expression] = command.params.arguments;
  if (!expression?.value?.includes?.(PROPERTY)) return text;
  isFunction.value = GIVEN_FIND;
  const hidden = replaceEach(expression.value, bindingSource("find"));
  expression.value = `find => { const given = ${hidden}\n; return given; }`;
  return JSON.stringify(command);
}

/** Whether a command has a script that reaches that object. */
const usesBindings = (text) => text.includes(KEY);

/** Whether a command puts the object behind `expose_function` in a page. */
const startsBindings = (text) => text.includes(`addEventListener('${KEY}'`);

/** Gives that object the browser's function `name`, and takes the function off `window`. */
const connectBindings = (name) => ({
  expression: `{ const send = globalThis['${name}']; delete globalThis['${name}']; ${FIND}()?._connect(send); }`,
  includeCommandLineAPI: true,
});

/** Playwright describes a logged element with a user gesture, which the page sees as a click. */
function dropUserGesture(text) {
  const describesElement = text.includes('"JSHandle@\\" + injected');
  return describesElement ? text.replace('"userGesture":true', '"userGesture":false') : text;
}

const patchExpression = (text) => anonymizeEvaluate(hideBindings(text));

/** Playwright evaluates the same few long scripts in every document, so each is patched once. What
 * follows `SCRIPT_END` differs. */
function patchEvaluate(text) {
  const start = text.indexOf('"expression":');
  const end = text.lastIndexOf(SCRIPT_END);
  if (end - start < LONG_SCRIPT || text.includes(CONTROLLER_START)) return patchExpression(text);
  const script = text.slice(start, end);
  if (!patched.has(script)) {
    if (patched.size === MOST_SCRIPTS) patched.clear();
    patched.set(script, patchExpression(script));
  }
  return text.slice(0, start) + patched.get(script) + text.slice(end);
}

const PATCHES = {
  "Page.addScriptToEvaluateOnNewDocument": hideBindings,
  "Runtime.callFunctionOn": (text) => hideInArguments(dropUserGesture(text)),
  "Runtime.evaluate": patchEvaluate,
};

/** Rewrites the scripts Playwright runs in the page, and leaves one it does not know as it is. */
const patchScripts = (name, text) => PATCHES[name]?.(text) ?? text;

/** The parts of Playwright's `evaluate` that are replaced, for the test that they still exist. */
const REWRITTEN = EVALUATE_SOURCE.map(([from]) => from);

module.exports = { REWRITTEN, connectBindings, patchScripts, startsBindings, usesBindings };
