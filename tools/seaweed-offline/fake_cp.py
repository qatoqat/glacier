"""Offline stand-ins for a CPPS, for testing glacier on seaweed without any real server.

- HTTP on 127.0.0.1:39080: the vanilla media folder (read-only), with servers.xml pointing the
  client at the fake game server below, and empty answers for the web services it pings.
- XMLSocket game server on 127.0.0.1:39001 (login) and 39002 (world): answers the policy file
  request and the sys handshake (verChk, rndK) like Houdini, and logs every packet. A login is
  answered with an error packet (no accounts here), or with FAKE_CP_ACCEPT=1 with a guess at
  Houdini's answers up to joining Town. FAKE_CP_CROWD=N puts N other penguins in every room
  joined, each walking somewhere new every few seconds (for measuring a busy room).
  FAKE_CP_HTTP_SLOW=SECONDS answers one HTTP request at a time, each after that long (a
  single-threaded media server such as the local CPPS's).

Usage: python3 -I fake_cp.py MEDIA_DIR LOG_FILE
"""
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


SERVERS_XML = b"""<?xml version="1.0" encoding="UTF-8"?>
<servers>
   <environment name="live">
      <login address="127.0.0.1" port="39001" />
      <redemption address="127.0.0.1" port="39003" />
      <language locale="en">
         <server id="3100" name="Offline" safe="false" address="127.0.0.1" port="39002" />
      </language>
   </environment>
</servers>
"""

EMPTY = ()
HTTP_SLOW = float(os.environ.get("FAKE_CP_HTTP_SLOW", "0"))
# The play page's own files (Friends configuration, the services list), next to the media.
PLAY = os.path.join(os.path.dirname(MEDIA), "play")


class Media(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=MEDIA, **k)

    def log_message(self, fmt, *args):
        log("http", self.command, self.path, fmt % args)

    def answer(self, body, kind="text/xml"):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def do_GET(self):
        if HTTP_SLOW:
            time.sleep(HTTP_SLOW)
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
    def handle(self):
        port = self.server.server_address[1]
        log("game", port, "connected", self.client_address)
        buf = b""
        while True:
            try:
                data = self.request.recv(4096)
            except OSError:
                break
            if not data:
                break
            buf += data
            while b"\x00" in buf:
                packet, buf = buf.split(b"\x00", 1)
                text = packet.decode("utf-8", "replace")
                log("game", port, "<-", text)
                for reply in self.reply(text):
                    log("game", port, "->", reply)
                    self.request.sendall(reply.encode() + b"\x00")
        log("game", port, "closed")

    def walk(self):
        """The crowd walks: each penguin somewhere new every 2.5-6 s on average."""
        while True:
            time.sleep(4.25 / CROWD)
            i = random.randint(1, CROWD)
            move = f"%xt%sp%-1%{1000 + i}%{random.randint(150, 610)}%{random.randint(250, 430)}%"
            try:
                self.request.sendall(move.encode() + b"\x00")
            except OSError:
                return

    def reply(self, text):
        if text.startswith("<policy-file-request/>"):
            self.request.sendall(POLICY)
            return []
        if "action='verChk'" in text or 'action="verChk"' in text:
            return ["<msg t='sys'><body action='apiOK' r='0'></body></msg>"]
        if "action='rndK'" in text:
            return ["<msg t='sys'><body action='rndK' r='-1'><k>offlinekey</k></body></msg>"]
        port = self.server.server_address[1]
        if "action='login'" in text and port == 39001:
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


class ThreadingTCP(socketserver.ThreadingMixIn, socketserver.TCPServer):
    allow_reuse_address = True
    daemon_threads = True


def serve(server):
    threading.Thread(target=server.serve_forever, daemon=True).start()


if __name__ == "__main__":
    http_server = socketserver.TCPServer if HTTP_SLOW else ThreadingTCP
    http_server.allow_reuse_address = True
    serve(http_server(("127.0.0.1", 39080), Media))
    for port in (39001, 39002):
        serve(ThreadingTCP(("127.0.0.1", port), Game))
    log("listening on 39080 (media), 39001 and 39002 (game)")
    while True:
        time.sleep(3600)
