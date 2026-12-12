"""Offline stand-ins for a CPPS, for testing glacier on seaweed without any real server.

- HTTP on 127.0.0.1:39080: the vanilla media folder (read-only), with servers.xml pointing the
  client at the fake game server below, and empty answers for the web services it pings.
- WebSocket bridges to that game server on 127.0.0.1:39011 (login) and 39012 (world), as a
  CPPS's socket proxies for web clients (Ruffle's `socketProxy`, glacier's web page): each
  binary message carries bytes of the stream, both ways.
- XMLSocket game server on 127.0.0.1:39001 (login) and 39002 (world): answers the policy file
  request and the sys handshake (verChk, rndK) like Houdini, and logs every packet. A login is
  answered with an error packet (no accounts here), or with FAKE_CP_ACCEPT=1 with a guess at
  Houdini's answers up to joining Town. FAKE_CP_CROWD=N puts N other penguins in every room
  joined, each walking somewhere new every few seconds (for measuring a busy room).
  FAKE_CP_SNOWBALLS=N makes N of that crowd snowball spammers: they stand still (the client
  ignores throws from a walking penguin) and each throws FAKE_CP_SPAM_RATE snowballs a second
  (default 1: Houdini lets a player throw once a second) at random points of the room (needs
  FAKE_CP_CROWD). What the client shows is capped, as in Flash: a room has 10 snowballs
  (SnowballManager.maxSnowballs; each throw takes the next of them, the oldest), and a ball is
  hidden for its first 20 updates (the throw's wind-up, 0.83 s at 24 fps) before it flies for
  distance / 15 updates. So all the spammers together show every ball in flight up to about 5
  throws a second, some of them up to 12, and none above that: higher rates still cost the
  client each throw's work (a stress test) but show no snowballs.
  FAKE_CP_BASE=N moves all of it to N+80, N+1, N+2, N+11 and N+12 (default 39000), so that
  two can run at once. FAKE_CP_HTTP_SLOW=SECONDS answers one HTTP request at a time, each after that long (a
  single-threaded media server such as the local CPPS's). FAKE_CP_HTTP_RTT=SECONDS answers all
  at once but each after that long (a server far away). FAKE_CP_CACHE=1 answers media files as
  Club Penguin Zero does: Cache-Control max-age=300, an ETag and Last-Modified, 304 to a request
  whose If-None-Match (or If-Modified-Since) still holds, over kept-alive HTTP/1.1.
  FAKE_CP_CHANGE=PATH=OTHER serves the file at OTHER (a path in MEDIA_DIR) for requests of PATH,
  as if the server had updated PATH (another ETag, another body).

Usage: python3 -I fake_cp.py MEDIA_DIR LOG_FILE
"""
import base64
import hashlib
import http.server
import mimetypes
import os
import random
import socketserver
import sys
import threading
import time

MEDIA = os.path.abspath(sys.argv[1])
LOG = open(sys.argv[2], "a", buffering=1)


def log(*parts):
    LOG.write(time.strftime("%H:%M:%S ") + " ".join(str(p) for p in parts) + "\n")


BASE = int(os.environ.get("FAKE_CP_BASE", "39000"))
SERVERS_XML = f"""<?xml version="1.0" encoding="UTF-8"?>
<servers>
   <environment name="live">
      <login address="127.0.0.1" port="{BASE + 1}" />
      <redemption address="127.0.0.1" port="{BASE + 3}" />
      <language locale="en">
         <server id="3100" name="Offline" safe="false" address="127.0.0.1" port="{BASE + 2}" />
      </language>
   </environment>
</servers>
""".encode()

EMPTY = ()
HTTP_SLOW = float(os.environ.get("FAKE_CP_HTTP_SLOW", "0"))
HTTP_RTT = float(os.environ.get("FAKE_CP_HTTP_RTT", "0"))
CACHE = os.environ.get("FAKE_CP_CACHE") == "1"
CHANGE = dict(pair.split("=", 1) for pair in os.environ.get("FAKE_CP_CHANGE", "").split(",") if "=" in pair)
# The play page's own files (Friends configuration, the services list), next to the media.
PLAY = os.path.join(os.path.dirname(MEDIA), "play")


class Media(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1" if CACHE else "HTTP/1.0"
    extra = ()

    def __init__(self, *a, **k):
        super().__init__(*a, directory=MEDIA, **k)

    def log_message(self, fmt, *args):
        log("http", self.command, self.path, fmt % args)

    def end_headers(self):
        for name, value in self.extra:
            self.send_header(name, value)
        self.extra = ()
        # Every answer may be read by other sites' pages (glacier's web page on its own port).
        self.send_header("Access-Control-Allow-Origin", "*")
        super().end_headers()

    def answer(self, body, kind="text/xml"):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def do_GET(self):
        if HTTP_SLOW or HTTP_RTT:
            time.sleep(HTTP_SLOW or HTTP_RTT)
        path = self.path.split("?")[0]
        if path.endswith("/servers.xml"):
            return self.answer(SERVERS_XML)
        if path.startswith(EMPTY):
            return self.answer(b"", "text/plain")
        if path.startswith("/datatech/"):
            return self.answer(b'{"status":200,"payload":{"data":{}}}', "application/json")
        if path == "/services" or path.startswith(("/content/", "/en/", "/mobile/")):
            target = os.path.join(PLAY, *[p for p in path.strip("/").split("/") if p not in ("", "..")])
            if os.path.isfile(target):
                # The mobile UI's catalogue configs and pictures (the clothing catalogue).
                kind = "application/json"
                if path.startswith("/mobile/") and not path.endswith(".json"):
                    kind = mimetypes.guess_type(path)[0] or "application/octet-stream"
                with open(target, "rb") as f:
                    return self.answer(f.read(), kind)
        if CACHE:
            for old, new in CHANGE.items():
                if path.endswith("/" + old.strip("/")):
                    self.path = path[: -len(old.strip("/"))] + new.strip("/")
            target = self.translate_path(self.path)
            if os.path.isfile(target):
                st = os.stat(target)
                etag = '"%x-%x"' % (st.st_mtime_ns, st.st_size)
                if self.headers.get("If-None-Match") == etag:
                    self.send_response(304)
                    self.send_header("ETag", etag)
                    self.send_header("Cache-Control", "max-age=300")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                self.extra = (("ETag", etag), ("Cache-Control", "max-age=300"))
        return super().do_GET()

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n)
        log("http POST", self.path, body[:200])
        return self.answer(b"", "text/plain")

    def do_PUT(self):
        self.send_error(405)

    def do_DELETE(self):
        self.send_error(405)


# FAKE_CP_ACCEPT=1: logins succeed (a guess at Houdini's vanilla answers: player 101 joins Town).
ACCEPT = os.environ.get("FAKE_CP_ACCEPT") == "1"
PLAYER_ID = 101
CROWD = int(os.environ.get("FAKE_CP_CROWD", "0"))
SPAMMERS = int(os.environ.get("FAKE_CP_SNOWBALLS", "0"))
SPAM_RATE = float(os.environ.get("FAKE_CP_SPAM_RATE", "1"))


def crowd_items():
    """Paper item ids by type (head 2 .. feet 7) that have a clothing sprite in the media."""
    import json
    items = {}
    try:
        path = os.path.join(MEDIA, "play/en/web_service/game_configs/paper_items.json")
        sprites = os.path.join(MEDIA, "play/v2/content/global/clothing/sprites")
        for it in json.load(open(path)):
            i, t = it.get("paper_item_id"), it.get("type")
            if 2 <= t <= 7 and os.path.exists(os.path.join(sprites, f"{i}.swf")):
                items.setdefault(t, []).append(i)
    except OSError:
        pass
    return items


CROWD_ITEMS = crowd_items() if CROWD else {}


def crowd_player(i):
    """Crowd penguin i (ids from 1001): a colour, an outfit (the same every time) and a walk
    position."""
    pick = random.Random(i)
    outfit = "|".join(str(pick.choice(CROWD_ITEMS[t])) if CROWD_ITEMS.get(t) else "0" for t in range(2, 8))
    x, y = random.randint(150, 610), random.randint(250, 430)
    return f"{1000 + i}|bot{i}|1|{1 + i % 13}|{outfit}|0|0|{x}|{y}|1|1|0|0|0|0|"
LOGIN_KEY = "offlineloginkey"
CONFIRMATION = "offlineconfirmation"

POLICY = b'<cross-domain-policy><allow-access-from domain="*" to-ports="*" /></cross-domain-policy>\x00'


class Game(socketserver.BaseRequestHandler):
    def port(self):
        return self.server.server_address[1]

    def send(self, data):
        self.request.sendall(data)

    def receive(self):
        """The next bytes of the stream (empty: it ended)."""
        try:
            return self.request.recv(4096)
        except OSError:
            return b""

    def handle(self):
        port = self.port()
        log("game", port, "connected", self.client_address)
        buf = b""
        while True:
            data = self.receive()
            if not data:
                break
            buf += data
            while b"\x00" in buf:
                packet, buf = buf.split(b"\x00", 1)
                text = packet.decode("utf-8", "replace")
                log("game", port, "<-", text)
                for reply in self.reply(text):
                    log("game", port, "->", reply)
                    self.send(reply.encode() + b"\x00")
        log("game", port, "closed")

    def walk(self):
        """The crowd walks: each penguin somewhere new every 2.5-6 s on average."""
        while True:
            time.sleep(4.25 / CROWD)
            i = random.randint(min(SPAMMERS, CROWD - 1) + 1, CROWD) if SPAMMERS < CROWD else 0
            if not i:
                continue
            move = f"%xt%sp%-1%{1000 + i}%{random.randint(150, 610)}%{random.randint(250, 430)}%"
            try:
                self.send(move.encode() + b"\x00")
            except OSError:
                return

    def throw(self):
        """Spammers 1..SPAMMERS each throw SPAM_RATE snowballs a second, as Houdini sends them
        (`sb`)."""
        spammers = min(SPAMMERS, CROWD)
        while True:
            time.sleep(1 / (SPAM_RATE * spammers))
            i = random.randint(1, spammers)
            ball = f"%xt%sb%-1%{1000 + i}%{random.randint(60, 700)}%{random.randint(120, 460)}%"
            try:
                self.send(ball.encode() + b"\x00")
            except OSError:
                return

    def reply(self, text):
        if text.startswith("<policy-file-request/>"):
            self.send(POLICY)
            return []
        if "action='verChk'" in text or 'action="verChk"' in text:
            return ["<msg t='sys'><body action='apiOK' r='0'></body></msg>"]
        if "action='rndK'" in text:
            return ["<msg t='sys'><body action='rndK' r='-1'><k>offlinekey</k></body></msg>"]
        port = self.port()
        if "action='login'" in text and port == BASE + 1:
            if not ACCEPT:
                # No accounts here: Houdini's "password wrong" error (101).
                return ["%xt%e%-1%101%"]
            # Houdini's vanilla answer: player data, confirmation hash, friends key, world
            # populations, email.
            data = f"{PLAYER_ID}|{{00000000-0000-0000-0000-000000000101}}|offline|{LOGIN_KEY}|houdini|1|0"
            return [f"%xt%l%-1%{data}%{CONFIRMATION}%friendskey%3100,1%offline@example.com%"]
        if "action='login'" in text:
            return ["%xt%l%-1%"]
        if "%j#js%" in text:
            player = f"{PLAYER_ID}|offline|1|4|0|0|0|0|0|0|0|0|380|320|1|1|30|0|0|0|"
            others = "".join(f"{crowd_player(i)}%" for i in range(1, CROWD + 1))
            if CROWD and not getattr(self, "walking", False):
                self.walking = True
                threading.Thread(target=self.walk, daemon=True).start()
                if SPAMMERS > 0:
                    threading.Thread(target=self.throw, daemon=True).start()
            return [
                "%xt%js%-1%0%0%0%0%",
                f"%xt%lp%-1%{player}%500%0%1440%{int(time.time())}%30%0%60%30%0%1%1%0%",
                f"%xt%jr%-1%100%{player}%{others}",
            ]
        if "%j#jr%" in text:
            # Joining a room (the map, a door, or ctl.py's `send %xt%s%j#jr%-1%ROOM%X%Y%`).
            parts = text.split("%")
            room = parts[5] if len(parts) > 7 else "100"
            x, y = (parts[6], parts[7]) if len(parts) > 7 else ("380", "320")
            player = f"{PLAYER_ID}|offline|1|4|0|0|0|0|0|0|0|0|{x}|{y}|1|1|30|0|0|0|"
            others = "".join(f"{crowd_player(i)}%" for i in range(1, CROWD + 1))
            return [f"%xt%jr%-1%{room}%{player}%{others}"]
        if "%u#h%" in text:
            # The heartbeat: unanswered, the client disconnects (gameTimeout) a minute later.
            return ["%xt%h%-1%"]
        if "%i#gi%" in text:
            return ["%xt%gi%-1%"]
        return []


WS_GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


class WebSocketGame(Game):
    """The game server behind a WebSocket (RFC 6455, no extensions): port 39011 is 39001's,
    39012 is 39002's (with FAKE_CP_BASE, 10 above each)."""

    def port(self):
        return self.server.server_address[1] - 10

    def setup(self):
        super().setup()
        self.lock = threading.Lock()
        self.pending = b""

    def read_exact(self, n):
        while len(self.pending) < n:
            data = self.request.recv(4096)
            if not data:
                raise OSError("closed")
            self.pending += data
        out, self.pending = self.pending[:n], self.pending[n:]
        return out

    def handshake(self):
        head = b""
        while b"\r\n\r\n" not in head:
            data = self.request.recv(4096)
            if not data:
                return False
            head += data
        head, self.pending = head.split(b"\r\n\r\n", 1)
        key = None
        for line in head.split(b"\r\n")[1:]:
            name, _, value = line.partition(b":")
            if name.strip().lower() == b"sec-websocket-key":
                key = value.strip()
        if key is None:
            self.request.sendall(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
            return False
        accept = base64.b64encode(hashlib.sha1(key + WS_GUID).digest())
        self.request.sendall(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: " + accept + b"\r\n\r\n")
        return True

    def handle(self):
        try:
            if not self.handshake():
                return
        except OSError:
            return
        log("websocket", self.server.server_address[1], "open")
        super().handle()

    def frame(self, opcode, payload):
        n = len(payload)
        if n < 126:
            head = bytes([0x80 | opcode, n])
        elif n < 65536:
            head = bytes([0x80 | opcode, 126]) + n.to_bytes(2, "big")
        else:
            head = bytes([0x80 | opcode, 127]) + n.to_bytes(8, "big")
        with self.lock:
            self.request.sendall(head + payload)

    def send(self, data):
        self.frame(0x2, data)

    def receive(self):
        """The payload of the next data message (pings answered, a close ends it)."""
        try:
            while True:
                b0, b1 = self.read_exact(2)
                opcode, masked, n = b0 & 0x0F, b1 & 0x80, b1 & 0x7F
                if n == 126:
                    n = int.from_bytes(self.read_exact(2), "big")
                elif n == 127:
                    n = int.from_bytes(self.read_exact(8), "big")
                mask = self.read_exact(4) if masked else b"\0\0\0\0"
                payload = bytes(c ^ mask[i % 4] for i, c in enumerate(self.read_exact(n)))
                if opcode == 0x8:
                    self.frame(0x8, b"")
                    return b""
                if opcode == 0x9:
                    self.frame(0xA, payload)
                    continue
                if opcode in (0x0, 0x1, 0x2) and payload:
                    return payload
        except OSError:
            return b""


class ThreadingTCP(socketserver.ThreadingMixIn, socketserver.TCPServer):
    allow_reuse_address = True
    daemon_threads = True


def serve(server):
    threading.Thread(target=server.serve_forever, daemon=True).start()


if __name__ == "__main__":
    http_server = socketserver.TCPServer if HTTP_SLOW else ThreadingTCP
    http_server.allow_reuse_address = True
    serve(http_server(("127.0.0.1", BASE + 80), Media))
    for port in (BASE + 1, BASE + 2):
        serve(ThreadingTCP(("127.0.0.1", port), Game))
        serve(ThreadingTCP(("127.0.0.1", port + 10), WebSocketGame))
    log(f"listening on {BASE + 80} (media), {BASE + 1} and {BASE + 2} (game), {BASE + 11} and {BASE + 12} (game over WebSocket)")
    while True:
        time.sleep(3600)
