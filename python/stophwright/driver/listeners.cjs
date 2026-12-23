"use strict";

const LISTENS =
  /"event":\s*"console"|"method":\s*"(?:tracingStart|startJSCoverage|startCSSCoverage)"/u;
const READS_PAST = /"method":\s*"(?:consoleMessages|pageErrors)"/u;

const listensToPages = (request) => LISTENS.test(request);
const readsPastMessages = (request) => READS_PAST.test(request);

module.exports = { listensToPages, readsPastMessages };
