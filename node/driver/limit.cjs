"use strict";

const LIMIT_MS = 1000;

/** Resolves with `work`, or without it where a stuck page holds that up. */
function atMost(work, limitMs = LIMIT_MS) {
  const limit = new Promise((resolve) => {
    setTimeout(resolve, limitMs).unref();
  });
  return Promise.race([work, limit]);
}

module.exports = { atMost };
