import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { test } from "node:test";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { loadDotEnv } from "../src/env.mjs";

test("loads the repository .env without overriding exported variables", () => {
  const directory = mkdtempSync(join(tmpdir(), "valentina-env-"));
  const path = join(directory, ".env");
  writeFileSync(path, "# comment\nLIVE_TWITCH_CHANNEL=mi_canal\nLIVE_TIKTOK_USER=rosa\n");
  const env = { LIVE_TIKTOK_USER: "exportado" };
  assert.equal(loadDotEnv(path, env), true);
  assert.equal(env.LIVE_TWITCH_CHANNEL, "mi_canal");
  assert.equal(env.LIVE_TIKTOK_USER, "exportado");
  assert.equal(loadDotEnv(join(directory, "missing.env"), env), false);
});
