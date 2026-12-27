"use strict";

const CAPTURE = "Page.captureScreenshot";

/** Has Chromium pack a PNG for speed, which takes a fraction of the time and makes a larger file with
 * the same pixels. A caller's own choice wins. JPEG and WebP stay as they are. */
function packFast(name, text) {
  if (name !== CAPTURE) return text;
  const command = JSON.parse(text);
  const { format = "png" } = command.params ?? {};
  if (format !== "png") return text;
  command.params = { optimizeForSpeed: true, ...command.params };
  return JSON.stringify(command);
}

module.exports = { packFast };
