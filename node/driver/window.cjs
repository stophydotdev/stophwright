"use strict";

const CREATE = "Target.createTarget";
const HEADLESS = /^--headless(?:=|$)/u;
const SIZE = /^--window-size=(?<width>\d+),(?<height>\d+)$/u;
const SIZED = /^--(?:window-size=|start-maximized|start-fullscreen)/u;

/** Headless Chromium puts a window at 10,10, so one as large as the screen would stick out. */
const CORNER = { left: 0, top: 0 };
const IN_CORNER = `--window-position=${CORNER.left},${CORNER.top}`;

/**
 * Takes the window's size out of the switches of a headless browser about to start, and returns it
 * and its place for `Windows`. Chromium would give that size to every popup, whatever the page asked
 * for. A browser that opens a window by itself keeps the switch, and so does one the caller gave a
 * size too. The caller's own place comes after this one, and Chromium takes the last.
 */
function takeBounds(args) {
  const [own, ...others] = args.filter((arg) => SIZED.test(arg));
  const size = SIZE.exec(own ?? "")?.groups;
  if (!(size && args.some((arg) => HEADLESS.test(arg))) || others.length > 0) return;
  const at = args.indexOf(own);
  const opensNone = args.includes("--no-startup-window");
  args.splice(at, 1, ...(opensNone ? [] : [own, IN_CORNER]));
  if (!opensNone) return;
  const place = args.some((arg) => arg.startsWith("--window-position=")) ? {} : CORNER;
  return { ...place, width: Number(size.width), height: Number(size.height) };
}

/** Opens the windows of the script's pages at `bounds`, or as the browser does when it has none. What
 * the script asks for itself wins. */
class Windows {
  constructor(pipe, bounds) {
    this.pipe = pipe;
    this.opening = bounds;
  }

  /** A page that joins an open window as its next tab cannot have a size, so Chromium refuses it
   * at once, and is asked again without one. */
  handlesCommand(name, text) {
    if (!this.opening || name !== CREATE) return false;
    const { id, params, sessionId } = JSON.parse(text);
    this.pipe.send(sessionId, CREATE, { ...this.opening, ...params }, ({ result }) => {
      if (result) this.pipe.emit({ id, result, sessionId });
      else this.pipe.write(text);
    });
    return true;
  }
}

module.exports = { takeBounds, Windows };
