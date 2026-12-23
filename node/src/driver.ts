import { createRequire } from "node:module";
import { dirname } from "node:path";

interface Pipe {
  captureMessages: (options: { pastErrors: boolean }) => Promise<void>;
  interceptLaunches: (playwright: string) => void;
}

interface Listeners {
  listensToPages: (request: string) => boolean;
  readsPastMessages: (request: string) => boolean;
}

/** The private parts of Playwright's client objects that this module replaces. */
interface Client {
  _connection: { onmessage: (message: object) => void };
  _updateSubscription: (event: string, enabled: boolean) => void;
}

interface Request {
  method: string;
  params?: { event?: string };
}

const require = createRequire(import.meta.url);
const { captureMessages, interceptLaunches } = require("../driver/pipe.cjs") as Pipe;
const { listensToPages, readsPastMessages } = require("../driver/listeners.cjs") as Listeners;

/** Playwright sends these events unasked, so its driver never learns that a script listens. */
const ERROR_EVENTS = ["pageerror", "weberror"];

/** Filters what Playwright's driver, which runs in this process, sends to every browser of this module. */
export function filterDriver(playwright: object): void {
  interceptLaunches(dirname(require.resolve("playwright-core/package.json")));
  watchRequests((playwright as Client)._connection);
  announceErrorListeners(playwright);
}

/** For a server's clients, whose listeners this process never sees. */
export const captureEveryMessage = (): Promise<void> => captureMessages({ pastErrors: false });

function watchRequests(connection: Client["_connection"]): void {
  const send = connection.onmessage;
  let captured: Promise<unknown> | undefined;
  connection.onmessage = (message) => {
    const { method, params } = message as Request;
    const request = JSON.stringify({ event: params?.event, method });
    const pastErrors = readsPastMessages(request);
    if (pastErrors || listensToPages(request)) {
      captured = Promise.all([captured, captureMessages({ pastErrors })]);
    }
    if (captured) captured.then(() => send(message));
    else send(message);
  };
}

function announceErrorListeners(playwright: object): void {
  const channelOwner = Object.getPrototypeOf(Object.getPrototypeOf(playwright)) as Client;
  const subscribe = channelOwner._updateSubscription;
  channelOwner._updateSubscription = function announce(this: Client, event, enabled) {
    if (enabled && ERROR_EVENTS.includes(event)) subscribe.call(this, "console", true);
    subscribe.call(this, event, enabled);
  };
}
