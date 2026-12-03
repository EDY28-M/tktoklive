import assert from "node:assert/strict";
import { test } from "node:test";
import { TWITCH_IRC_URL, parsePrivmsg, parseTags, startTwitch } from "../src/twitch.mjs";

test("parses Twitch IRC tags and unescapes them", () => {
  assert.deepEqual(parseTags("display-name=Rosa\\sPaz;color=#FF0000;id=abc"), {
    "display-name": "Rosa Paz",
    color: "#FF0000",
    id: "abc",
  });
  assert.deepEqual(parseTags(""), {});
});

test("maps a PRIVMSG to a viewer comment, with or without tags", () => {
  assert.deepEqual(
    parsePrivmsg("@display-name=Rosa\\sPaz;user-id=1 :rosa!rosa@rosa.tmi.twitch.tv PRIVMSG #valentina :Hola Valentina"),
    { kind: "comment", user: "Rosa Paz", text: "Hola Valentina" },
  );
  assert.deepEqual(parsePrivmsg(":rosa!rosa@rosa.tmi.twitch.tv PRIVMSG #valentina :¿precio?"), {
    kind: "comment",
    user: "rosa",
    text: "¿precio?",
  });
  assert.equal(parsePrivmsg(":tmi.twitch.tv 001 justinfan1 :Welcome"), null);
});

class FakeSocket extends EventTarget {
  constructor(url) {
    super();
    this.url = url;
    this.sent = [];
    this.closed = false;
  }

  send(message) {
    this.sent.push(message);
  }

  close() {
    this.closed = true;
    this.dispatchEvent(new Event("close"));
  }
}

test("joins the channel anonymously, answers PING and forwards comments until stop()", () => {
  const sockets = [];
  const events = [];
  const logs = [];
  const adapter = startTwitch({
    channel: "#Valentina",
    emit: (event) => events.push(event),
    log: (...args) => logs.push(args.join(" ")),
    reconnectMs: 5,
    WebSocketImpl: class extends FakeSocket {
      constructor(url) {
        super(url);
        sockets.push(this);
      }
    },
  });
  const socket = sockets[0];
  assert.equal(socket.url, TWITCH_IRC_URL);
  socket.dispatchEvent(new Event("open"));
  assert.ok(socket.sent.some((line) => line.startsWith("NICK justinfan")));
  assert.ok(socket.sent.includes("JOIN #valentina\r\n"), "the channel is normalized and lower-cased");

  socket.dispatchEvent(new MessageEvent("message", { data: "PING :tmi.twitch.tv\r\n" }));
  assert.ok(socket.sent.includes("PONG :tmi.twitch.tv\r\n"));

  socket.dispatchEvent(
    new MessageEvent("message", {
      data: "@display-name=Rosa :rosa!rosa@rosa.tmi.twitch.tv PRIVMSG #valentina :Hola\r\n",
    }),
  );
  assert.deepEqual(events, [{ kind: "comment", user: "Rosa", text: "Hola" }]);

  adapter.stop();
  assert.equal(socket.closed, true);
});
