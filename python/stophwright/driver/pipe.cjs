"use strict";

const { channel } = require("node:diagnostics_channel");
const { EventEmitter } = require("node:events");
const { join } = require("node:path");

const { Disguise, hideHeadless } = require("./disguise.cjs");
const { Input } = require("./input.cjs");
const { Runtime } = require("./runtime.cjs");
const { patchScripts } = require("./scripts.cjs");
const { takeOpening, Windows } = require("./window.cjs");

const COMMANDS_FD = 3;
const EVENTS_FD = 4;
const HEADER_BYTES = 64;
const COMMAND_NAME = /"method":"(?<name>[\w.]+)"/u;
const EVENT_NAME = /^\{"method":"(?<name>[\w.]+)"/u;
const REPLY_ID = /^\{"id":(?<id>\d+)/u;
const FIRST_OWN_ID = 2_000_000_000;

const pipes = new Set();
const capture = { on: false };

/** The DevTools pipe between Playwright's driver and one browser. What it does not know, it
 * passes on unchanged. */
class Pipe {
  constructor(commands, events, { identity, input, opening }) {
    this.lastId = FIRST_OWN_ID;
    this.replies = new Map();
    this.ownReplies = new Map();
    this.writeRaw = commands.write.bind(commands);
    this.toDriver = new EventEmitter();
    Object.defineProperty(this.toDriver, "readable", { get: () => events.readable });
    this.toDriver.resume = () => events.resume();
    this.runtime = new Runtime(this, capture);
    this.disguise = new Disguise(this, identity);
    this.windows = new Windows(this, opening);
    this.input = input === FAST ? undefined : new Input(this);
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
        this.receiveFrame(partial.length > 0 ? Buffer.concat([...partial, rest]) : rest);
        partial = [];
        start = end + 1;
      }
      if (start < data.length) partial.push(data.subarray(start));
    });
    events.on("error", (error) => this.toDriver.emit("error", error));
    events.on("close", () => {
      this.input?.close();
      pipes.delete(this);
      this.toDriver.emit("close");
    });
  }

  receiveCommand(text) {
    const name = COMMAND_NAME.exec(text)?.groups.name;
    const command = this.disguise.fill(name, patchScripts(name, text));
    this.disguise.remember(name, command);
    if (this.windows.handlesCommand(name, command)) return;
    if (this.input?.handlesCommand(name, command)) return;
    if (this.disguise.handlesCommand(name, command)) return;
    if (!this.runtime.handlesCommand(name, command)) this.write(command);
  }

  receiveFrame(frame) {
    const header = frame.toString("latin1", 0, HEADER_BYTES);
    const parse = () => JSON.parse(frame.toString("utf8", 0, frame.length - 1));
    const event = EVENT_NAME.exec(header)?.groups.name;
    if (event) {
      this.disguise.observe(event, parse);
      if (!this.runtime.handlesEvent(event, parse, frame)) this.forward(frame);
    } else {
      this.receiveReply(Number(REPLY_ID.exec(header)?.groups.id), parse, frame);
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
    this.input?.forget(sessionId);
    for (const [id, own] of this.ownReplies) {
      if (own.sessionId === sessionId) this.ownReplies.delete(id);
    }
  }
}

/** Marks a browser that stophwright starts, and says how its input acts. The browser itself never
 * gets this switch. */
const MARK = /^--stophwright=(?<input>\w+)$/u;
const FAST = "fast";

function takeMark(args) {
  const at = args.findIndex((arg) => MARK.test(arg));
  return at === -1 ? undefined : MARK.exec(args.splice(at, 1)[0]).groups;
}

/** Changes the switches of a browser that stophwright starts, and returns what its `Pipe` needs. */
function prepare({ args = [], file }, browsers) {
  const mark = takeMark(args);
  if (!mark) return;
  const identity = hideHeadless(file, args, browsers);
  const ready = { ...mark, identity, opening: takeOpening(args) };
  return args.includes("--remote-debugging-pipe") ? ready : undefined;
}

/** Puts a `Pipe` in front of every browser that stophwright starts in this process. `playwright`
 * is the folder of Playwright's package. */
function interceptLaunches(playwright) {
  const { browsers } = require(join(playwright, "browsers.json"));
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
