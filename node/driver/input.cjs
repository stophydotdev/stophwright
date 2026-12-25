"use strict";

const { performance } = require("node:perf_hooks");

const MOUSE = "Input.dispatchMouseEvent";
const KEY = "Input.dispatchKeyEvent";
const PRESSES = new Set(["mousePressed", "keyDown", "rawKeyDown"]);
const RELEASES = new Set(["mouseReleased", "keyUp"]);

/** A move shorter than this is a step of the caller's own path, and stays as it is. */
const JUMP_PX = 100;
const STEP_PX = 40;
/** Playwright looks for a drag at the first move only, and Chromium starts one on a link after 40
 * pixels to a side. */
const DRAG_PX = 41;
/** One step takes this long, up to twice that. */
const STEP_MS = 4;
const HOLD_MS = 40;
const LONGEST_HOLD_MS = 60;
/** How far a path bends to a side at most, as a part of its length. */
const BOW = 0.1;
/** The mouse enters a new page somewhere along its top. */
const ENTRY_PX = 600;

const between = (least, most) => least + Math.random() * (most - least);

const until = (time) => {
  const wait = time - performance.now();
  if (wait <= 0) return Promise.resolve();
  return new Promise((resolve) => {
    setTimeout(resolve, wait);
  });
};

/** The points between two places on a bent path, slow at both ends. */
function pathBetween(from, to) {
  const [across, down] = [to.x - from.x, to.y - from.y];
  const distance = Math.hypot(across, down);
  if (distance <= JUMP_PX) return [];
  const steps = Math.ceil(distance / STEP_PX);
  const bow = between(-BOW, BOW);
  return Array.from({ length: steps - 1 }, (_, index) => {
    const part = (index + 1) / steps;
    const along = (1 - Math.cos(Math.PI * part)) / 2;
    const aside = bow * Math.sin(Math.PI * part);
    return {
      x: Math.round(from.x + across * along - down * aside),
      y: Math.round(from.y + down * along + across * aside),
    };
  });
}

const startsDrag = (from, { x, y }) =>
  Math.max(Math.abs(x - from.x), Math.abs(y - from.y)) >= DRAG_PX;

/** Moves the mouse and holds keys and buttons as a hand does. Playwright's mouse jumps, and lets go
 * in the millisecond it pressed. */
class Input {
  constructor(pipe) {
    this.pipe = pipe;
    this.hands = new Map();
  }

  handlesCommand(name, text) {
    if (name !== MOUSE && name !== KEY) return false;
    const { params, sessionId } = JSON.parse(text);
    if (!this.hands.has(sessionId)) {
      const at = { x: between(0, ENTRY_PX), y: 0 };
      this.hands.set(sessionId, {
        at,
        last: Promise.resolve(),
        releases: { [KEY]: 0, [MOUSE]: 0 },
      });
    }
    const hand = this.hands.get(sessionId);
    hand.last = hand.last.then(async () => {
      if (params.type === "mouseMoved") await this.approach(hand, params, sessionId);
      if (RELEASES.has(params.type)) await until(hand.releases[name]);
      if (PRESSES.has(params.type))
        hand.releases[name] = performance.now() + between(HOLD_MS, LONGEST_HOLD_MS);
      if (this.hands.has(sessionId)) this.pipe.write(text);
    });
    return true;
  }

  async approach(hand, params, sessionId) {
    const path = pathBetween(hand.at, params);
    const start = params.buttons ? path.findIndex((point) => startsDrag(hand.at, point)) : 0;
    hand.at = { x: params.x, y: params.y };
    await this.follow(start === -1 ? [] : path.slice(start), params, sessionId);
  }

  async follow([point, ...rest], params, sessionId) {
    if (!(point && this.hands.has(sessionId))) return;
    const next = performance.now() + between(STEP_MS, STEP_MS * 2);
    this.pipe.send(sessionId, MOUSE, { ...params, ...point });
    await until(next);
    await this.follow(rest, params, sessionId);
  }

  forget(sessionId) {
    this.hands.delete(sessionId);
  }

  close() {
    this.hands.clear();
  }
}

module.exports = { Input };
