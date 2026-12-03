// TikTok LIVE connector. The community package reads TikTok's webcast socket directly; this adapter only maps its
// events to the normalized contract and handles reconnects. The package is a normal dependency, but it is imported
// dynamically so the bridge can run Twitch-only without loading the TikTok protocol stack.

export const TIKTOK_PLATFORM = "tiktok";
const RECONNECT_MS = 20_000;

const describeError = (error) => {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
};


export function mapChat(data) {
  const user = data?.user?.uniqueId || data?.user?.nickname;
  const text = data?.comment;
  if (typeof user !== "string" || !user || typeof text !== "string" || !text.trim()) return null;
  return { kind: "comment", user, text };
}

/** Streakable gifts (giftType 1) are delivered twice; only the final repeatEnd event carries the total count. */
export function mapGift(data) {
  if (data?.giftDetails?.giftType === 1 && data?.repeatEnd === false) return null;
  const user = data?.user?.uniqueId;
  if (typeof user !== "string" || !user) return null;
  const count = Number(data?.repeatCount);
  return {
    kind: "gift",
    user,
    gift: String(data?.giftDetails?.giftName || ""),
    count: Number.isFinite(count) && count > 0 ? Math.floor(count) : 1,
  };
}

export function mapLike(data) {
  const count = Number(data?.likeCount);
  if (!Number.isFinite(count) || count <= 0) return null;
  const user = data?.user?.uniqueId;
  return { kind: "like", user: typeof user === "string" ? user : "", count: Math.floor(count) };
}

export function mapRoomUser(data) {
  const count = Number(data?.viewerCount);
  if (!Number.isFinite(count) || count < 0) return null;
  return { kind: "viewers", count: Math.floor(count) };
}

export function mapMember(data) {
  const user = data?.user?.uniqueId || data?.user?.nickname;
  return typeof user === "string" && user ? { kind: "join", user } : null;
}

/** TikTok social actions: 1 = follow, 3 = share (the package also emits dedicated follow/share events). */
export function mapSocial(data) {
  const user = data?.user?.uniqueId;
  if (typeof user !== "string" || !user) return null;
  return data?.action === 3
    ? { kind: "share", user, count: 1 }
    : { kind: "follow", user };
}

/**
 * Starts one TikTok connector with reconnect. Returns a handle with stop().
 * The package is loaded lazily: installing the bridge does not load the TikTok stack unless a username is configured.
 */
export function startTikTok({ username, signApiKey = "", emit, log = console.log, reconnectMs = RECONNECT_MS }) {
  let stopped = false;
  let connection = null;
  let retryTimer = null;
  let connecting = false;

  const retry = (reason) => {
    if (stopped || retryTimer) return;
    log("[" + TIKTOK_PLATFORM + "] " + reason + "; retrying @" + username + " in " + Math.round(reconnectMs / 1000) + "s");
    retryTimer = setTimeout(() => {
      retryTimer = null;
      void connect();
    }, reconnectMs);
  };

  const connect = async () => {
    if (stopped || connecting) return;
    connecting = true;
    try {
      const { TikTokLiveConnection, WebcastEvent, ControlEvent } = await import("tiktok-live-connector");
      const options = { processInitialData: false, enableExtendedGiftInfo: true };
      if (signApiKey) options.signApiKey = signApiKey;
      connection = new TikTokLiveConnection(username, options);
      for (const [event, mapper] of [
        [WebcastEvent.CHAT, mapChat],
        [WebcastEvent.GIFT, mapGift],
        [WebcastEvent.LIKE, mapLike],
        [WebcastEvent.ROOM_USER, mapRoomUser],
        [WebcastEvent.MEMBER, mapMember],
        [WebcastEvent.SOCIAL, mapSocial],
        [WebcastEvent.FOLLOW, mapSocial],
        [WebcastEvent.SHARE, mapSocial],
      ]) {
        connection.on(event, (data) => {
          const mapped = mapper(data);
          if (mapped) emit(mapped);
        });
      }
      connection.on(ControlEvent.DISCONNECTED, (info) => {
        connection = null;
        retry("disconnected (code " + info?.code + ")");
      });
      connection.on(WebcastEvent.STREAM_END, () => {
        connection = null;
        retry("the TikTok LIVE ended");
      });
      connection.on(ControlEvent.ERROR, (error) => {
        log("[" + TIKTOK_PLATFORM + "] error: " + describeError(error));
      });
      await connection.connect();
      log("[" + TIKTOK_PLATFORM + "] connected to @" + username);
    } catch (error) {
      connection = null;
      retry("connect failed: " + describeError(error));
    } finally {
      connecting = false;
    }
  };

  void connect();
  return {
    stop() {
      stopped = true;
      if (retryTimer) clearTimeout(retryTimer);
      retryTimer = null;
      try {
        connection?.disconnect?.();
      } catch {
        // already closed
      }
      connection = null;
    },
  };
}
