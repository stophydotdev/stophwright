"use strict";

const { channel } = require("node:diagnostics_channel");
const { EventEmitter } = require("node:events");
const { join } = require("node:path");

const { Disguise, hideHeadless } = require("./disguise.cjs");
const { Runtime } = require("./runtime.cjs");
const { patchScripts } = require("./scripts.cjs");
const { takeSize, Windows } = require("./window.cjs");
const { IdleWorker } = require("./worker.cjs");

const COMMANDS_FD = 3;
const EVENTS_FD = 4;
const HEADER_BYTES = 64;
const METHOD_PREFIX = '"method":"';
const EVENT_PREFIX = '{"method":"';
const REPLY_PREFIX = '{"id":';
const FIRST_OWN_ID = 2_000_000_000;

function extractMethod(text) {
  const at = text.indexOf(METHOD_PREFIX);
  if (at === -1 || at > HEADER_BYTES) return;
  const start = at + METHOD_PREFIX.length;
  const end = text.indexOf('"', start);
  return end === -1 ? undefined : text.slice(start, end);
}

function extractEvent(header) {
  if (!header.startsWith(EVENT_PREFIX)) return;
  const end = header.indexOf('"', EVENT_PREFIX.length);
  return end === -1 ? undefined : header.slice(EVENT_PREFIX.length, end);
}

function extractReplyId(header) {
  if (!header.startsWith(REPLY_PREFIX)) return Number.NaN;
  return Number.parseInt(header.slice(REPLY_PREFIX.length), 10);
}

const pipes = new Set();
const capture = { on: false };

/** The DevTools pipe between Playwright's driver and one browser. What it does not know, it
 * passes on unchanged. */
class Pipe {
  constructor(commands, events, { identity, size }) {
    this.lastId = FIRST_OWN_ID;
    this.replies = new Map();
    this.ownReplies = new Map();
    this.writeRaw = commands.write.bind(commands);
    this.toDriver = new EventEmitter();
    Object.defineProperty(this.toDriver, "readable", { get: () => events.readable });
    this.toDriver.resume = () => events.resume();
    this.runtime = new Runtime(this, capture);
    this.disguise = new Disguise(this, identity);
    this.windows = new Windows(this, size);
    this.idleWorker = new IdleWorker(this);
    commands.write = (text) => {
      if (text !== "\0") this.receiveCommand(text);
      return true;
    };
    this.listen(events);
  }

  listen(events) {
    let partial = [];
    events.on("data", (data) => {
      let start = 0;
      for (let end = data.indexOf(0); end !== -1; end = data.indexOf(0, start)) {
        const rest = data.subarray(start, end + 1);
        if (partial.length > 0) {
          partial.push(rest);
          this.receiveFrame(Buffer.concat(partial));
          partial = [];
        } else {
          this.receiveFrame(rest);
        }
        start = end + 1;
      }
      if (start < data.length) partial.push(data.subarray(start));
    });
    events.on("error", (error) => this.toDriver.emit("error", error));
    events.on("close", () => {
      this.idleWorker.close();
      pipes.delete(this);
      this.toDriver.emit("close");
    });
  }

  receiveCommand(text) {
    const name = extractMethod(text);
    const command = this.disguise.prepareCommand(name, patchScripts(name, text));
    if (this.windows.handlesCommand(name, command)) return;
    if (this.disguise.handlesCommand(name, command)) return;
    if (!this.runtime.handlesCommand(name, command)) this.write(command);
  }

  receiveFrame(frame) {
    const header = frame.toString("latin1", 0, HEADER_BYTES);
    let parsed;
    const parse = () => {
      if (parsed === undefined) parsed = JSON.parse(frame.toString("utf8", 0, frame.length - 1));
      return parsed;
    };
    const event = extractEvent(header);
    if (event) {
      this.idleWorker.observe(event, parse);
      this.disguise.observe(event, parse);
      if (!this.runtime.handlesEvent(event, parse, frame)) this.forward(frame);
    } else {
      this.receiveReply(extractReplyId(header), parse, frame);
    }
  }

  receiveReply(id, parse, frame) {
    const onReply = this.replies.get(id) ?? this.ownReplies.get(id)?.onReply;
    this.replies.delete(id);
    this.ownReplies.delete(id);
    const delay = onReply?.(parse());
    if (id > FIRST_OWN_ID) return;
    if (delay) delay.then(() => this.forward(frame));
    else this.forward(frame);
  }

  write(text) {
    this.writeRaw(`${text}\0`);
  }

  forward(frame) {
    this.toDriver.emit("data", frame);
  }

  /** Gives the driver a message the browser did not send. */
  emit(message) {
    this.forward(Buffer.from(`${JSON.stringify(message)}\0`));
  }

  /** Sends the browser a command whose reply the driver never sees. */
  send(sessionId, method, params, onReply) {
    this.lastId += 1;
    if (onReply) this.ownReplies.set(this.lastId, { sessionId, onReply });
    this.write(JSON.stringify({ id: this.lastId, method, params: params ?? {}, sessionId }));
  }

  /** Chromium leaves some commands of a closed session unanswered. */
  forgetReplies(sessionId) {
    for (const [id, own] of this.ownReplies) {
      if (own.sessionId === sessionId) this.ownReplies.delete(id);
    }
    this.windows.forget(sessionId);
  }
}

/** Marks a browser that stophwright starts. The browser itself never gets this switch. */
const MARK = "--stophwright";

function takeMark(args) {
  const at = args.indexOf(MARK);
  if (at !== -1) args.splice(at, 1);
  return at !== -1;
}

/** Changes the switches of a browser that stophwright starts, and returns what its `Pipe` needs. */
function prepare({ args = [], file }, browsers) {
  if (!takeMark(args)) return;
  const ready = { identity: hideHeadless(file, args, browsers), size: takeSize(args) };
  return args.includes("--remote-debugging-pipe") ? ready : undefined;
}

/** Puts a `Pipe` in front of every browser that stophwright starts in this process. `playwright`
 * is the folder of Playwright's package. */
function interceptLaunches(playwright) {
  const manifest = join(playwright, "browsers.json");
  const own = require(manifest).browsers.find((browser) => browser.name === "chromium");
  const browsers = own
    ? [{ name: own.name, revision: own.revision, browserVersion: own.browserVersion }]
    : [];
  delete require.cache[manifest];
  channel("child_process").subscribe(({ process: child }) => {
    const { spawn } = child;
    child.spawn = function spawnIntercepted(options) {
      const ready = prepare(options, browsers);
      const failure = spawn.call(this, options);
      if (!failure && ready) {
        const pipe = new Pipe(this.stdio[COMMANDS_FD], this.stdio[EVENTS_FD], ready);
        this.stdio[EVENTS_FD] = pipe.toDriver;
        pipes.add(pipe);
      }
      return failure;
    };
  });
}

/** Turns on console messages and page errors for every page, for good. The promise ends once the
 * driver has the messages logged so far, and with `pastErrors` the errors too. */
async function captureMessages({ pastErrors }) {
  capture.on = true;
  await Promise.all([...pipes].map(({ runtime }) => runtime.enableEverywhere({ pastErrors })));
}

module.exports = { captureMessages, interceptLaunches };
