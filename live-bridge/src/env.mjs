// Loads the repository .env so one file configures the orchestrator and the bridge (process env always wins).
// No dependency: the file is a simple KEY=VALUE list, matching the convention of the Rust orchestrator.

import { readFileSync } from "node:fs";

export function loadDotEnv(path, env = process.env) {
  let content;
  try {
    content = readFileSync(path, "utf8");
  } catch {
    return false;
  }
  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#") || !line.includes("=")) continue;
    const index = line.indexOf("=");
    const key = line.slice(0, index).trim();
    const value = line.slice(index + 1).trim();
    if (!key || env[key] !== undefined) continue;
    env[key] = value;
  }
  return true;
}
