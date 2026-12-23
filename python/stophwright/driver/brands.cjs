"use strict";

const SIGNS = [" ", "(", ":", "-", ".", "/", ")", ";", "=", "?", "_"];
const ODD_VERSIONS = ["8", "99", "24"];
const ORDERS = { 2: ["01", "10"], 3: ["012", "021", "102", "120", "201", "210"] };

const turn = (list, seed) => list[seed % list.length];

/** Chromium's own rule for the made-up brand it lists beside the real ones, and their order. */
function brandList(brand, major, version) {
  const seed = Number(major);
  const oddVersion = turn(ODD_VERSIONS, seed);
  const names = [
    {
      brand: `Not${turn(SIGNS, seed)}A${turn(SIGNS, seed + 1)}Brand`,
      version: version === major ? oddVersion : `${oddVersion}.0.0.0`,
    },
    { brand: "Chromium", version },
    ...(brand === "Chromium" ? [] : [{ brand, version }]),
  ];
  const order = turn(ORDERS[names.length], seed);
  const placed = [];
  for (const [index, name] of names.entries()) placed[Number(order[index])] = name;
  return placed;
}

module.exports = { brandList };
