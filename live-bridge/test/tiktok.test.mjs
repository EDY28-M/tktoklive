import assert from "node:assert/strict";
import { test } from "node:test";
import { mapChat, mapGift, mapLike, mapMember, mapRoomUser, mapSocial } from "../src/tiktok.mjs";

test("maps a chat comment with the unique id as the author", () => {
  assert.deepEqual(mapChat({ user: { uniqueId: "rosa", nickname: "Rosa" }, comment: "¿cuánto cuesta?" }), {
    kind: "comment",
    user: "rosa",
    text: "¿cuánto cuesta?",
  });
  assert.equal(mapChat({ user: { uniqueId: "rosa" }, comment: "   " }), null);
  assert.equal(mapChat({ user: {}, comment: "hola" }), null);
});

test("gift streaks are sent once, with the final repeat count", () => {
  const streak = { user: { uniqueId: "luis" }, giftDetails: { giftType: 1, giftName: "Rosa" }, repeatCount: 2, repeatEnd: false };
  assert.equal(mapGift(streak), null, "an in-progress streak is not a second gift");
  assert.deepEqual(mapGift({ ...streak, repeatCount: 5, repeatEnd: true }), {
    kind: "gift",
    user: "luis",
    gift: "Rosa",
    count: 5,
  });
  assert.deepEqual(mapGift({ user: { uniqueId: "ana" }, giftDetails: { giftType: 2, giftName: "Galaxy" } }), {
    kind: "gift",
    user: "ana",
    gift: "Galaxy",
    count: 1,
  });
});

test("maps likes, viewers, members and social actions", () => {
  assert.deepEqual(mapLike({ user: { uniqueId: "rosa" }, likeCount: 7 }), { kind: "like", user: "rosa", count: 7 });
  assert.equal(mapLike({ likeCount: 0 }), null);
  assert.deepEqual(mapRoomUser({ viewerCount: 0 }), { kind: "viewers", count: 0 });
  assert.equal(mapRoomUser({}), null);
  assert.deepEqual(mapMember({ user: { uniqueId: "nuevo" } }), { kind: "join", user: "nuevo" });
  assert.deepEqual(mapSocial({ user: { uniqueId: "rosa" }, action: 3 }), { kind: "share", user: "rosa", count: 1 });
  assert.deepEqual(mapSocial({ user: { uniqueId: "rosa" }, action: 1 }), { kind: "follow", user: "rosa" });
});
