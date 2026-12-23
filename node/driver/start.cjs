"use strict";

/** Loaded before Playwright for Python's driver, in the driver's own process. */

const { enableCompileCache } = require("node:module");
const { dirname } = require("node:path");
const process = require("node:process");

const { listensToPages, readsPastMessages } = require("./listeners.cjs");
const { captureMessages, interceptLaunches } = require("./pipe.cjs");

const LONGEST_MATCH = 64;

/** The browser inherits this environment, so stophwright's own variables are taken out of it. */
function restoreEnvironment() {
  const { STOPHWRIGHT_NODE_OPTIONS: callerOptions } = process.env;
  if (callerOptions) process.env.NODE_OPTIONS = callerOptions;
  else delete process.env.NODE_OPTIONS;
  delete process.env.STOPHWRIGHT_NODE_OPTIONS;
  delete process.env.STOPHWRIGHT_DRIVER_CACHE;
}

/** Holds a request that needs a page's messages, and all after it, until pages report them. */
function watchRequests(stdin) {
  const pass = stdin.emit.bind(stdin);
  let tail = "";
  const watch = (event, ...values) => {
    if (event !== "data") return pass(event, ...values);
    const request = tail + values[0].toString("latin1");
    tail = request.slice(-LONGEST_MATCH);
    const pastErrors = readsPastMessages(request);
    if (!(pastErrors || listensToPages(request))) return pass(event, ...values);
    const held = [];
    stdin.emit = (...later) => {
      held.push(later);
      return true;
    };
    captureMessages({ pastErrors }).then(() => {
      stdin.emit = watch;
      pass(event, ...values);
      for (const later of held) stdin.emit(...later);
    });
    return true;
  };
  stdin.emit = watch;
}

enableCompileCache?.(process.env.STOPHWRIGHT_DRIVER_CACHE);
restoreEnvironment();
interceptLaunches(dirname(process.argv[1]));
watchRequests(process.stdin);
