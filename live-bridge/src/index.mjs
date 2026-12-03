#!/usr/bin/env node
// Valentina live bridge: connects TikTok LIVE and Twitch chat to the orchestrator.
//
//   npm --prefix live-bridge start          # starts the configured sources
//   npm --prefix live-bridge run selftest   # posts synthetic events and exits
//
// Configuration lives in the environment; see live-bridge/README.md.

import { loadDotEnv } from "./env.mjs";
import { loadConfig, hasSource } from "./config.mjs";
import { Publisher } from "./publish.mjs";
import { startTikTok, TIKTOK_PLATFORM } from "./tiktok.mjs";
import { startTwitch, TWITCH_PLATFORM } from "./twitch.mjs";
import { startStdin } from "./stdin.mjs";

const stamp = () => new Date().toISOString().slice(11, 19);
const log = (...args) => console.log(stamp(), ...args);
const SELFTEST = process.argv.slice(2).includes("--selftest");

// The repository .env configures both processes; exporting the variables still overrides it.
loadDotEnv(new URL("../../.env", import.meta.url).pathname);

const config = loadConfig();
const publisher = new Publisher({
  url: config.orchestratorUrl,
  token: config.token,
  batchMs: config.batchMs,
  heartbeatMs: config.heartbeatMs,
  log: (...args) => log(...args),
});

async function selftest() {
  log("selftest against " + config.orchestratorUrl);
  publisher.push("selftest", { kind: "viewers", count: 3 });
  publisher.push("selftest", {
    kind: "comment",
    user: "Prueba",
    text: "Hola Valentina, ¿me muestras el kardex?",
  });
  publisher.push("selftest", { kind: "gift", user: "Prueba", gift: "Rosa", count: 2 });
  publisher.push("selftest", { kind: "follow", user: "Prueba2" });
  const result = await publisher.close();
  log("selftest result " + JSON.stringify(result));
  process.exit(result.failed > 0 ? 1 : 0);
}

if (SELFTEST) {
  await selftest();
} else if (!hasSource(config)) {
  console.error("No live source configured. Set LIVE_TIKTOK_USER, LIVE_TWITCH_CHANNEL or LIVE_STDIN=1.");
  console.error("See live-bridge/README.md for the full list of variables.");
  process.exit(2);
} else {
  const adapters = [];
  for (const platform of [
    ...config.tiktok.map(() => TIKTOK_PLATFORM),
    ...config.twitch.map(() => TWITCH_PLATFORM),
    ...(config.stdin ? [config.stdinPlatform] : []),
  ]) {
    publisher.register(platform);
  }
  for (const username of config.tiktok) {
    adapters.push(
      startTikTok({
        username,
        signApiKey: config.tiktokSignApiKey,
        emit: (event) => publisher.push(TIKTOK_PLATFORM, event),
        log,
      }),
    );
  }
  for (const channel of config.twitch) {
    adapters.push(
      startTwitch({
        channel,
        emit: (event) => publisher.push(TWITCH_PLATFORM, event),
        log,
      }),
    );
  }
  if (config.stdin) {
    adapters.push(
      startStdin({
        platform: config.stdinPlatform,
        emit: (event) => publisher.push(config.stdinPlatform, event),
        log,
      }),
    );
  }

  log(
    "bridge running: tiktok=[" +
      config.tiktok.join(",") +
      "] twitch=[" +
      config.twitch.join(",") +
      "] stdin=" +
      config.stdin +
      " -> " +
      config.orchestratorUrl,
  );

  // The orchestrator owns this process; if it disappears (crash, kill -9) the bridge must not stay orphaned.
  const watchdog = setInterval(() => {
    if (Date.now() - publisher.lastSuccessMs > 120_000) {
      log("orchestrator unreachable for 2 minutes; exiting");
      void shutdown("watchdog");
    }
  }, 30_000);

  let stopping = false;
  const shutdown = async (signal) => {
    clearInterval(watchdog);
    if (stopping) return;
    stopping = true;
    log("received " + signal + "; stopping connectors");
    for (const adapter of adapters) adapter.stop();
    const result = await publisher.close();
    log("stopped " + JSON.stringify(result));
    process.exit(0);
  };
  process.on("SIGINT", () => void shutdown("SIGINT"));
  process.on("SIGTERM", () => void shutdown("SIGTERM"));
}
