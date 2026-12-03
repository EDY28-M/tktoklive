// Generic connector: reads one JSON event per line from stdin. This is the escape hatch for platforms the bridge does
// not implement (a custom RTMP platform, a Discord relay, a script around another library). The line format is the
// same normalized event the orchestrator validates, without the platform wrapper.

import { createInterface } from "node:readline";

export function startStdin({ platform = "custom", emit, log = console.log, input = process.stdin }) {
  const reader = createInterface({ input });
  reader.on("line", (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    try {
      const event = JSON.parse(trimmed);
      if (!event || typeof event !== "object" || Array.isArray(event) || typeof event.kind !== "string") {
        log("[stdin] ignoring a line without an event kind");
        return;
      }
      emit(event);
    } catch {
      log("[stdin] ignoring a non-JSON line");
    }
  });
  return {
    stop() {
      reader.close();
    },
  };
}
