"use strict";

const LIMIT_MS = 1000;

/** Resolves with `work`, or without it where a stuck page holds that up. */
function atMost(work) {
  const limit = new Promise((resolve) => {
    setTimeout(resolve, LIMIT_MS).unref();
  });
  return Promise.race([work, limit]);
}

module.exports = { atMost };
