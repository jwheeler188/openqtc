#!/usr/bin/env python3
"""openqtc-share.py - shares between testers, over the internet, who is on the air and who hears whom.

start.sh starts it next to the station. It does nothing until a login is put in, during setup or under Settings in the page.
It tells a private MQTT server the few things that OpenQTC hands out at /api/share: call sign, grid square, frequency,
next beacon, whom it hears, and how many messages wait for whom. Never a message or anything from one.
What others tell goes into one file, shared.json, which only the page shows. Nothing from the internet reaches the
station itself or the radio.

  openqtc-share.py --folder DIR --page 8470     DIR is the station's folder (sharing.conf is read there)

Needs only Python 3.8 or later. The connection is encrypted (TLS) and the server's certificate is checked.
"""
import argparse, json, os, random, re, select, socket, ssl, struct, sys, tempfile, time, urllib.request

TOPIC = "openqtc/1/"
CALL = re.compile(r"^(?=.*[0-9])(?=.*[A-Z])[A-Z0-9]{3,8}(-[0-9]{1,2})?$")
KEEP_ALIVE = 240            # seconds between signs of life
AGAIN = 15 * 60             # what hasn't changed is told again after this long
SOONEST = 60                # and changes at most this often
OLD = 40 * 60               # a station that hasn't been heard from for this long is left out
MOST = 500                  # stations


class Refused(Exception):
    """The server said no: trying again soon is no use."""


# ---- MQTT 3.1.1, only what is needed: one login, one subscription, messages without a receipt
def packet(kind, body):
    n, size = len(body), b""
    while True:
        n, d = n >> 7, n & 127
        size += bytes([d | (128 if n else 0)])
        if not n:
            return bytes([kind]) + size + body


def words(s):
    b = s.encode()
    return struct.pack(">H", len(b)) + b


class Mqtt:
    def __init__(self, host, port, tls, login, password, name, will):
        s = socket.create_connection((host, port), timeout=20)
        try:
            if tls:
                s = ssl.create_default_context().wrap_socket(s, server_hostname=host)
            s.settimeout(20)
            self.s, self.buf = s, b""
            flags, body = 2, words(name)            # a clean session
            if will:                                # an empty kept message: the server forgets us when we are lost
                flags |= 4 | 32
                body += words(will) + words("")
            if login:
                flags |= 128
                body += words(login)
                if password:
                    flags |= 64
                    body += words(password)
            s.sendall(packet(0x10, words("MQTT") + bytes([4, flags]) + struct.pack(">H", KEEP_ALIVE) + body))
            kind, b = self.wait()
            if kind >> 4 != 2 or len(b) != 2:
                raise ConnectionError("that server doesn't speak MQTT")
            if b[1] in (4, 5):
                raise Refused("the server refused the login or the password")
            if b[1]:
                raise ConnectionError("the server is not available (answer %d)" % b[1])
            self.sent = time.monotonic()
            self.heard = time.monotonic()
        except BaseException:
            s.close()
            raise

    def cut(self):
        """One whole packet from what has come in, or None."""
        n = shift = 0
        for i in range(1, 5):
            if len(self.buf) <= i:
                return None
            n |= (self.buf[i] & 127) << shift
            shift += 7
            if self.buf[i] < 128:
                break
        else:
            raise ConnectionError("the server sent nonsense")
        if n > 200000:
            raise ConnectionError("the server sent too much at once")
        if len(self.buf) < i + 1 + n:
            return None
        p = self.buf[0], self.buf[i + 1:i + 1 + n]
        self.buf = self.buf[i + 1 + n:]
        return p

    def more(self):
        b = self.s.recv(65536)
        if not b:
            raise ConnectionError("the server closed the connection")
        self.buf += b
        self.heard = time.monotonic()

    def wait(self):
        self.heard = time.monotonic()
        end = time.monotonic() + 20
        while time.monotonic() < end:
            p = self.cut()
            if p:
                return p
            self.more()
        raise ConnectionError("no answer")

    def subscribe(self, topic):
        self.s.sendall(packet(0x82, b"\0\1" + words(topic) + b"\0"))
        self.sent = time.monotonic()

    def publish(self, topic, data):
        self.s.sendall(packet(0x31, words(topic) + data))       # kept by the server for those who come later
        self.sent = time.monotonic()

    def messages(self, seconds):
        """Waits up to that long; returns (topic, data) for each message."""
        ready = getattr(self.s, "pending", lambda: 0)() or select.select([self.s], [], [], seconds)[0]
        if ready:
            self.more()
        out = []
        while True:
            p = self.cut()
            if not p:
                break
            kind, b = p
            if kind >> 4 == 3 and len(b) >= 2:
                n = struct.unpack(">H", b[:2])[0]
                at = 2 + n + (2 if kind & 6 else 0)
                out.append((b[2:2 + n].decode("utf-8", "replace"), b[at:]))
            elif kind >> 4 == 9 and b[2:] == b"\x80":
                raise Refused("this login isn't allowed to see the other stations")
        now = time.monotonic()
        if now - self.sent > KEEP_ALIVE * 0.7:
            self.s.sendall(b"\xc0\0")
            self.sent = now
        if now - self.heard > KEEP_ALIVE * 1.5:
            raise ConnectionError("the server has gone silent")
        return out

    def close(self):
        try:
            self.s.sendall(b"\xe0\0")
        except OSError:
            pass
        self.s.close()


# ---- what others send can be anything: only the expected fields, of the expected kind and size, get into the file
def clean(call, data, now):
    try:
        j = json.loads(data.decode("utf-8")) if len(data) <= 8000 else None
    except (ValueError, RecursionError):
        return None
    if not isinstance(j, dict) or j.get("call") != call or j.get("v") != 1:
        return None

    def number(x, lo, hi):
        return x if type(x) in (int, float) and lo <= x <= hi else None

    def when(x, ahead=0):
        return number(x, 1.7e9, now + 300 + ahead)

    def name(x):
        return x if isinstance(x, str) and CALL.fullmatch(x) else None

    def rows(key, most, *checks):
        v = j.get(key)
        good = []
        for r in v[:most] if isinstance(v, list) else []:
            if isinstance(r, list) and len(r) == len(checks):
                r = [f(x) for f, x in zip(checks, r)]
                if None not in r:
                    good.append(r)
        return good

    def short(key, pattern):
        v = j.get(key)
        return v if isinstance(v, str) and re.fullmatch(pattern, v) else None

    def db(x):
        return number(x, -40, 60)

    def count(x):
        return number(x, 0, 100000)
    t = when(j.get("t"))
    if t is None:
        return None
    s = {
        "call": call, "grid": short("grid", r"^[A-R]{2}[0-9]{2}$"), "ver": short("ver", r"^[0-9A-Za-z.+-]{1,24}$"),
        "band": short("band", r"^[0-9]{1,4}c?m(fm)?$"), "khz": number(j.get("khz"), 100, 1e7),
        "on": j.get("on") is True, "alone": j.get("alone") is True, "test": j.get("test") is True,
        "next": when(j.get("next"), 86400), "last": when(j.get("last")),
        "heard": rows("heard", 40, name, db, when), "by": rows("by", 40, name, db),
        "wait": rows("wait", 50, name, count, count, when),
    }
    return {"t": t, "s": s}


FIELDS = ("v", "call", "grid", "ver", "band", "khz", "on", "alone", "test", "next", "last", "heard", "by", "wait")


class Share:
    def __init__(self, folder, page):
        self.folder, self.page = folder, page
        self.stations, self.state, self.why = {}, "off", None
        self.wrote = None
        self.conf = None

    def settings(self):
        c = {}
        try:
            with open(os.path.join(self.folder, "sharing.conf"), encoding="utf-8") as f:
                for l in f:
                    if "=" in l and not l.startswith("#"):
                        k, v = l.split("=", 1)
                        c[k.strip()] = v.strip()
        except (OSError, UnicodeDecodeError):
            pass
        return c if c.get("mode") in ("both", "share", "view") and c.get("server") and c.get("login") else {}

    def write(self, state=None, why=None):
        """For the page. Written only when something changed, and once a minute as a sign of life."""
        if state:
            if (state, why) != (self.state, self.why):
                print("share: %s%s" % (state, ": " + why if why else ""), flush=True)
            self.state, self.why = state, why
        now = time.time()
        self.stations = {c: s for c, s in self.stations.items() if s["t"] + OLD > now}
        j = {"state": self.state, "why": self.why, "stations": [self.stations[c] for c in sorted(self.stations)]}
        key = json.dumps(j)
        if self.wrote and self.wrote[0] == key and now - self.wrote[1] < 60:
            return
        j["at"] = int(now)
        fd, tmp = tempfile.mkstemp(dir=self.folder, prefix="shared.")
        try:
            with os.fdopen(fd, "w") as f:
                json.dump(j, f, separators=(",", ":"))
            os.replace(tmp, os.path.join(self.folder, "shared.json"))
        except OSError:
            os.unlink(tmp)
            raise
        self.wrote = (key, now)

    def own(self):
        """What the station lets out now; None: nothing, or it isn't running."""
        try:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))       # never through a proxy
            with opener.open("http://127.0.0.1:%d/api/share" % self.page, timeout=5) as r:
                j = json.load(r)
        except (OSError, ValueError):
            return None
        return {k: j[k] for k in FIELDS if j.get(k) is not None} if isinstance(j, dict) and CALL.fullmatch(str(j.get("call"))) else None

    def pause(self, seconds):
        """Waits, but not when the settings change meanwhile."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if self.settings() != self.conf:
                return
            self.write()
            time.sleep(1)

    def session(self):
        c = self.conf
        host, _, port = c["server"].partition(":")
        tls = c.get("tls") != "no"
        if not tls and host not in ("127.0.0.1", "localhost"):
            raise Refused("without encryption only a server in this computer is allowed")
        sends, looks = c["mode"] in ("both", "share"), c["mode"] in ("both", "view")
        mine = self.own() if sends else None
        if sends and not mine:
            raise ConnectionError("the station isn't running")
        topic = TOPIC + mine["call"] if mine else None
        self.write("connecting")
        m = Mqtt(host, int(port or 8883), tls, c.get("login"), c.get("password"), "openqtc-%08x" % random.getrandbits(32), topic)
        try:
            if looks:
                m.subscribe(TOPIC + "+")
            self.write("connected")
            told, at, look = None, 0.0, 0.0
            while True:
                now = time.monotonic()
                if self.settings() != c:
                    return
                if sends and now - look >= 5:
                    look = now
                    mine = self.own()
                    if not mine or TOPIC + mine["call"] != topic:
                        raise ConnectionError("the station isn't running")
                    if mine != told and now - at >= SOONEST or now - at >= AGAIN or told is None or mine.get("on") != told.get("on"):
                        m.publish(topic, json.dumps(dict(mine, t=int(time.time())), separators=(",", ":")).encode())
                        told, at = mine, now
                for t, data in m.messages(1.0):
                    call = t[len(TOPIC):] if t.startswith(TOPIC) else ""
                    if not CALL.fullmatch(call) or t == topic:
                        continue
                    s = clean(call, data, time.time()) if data else None
                    if s and (call in self.stations or len(self.stations) < MOST):
                        self.stations[call] = s
                    elif not data:
                        self.stations.pop(call, None)
                self.write()
        finally:
            try:
                if topic:
                    m.publish(topic, b"")       # gone: the server forgets us
            except OSError:
                pass
            m.close()

    def run(self):
        wait = 5
        while True:
            self.conf = self.settings()
            if not self.conf:
                self.stations = {}
                self.write("off")
                self.pause(10)
                continue
            if self.conf["mode"] == "share":
                self.stations = {}
            began = time.monotonic()
            try:
                self.session()
                wait = 5
                continue
            except Refused as e:
                self.write("refused", str(e))
                self.pause(3600)
                continue
            except ssl.SSLCertVerificationError:
                self.write("trouble", "the server's certificate can't be checked: is the server's name right, and this computer's clock?")
            except socket.gaierror:
                self.write("trouble", "no such server, or no internet")
            except (OSError, ValueError, struct.error) as e:
                self.write("trouble", str(e) or type(e).__name__)
            if time.monotonic() - began > 600:
                wait = 5
            self.pause(wait * (0.7 + 0.6 * random.random()))
            wait = min(wait * 2, 300)


def main():
    a = argparse.ArgumentParser(description="Shares between testers who is on the air and who hears whom. Idle until a login is put in.")
    a.add_argument("--folder", required=True)
    a.add_argument("--page", type=int, default=8470)
    a = a.parse_args()
    s = Share(a.folder, a.page)
    import signal

    def stop(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, stop)
    try:
        s.run()
    except KeyboardInterrupt:
        s.stations = {}
        try:
            s.write("off")
        except OSError:
            pass


if __name__ == "__main__":
    sys.exit(main())
