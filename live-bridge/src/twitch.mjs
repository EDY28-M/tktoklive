// Twitch chat through the public IRC-over-WebSocket gateway. Anonymous reads (justinfan nick) need no credentials,
// so this adapter has no dependency and no login to configure. Reconnects when Twitch closes the socket.

export const TWITCH_PLATFORM = "twitch";
export const TWITCH_IRC_URL = "wss://irc-ws.chat.twitch.tv:443";

/** Twitch IRC tag values escape spaces and separators with backslash sequences. */
export function parseTags(raw) {
  const tags = {};
  if (!raw) return tags;
  for (const entry of raw.split(";")) {
    const index = entry.indexOf("=");
    if (index < 0) continue;
    tags[entry.slice(0, index)] = entry
      .slice(index + 1)
      .replace(/\\s/g, " ")
      .replace(/\\:/g, ";")
      .replace(/\\\\/g, "\\")
      .replace(/\\r/g, "\r")
      .replace(/\\n/g, "\n");
  }
  return tags;
}

export function parsePrivmsg(line) {
  const match = line.match(/^(?:@([^ ]+) )?(?::([^ ]+) )?PRIVMSG [^ ]+ :(.*)$/);
  if (!match) return null;
  const tags = parseTags(match[1]);
  const user = tags["display-name"] || (match[2] ? match[2].split("!")[0] : "");
  const text = match[3].trim();
  if (!user || !text) return null;
  return { kind: "comment", user, text };
}

/**
 * Joins one Twitch channel anonymously and forwards comments. Returns a handle with stop().
 * WebSocketImpl is injectable so the parsing and reconnect logic can be tested without the network.
 */
export function startTwitch({ channel, emit, log = console.log, reconnectMs = 5_000, WebSocketImpl = globalThis.WebSocket }) {
  if (typeof WebSocketImpl !== "function") throw new Error("this Node.js version has no WebSocket implementation");
  let stopped = false;
  let socket = null;
  let retryTimer = null;
  let buffer = "";
  const name = channel.trim().replace(/^#/, "").toLowerCase();

  const handleLine = (line) => {
    if (line.startsWith("PING ")) {
      try {
        socket?.send("PONG " + line.slice(5) + "\r\n");
      } catch {
        // the close handler reconnects
      }
      return;
    }
    if (/ 001 /.test(line)) {
      log("[" + TWITCH_PLATFORM + "] joined #" + name);
      return;
    }
    const event = parsePrivmsg(line);
    if (event) emit(event);
  };

  const schedule = () => {
    if (stopped || retryTimer) return;
    retryTimer = setTimeout(() => {
      retryTimer = null;
      connect();
    }, reconnectMs);
  };

  const connect = () => {
    if (stopped) return;
    const ws = new WebSocketImpl(TWITCH_IRC_URL);
    socket = ws;
    ws.addEventListener("open", () => {
      ws.send("CAP REQ :twitch.tv/tags twitch.tv/commands\r\n");
      ws.send("PASS SCHMOOPIIE\r\n");
      ws.send("NICK justinfan" + (10_000 + Math.floor(Math.random() * 89_999)) + "\r\n");
      ws.send("JOIN #" + name + "\r\n");
    });
    ws.addEventListener("message", (event) => {
      buffer += String(event.data ?? "");
      const lines = buffer.split("\r\n");
      buffer = lines.pop() ?? "";
      for (const line of lines) handleLine(line);
    });
    ws.addEventListener("error", () => {
      log("[" + TWITCH_PLATFORM + "] socket error on #" + name);
    });
    ws.addEventListener("close", () => {
      socket = null;
      if (stopped) return;
      log("[" + TWITCH_PLATFORM + "] disconnected from #" + name + "; reconnecting");
      schedule();
    });
  };

  connect();
  return {
    stop() {
      stopped = true;
      if (retryTimer) clearTimeout(retryTimer);
      retryTimer = null;
      try {
        socket?.close();
      } catch {
        // already closed
      }
      socket = null;
    },
  };
}
