"use strict";

const CREATE = "Target.createTarget";
const HEADLESS = /^--headless(?:=|$)/u;
const SIZE = /^--window-size=(?<width>\d+),(?<height>\d+)$/u;
const SIZED = /^--(?:window-size=|start-maximized|start-fullscreen)/u;

/**
 * Returns how `Windows` opens the pages of a browser about to start. Headless, each gets a window of
 * its own: Chromium draws the tabs behind another about once a second, and a click waits for that.
 *
 * It takes the window's size out of the switches, as Chromium would give that size to every popup,
 * whatever the page asked for. A browser that opens a window by itself keeps the switch, and so does
 * one the caller gave a size too.
 */
function takeOpening(args) {
  if (!args.some((arg) => HEADLESS.test(arg))) return;
  const newWindow = true;
  const [own, ...others] = args.filter((arg) => SIZED.test(arg));
  const size = SIZE.exec(own ?? "")?.groups;
  const opensNone = args.includes("--no-startup-window");
  if (!(size && opensNone) || others.length > 0) return { newWindow };
  args.splice(args.indexOf(own), 1);
  return { newWindow, width: Number(size.width), height: Number(size.height) };
}

/** Opens the script's pages as `opening` says, or as the browser does when it is undefined. */
class Windows {
  constructor(pipe, opening) {
    this.pipe = pipe;
    this.opening = opening;
  }

  /** The script's own choices win. A page it wants as a tab of an open window cannot have a size, so
   * Chromium refuses it at once, and is asked again without one. */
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

module.exports = { takeOpening, Windows };
