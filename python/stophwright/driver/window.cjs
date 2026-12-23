"use strict";

const CREATE = "Target.createTarget";
const HEADLESS = /^--headless(?:=|$)/u;
const SIZE = /^--window-size=(?<width>\d+),(?<height>\d+)$/u;
const SIZED = /^--(?:window-size=|start-maximized|start-fullscreen)/u;

/**
 * Takes the window's size out of the switches of a headless browser about to start, and returns it
 * for `Windows`. Chromium would give that size to every popup, whatever the page asked for. A browser
 * that opens a window by itself keeps the switch, and so does one the caller gave a size too.
 */
function takeSize(args) {
  const [own, ...others] = args.filter((arg) => SIZED.test(arg));
  const size = SIZE.exec(own ?? "")?.groups;
  const opensNone = args.includes("--no-startup-window") && args.some((arg) => HEADLESS.test(arg));
  if (!(size && opensNone) || others.length > 0) return;
  args.splice(args.indexOf(own), 1);
  return { width: Number(size.width), height: Number(size.height) };
}

/** Opens the windows of the script's pages at `size`, or as the browser does when it has none. */
class Windows {
  constructor(pipe, size) {
    this.pipe = pipe;
    this.opening = size;
    this.sizedContexts = new Set();
  }

  forget(sessionId) {
    if (!sessionId) this.sizedContexts.clear();
  }

  /** A page that joins an open window as its next tab cannot have a size, so Chromium refuses it
   * at once, and is asked again without one. */
  handlesCommand(name, text) {
    if (!this.opening || name !== CREATE) return false;
    const { id, params, sessionId } = JSON.parse(text);
    const key = params?.browserContextId ?? "";
    if (this.sizedContexts.has(key)) return false;
    this.pipe.send(sessionId, CREATE, { ...params, ...this.opening }, ({ result }) => {
      if (result) {
        this.sizedContexts.add(key);
        this.pipe.emit({ id, result, sessionId });
      } else {
        this.pipe.write(text);
      }
    });
    return true;
  }
}

module.exports = { takeSize, Windows };
