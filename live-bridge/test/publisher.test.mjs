import assert from "node:assert/strict";
import { test } from "node:test";
import { Publisher } from "../src/publish.mjs";

const okResponse = () => ({ ok: true, json: async () => ({ ok: true }), text: async () => "" });
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

test("groups events by platform, batches them and sends the configured token", async () => {
  const calls = [];
  const publisher = new Publisher({
    url: "http://127.0.0.1:7878",
    token: "secret",
    batchMs: 5,
    fetchImpl: async (url, options) => {
      calls.push({ url, options });
      return okResponse();
    },
  });
  publisher.push("tiktok", { kind: "comment", user: "a", text: "hola" });
  publisher.push("tiktok", { kind: "viewers", count: 3 });
  publisher.push("twitch", { kind: "comment", user: "b", text: "hi" });
  const result = await publisher.close();
  assert.equal(calls.length, 2);
  assert.ok(calls.every((call) => call.url === "http://127.0.0.1:7878/api/live/events"));
  const tiktok = calls.find((call) => JSON.parse(call.options.body).platform === "tiktok");
  assert.equal(tiktok.options.headers["Content-Type"], "application/json");
  assert.equal(tiktok.options.headers["X-Valentina-Token"], "secret");
  assert.equal(JSON.parse(tiktok.options.body).events.length, 2);
  assert.equal(result.sent, 3);
  assert.equal(result.failed, 0);
});

test("retries a failed batch with backoff and keeps the events", async () => {
  let attempts = 0;
  const calls = [];
  const publisher = new Publisher({
    url: "http://127.0.0.1:7878",
    batchMs: 5,
    retryDelaysMs: [5],
    fetchImpl: async (url, options) => {
      attempts += 1;
      calls.push(JSON.parse(options.body));
      if (attempts === 1) throw new Error("connection refused");
      return okResponse();
    },
  });
  publisher.push("tiktok", { kind: "comment", user: "a", text: "hola" });
  await sleep(80);
  assert.equal(attempts, 2, "the failed batch is retried");
  assert.equal(calls[1].events.length, 1, "the event survived the retry");
  const result = await publisher.close();
  assert.equal(result.sent, 1);
  assert.equal(publisher.pendingSize(), 0);
});

test("does not post empty batches", async () => {
  let calls = 0;
  const publisher = new Publisher({
    url: "http://127.0.0.1:7878",
    fetchImpl: async () => {
      calls += 1;
      return okResponse();
    },
  });
  await publisher.close();
  assert.equal(calls, 0);
});

test("registers a platform and keeps it marked as connected without events", async () => {
  const bodies = [];
  const publisher = new Publisher({
    url: "http://127.0.0.1:7878",
    heartbeatMs: 10,
    batchMs: 5,
    fetchImpl: async (url, options) => {
      bodies.push(JSON.parse(options.body));
      return okResponse();
    },
  });
  publisher.register("twitch");
  await sleep(40);
  const result = await publisher.close();
  assert.ok(bodies.length >= 2, "an immediate heartbeat and at least one interval heartbeat");
  assert.ok(bodies.every((body) => body.platform === "twitch" && body.events.length === 0));
  assert.equal(result.failed, 0);
});
