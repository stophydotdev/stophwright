import assert from "node:assert/strict";
import { createSocket } from "node:dgram";
import { once } from "node:events";
import { after, test as it } from "node:test";

import { type BrowserContext, chromium } from "stophwright";

import { folder, needsBrowser, site } from "./site.ts";

const proxy = { server: await site() };
const heard: Buffer[] = [];
const stun = createSocket("udp4", (message) => heard.push(message));
stun.bind(0, "127.0.0.1");
await once(stun, "listening");
after(() => stun.close());

async function addresses(context: BrowserContext, url: string): Promise<string[]> {
  const page = await context.newPage();
  await page.goto(url);
  return await page.evaluate(async (port) => {
    const connection = new RTCPeerConnection({ iceServers: [{ urls: `stun:127.0.0.1:${port}` }] });
    const found: string[] = [];
    const done = new Promise<void>((resolve) => {
      connection.addEventListener("icecandidate", ({ candidate }) => {
        if (candidate) found.push(candidate.candidate);
        else resolve();
      });
      setTimeout(resolve, 3000);
    });
    connection.createDataChannel("data");
    await connection.setLocalDescription();
    await done;
    return found;
  }, stun.address().port);
}

it("WebRTC never goes around a proxy", needsBrowser, async () => {
  const [proxied, plain, server, persistent] = await Promise.all([
    chromium.launch({ proxy }),
    chromium.launch(),
    chromium.launchServer({ proxy }),
    chromium.launchPersistentContext(folder(), { proxy }),
  ]);
  const remote = await chromium.connect(server.wsEndpoint());
  const contexts = await Promise.all([
    proxied.newContext(),
    plain.newContext({ proxy }),
    remote.newContext(),
  ]);
  const found = await Promise.all(
    [...contexts, persistent].map((context) => addresses(context, "http://shop.test/")),
  );
  await Promise.all([proxied.close(), plain.close(), remote.close(), persistent.close()]);
  await server.close();
  assert.deepEqual([found, heard], [[[], [], [], []], []]);
});

it("the caller can give WebRTC its own policy", needsBrowser, async () => {
  const browser = await chromium.launch({ args: ["--webrtc-ip-handling-policy=default"] });
  const found = await addresses(await browser.newContext(), proxy.server);
  await browser.close();
  assert(found.length > 0 && heard.length > 0);
});
