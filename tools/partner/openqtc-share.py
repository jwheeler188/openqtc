#!/usr/bin/env python3
"""openqtc-share.py - shares between testers, over the internet, who is on the air and who hears whom.

start.sh starts it next to the station. It does nothing until a login is put in, during setup or under Settings in the page.
It tells a private MQTT server the few things that OpenQTC hands out at /api/share: call sign, grid square, frequency,
next beacon, whom it hears, how many messages wait for whom and, if the operator wants that, the log of what was sent and
heard. Never what a message says, its size or its author.

Each kind has its own topic, so that other programs can take only what they need. The station that tells it comes last.
Times are seconds since 1970. All are kept by the server until they change or the station leaves.
  openqtc/2/status/Q1AA      {"t":..,"grid":"EM00","ver":"..","band":"40m","khz":7102.75,"on":true,"alone":false,"test":false,
                              "by":[["Q2BB",-3]],"wait":[["Q3CC",1,0,..]]}
                             by: who hears Q1AA according to the radio, dB. wait: for whom messages wait there, how many of
                             its own, how many of others, and since when. t is renewed at least every 15 minutes
  openqtc/2/beacon/Q1AA      {"t":..,"next":..,"khz":7102.75}     the last beacon (missing: none yet) and the next one
  openqtc/2/bulletin/Q1AA    {"t":..}                             when it posted its newest bulletin
  openqtc/2/heard/Q1AA/Q2BB  {"t":..,"db":-5,"type":"beacon"}     Q1AA was heard by Q2BB; type: beacon, message, receipt,
                                                                  bulletin or call
  openqtc/2/log/Q1AA         {"t":..,"lines":[[t,"in",-5,"Q2BB is on the air"],..]}
                             the newest lines of its log, only if its operator shares that (then "log":true in the status):
                             in, out or info; dB or null; without what messages say. At most once a minute. Fetched only
                             while someone looks at it on the page
So openqtc/2/heard/Q1AA/+ is who hears Q1AA, and openqtc/2/heard/+/Q1AA is whom it hears.
The number is the version of this format, not of OpenQTC: it changes only when old programs could no longer read it.

What others tell goes into one file, shared.json, which only the page shows. Nothing from the internet reaches the
station itself or the radio.

  openqtc-share.py --folder DIR --page 8470     DIR is the station's folder (sharing.conf is read there)

Needs only Python 3.8 or later. The connection is encrypted (TLS) and the server's certificate is checked.
"""
import argparse, json, os, random, re, select, socket, ssl, struct, sys, tempfile, time, urllib.request

TOPIC = "openqtc/2/"
KINDS = ("status/+", "beacon/+", "bulletin/+", "heard/+/+")
TYPES = ("beacon", "message", "receipt", "bulletin", "call")
CALL = re.compile(r"^(?=.*[0-9])(?=.*[A-Z])[A-Z0-9]{3,8}(-[0-9]{1,2})?$")
KEEP_ALIVE = 240            # seconds between signs of life
AGAIN = 15 * 60             # what hasn't changed is told again after this long
SOONEST = 60                # and changes at most this often
OLD = 40 * 60               # a station that hasn't been heard from for this long is left out
LONG_AGO = 12 * 3600        # reports older than this say nothing any more
MOST = 500                  # stations
EACH = 60                   # reports of one station
LINES = 40                  # of a log
KEEP = 300                  # lines of the one log being looked at
LOOKS = 60                  # seconds without a sign from the page until nobody looks at a log any more


class Refused(Exception):
    """The server said no: trying again soon is no use."""


# ---- MQTT 3.1.1, only what is needed: one login, a few subscriptions, messages without a receipt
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

    def subscribe(self, topic, number=1):
        self.s.sendall(packet(0x82, struct.pack(">H", number) + words(topic) + b"\0"))
        self.sent = time.monotonic()

    def unsubscribe(self, topic):
        self.s.sendall(packet(0xA2, b"\0\3" + words(topic)))
        self.sent = time.monotonic()

    def publish(self, topic, data):
        self.s.sendall(packet(0x31, words(topic) + data))       # kept by the server for those who come later
        self.sent = time.monotonic()

    def messages(self, seconds):
        """Waits up to that long; returns (topic, data, from before) for each message."""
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
                out.append((b[2:2 + n].decode("utf-8", "replace"), b[at:], bool(kind & 1)))
            elif kind >> 4 == 9 and b[2:] == b"\x80" and b[:2] != b"\0\2":      # 2 is a log: we do without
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
def clean(kind, data, now):
    """The fields of one topic, or None when it makes no sense."""
    try:
        j = json.loads(data.decode("utf-8")) if len(data) <= (40000 if kind == "log" else 8000) else None
    except (ValueError, RecursionError):
        return None
    if not isinstance(j, dict):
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
    if kind == "log":
        good = []
        for r in j["lines"][-LINES:] if isinstance(j.get("lines"), list) else []:
            if isinstance(r, list) and len(r) == 4 and when(r[0]) and r[1] in ("in", "out", "info") and isinstance(r[3], str):
                good.append([r[0], r[1], db(r[2]), "".join(c for c in r[3][:200] if c.isprintable())])
        return good
    if kind == "beacon":
        s = {"last": t, "next": when(j.get("next"), 86400)}
        return s if s["last"] or s["next"] else None
    if t is None:
        return None
    if kind == "bulletin":
        return {"bulletin": t}
    if kind == "heard":
        d = db(j.get("db"))
        return None if d is None else [d, t, j.get("type") if j.get("type") in TYPES else ""]
    return {
        "t": t, "grid": short("grid", r"[A-R]{2}[0-9]{2}"), "ver": short("ver", r"[0-9A-Za-z.+-]{1,24}"),
        "band": short("band", r"[0-9]{1,4}c?m(fm)?"), "khz": number(j.get("khz"), 100, 1e7),
        "log": j.get("log") is True, "on": j.get("on") is True, "alone": j.get("alone") is True, "test": j.get("test") is True,
        "by": rows("by", 40, name, db), "wait": rows("wait", 50, name, count, count, when),
    }


def topics(mine):
    """What the station lets out, as topic: contents."""
    def some(*keys):
        return {k: mine[k] for k in keys if mine.get(k) is not None}
    me = mine["call"]
    out = {"status/" + me: some("grid", "ver", "band", "khz", "on", "alone", "test", "by", "wait")}
    if mine.get("log") is not None:
        out["status/" + me]["log"] = True
        if mine["log"]:
            out["log/" + me] = {"t": mine["log"][-1][0], "lines": mine["log"][-LINES:]}
    if mine.get("last") or mine.get("next"):
        out["beacon/" + me] = dict({"t": mine["last"]} if mine.get("last") else {}, **some("next", "khz"))
    if mine.get("bulletin"):
        out["bulletin/" + me] = {"t": mine["bulletin"]}
    for call, db, t, what in mine.get("heard") or []:
        if CALL.fullmatch(call):
            out["heard/%s/%s" % (call, me)] = dict({"t": t, "db": db}, **({"type": what} if what else {}))
    return {TOPIC + k: v for k, v in out.items()}


class Share:
    def __init__(self, folder, page):
        self.folder, self.page = folder, page
        self.stations, self.state, self.why = {}, "off", None
        self.wrote = None
        self.log = None                         # of the station the page looks at: [call, lines]
        self.conf = self.save = None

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

    def saved(self):
        """Changes with every Save on the page, also when nothing in it did."""
        try:
            i = os.stat(os.path.join(self.folder, "sharing.conf"))
            return i.st_mtime_ns, i.st_ino, i.st_size
        except OSError:
            return None

    def write(self, state=None, why=None):
        """For the page. Written only when something changed, and once a minute as a sign of life."""
        if state:
            if (state, why) != (self.state, self.why):
                print("share: %s%s" % (state, ": " + why if why else ""), flush=True)
            self.state, self.why = state, why
        now = time.time()
        j = {"state": self.state, "why": self.why, "stations": self.here(now), "log": self.log and {"call": self.log[0], "lines": self.log[1]}}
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

    def looking(self):
        """Whose log the page shows now, or None."""
        p = os.path.join(self.folder, "looking")
        try:
            if abs(time.time() - os.stat(p).st_mtime) > LOOKS:
                return None
            with open(p) as f:
                c = f.read(40).strip()
        except (OSError, ValueError):
            return None
        return c if CALL.fullmatch(c) else None

    def look(self, m, who):
        """Fetches that log from now on, and no other: logs are long and change often."""
        if self.log and self.log[0] == who or not self.log and not who:
            return
        if self.log:
            m.unsubscribe(TOPIC + "log/" + self.log[0])
        self.log = [who, []] if who else None
        if who:
            m.subscribe(TOPIC + "log/" + who, 2)

    def lines(self, new):
        """Adds what we don't have yet: each time the newest lines come, most of them again."""
        have = self.log[1]
        if new and have:
            # a line that is there twice within a second counts twice
            for n in range(min(len(new), len(have)), 0, -1):
                if have[-n:] == new[:n]:
                    new = new[n:]
                    break
            else:
                new = [l for l in new if l[0] > have[-1][0]]
        self.log[1] = (have + new)[-KEEP:]

    def take(self, topic, data):
        """One message from another station. The last part of its topic says whose it is."""
        kind, *calls = topic[len(TOPIC):].split("/") if topic.startswith(TOPIC) else [""]
        if kind == "log":
            if self.log and calls == self.log[:1]:
                self.lines(clean(kind, data, time.time()) or [] if data else [])
            return
        if len(calls) != {"status": 1, "beacon": 1, "bulletin": 1, "heard": 2}.get(kind) or not all(map(CALL.fullmatch, calls)):
            return
        who, v = calls[-1], clean(kind, data, time.time()) if data else None
        if v is None and data:
            return
        if who not in self.stations:
            if v is None:
                return
            if len(self.stations) >= MOST:      # one that is gone makes room
                gone = next((c for c, s in self.stations.items() if s.get("status", {"t": 0})["t"] + OLD < time.time()), None)
                if gone is None:
                    return
                del self.stations[gone]
            self.stations[who] = {"heard": {}}
        s = self.stations[who]
        at, key = (s["heard"], calls[0]) if kind == "heard" else (s, kind)
        if v is None:
            at.pop(key, None)
            if s == {"heard": {}}:
                del self.stations[who]
        elif kind == "heard":
            if key not in at and len(at) >= EACH:
                s["heard"] = at = {c: h for c, h in at.items() if h[1] + LONG_AGO > time.time()}
            if key in at or len(at) < EACH:
                at[key] = v
        else:
            at[key] = v

    def here(self, now):
        """For the page: a station counts as long as its status is fresh."""
        out = []
        for call, s in sorted(self.stations.items()):
            st = s.get("status")
            if not st or st["t"] + OLD < now:
                continue
            j = {"call": call, "next": None, "last": None, "bulletin": None, **st, **s.get("beacon", {}), **s.get("bulletin", {})}
            t = j.pop("t")
            if not j["on"]:
                j["next"] = None
            j["heard"] = [[c, *h] for c, h in sorted(s["heard"].items()) if h[1] + LONG_AGO > now]
            out.append({"t": t, "s": j})
        return out

    def own(self):
        """What the station lets out now; None: nothing, or it isn't running."""
        try:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))       # never through a proxy
            with opener.open("http://127.0.0.1:%d/api/share" % self.page, timeout=5) as r:
                j = json.load(r)
        except (OSError, ValueError):
            return None
        return j if isinstance(j, dict) and j.get("v") == 2 and CALL.fullmatch(str(j.get("call"))) else None

    def pause(self, seconds):
        """Waits, but not when the settings are saved meanwhile."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if self.saved() != self.save:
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
        me = mine["call"] if mine else None
        status = TOPIC + "status/%s" % me if mine else None
        self.stations, self.log = {}, None
        self.write("connecting")
        m = Mqtt(host, int(port or 8883), tls, c.get("login"), c.get("password"), "openqtc-%08x" % random.getrandbits(32), status)
        told = {}                               # topic: (contents, when we said so)
        try:
            for k in KINDS:                     # when only sharing: just our own, to tidy up after a crash
                m.subscribe(TOPIC + (k if looks else k[:-1] + me))
            if sends:
                m.publish(TOPIC + "log/" + me, b"")      # one left over from before may no longer be wanted
            self.write("connected")
            look, want, batch, left = 0.0, {}, 0.0, 0
            while True:
                now = time.monotonic()
                if self.settings() != c:
                    return
                if sends and (not look or now - look >= 5):
                    look = now
                    mine = self.own()
                    if not mine or mine["call"] != me:
                        raise ConnectionError("the station isn't running")
                    want = topics(mine)
                    for t in [t for t in told if t not in want]:
                        m.publish(t, b"")
                        del told[t]
                if looks:
                    who = self.looking()
                    self.look(m, who if who != me else None)
                if now - batch >= 1:            # a free server may drop what comes in a burst
                    batch, left = now, 5
                for t, v in want.items():
                    old, at = told.get(t, (None, 0.0))
                    # new, a beacon went out, or transmitting went on or off: right away. Other changes can wait a little.
                    soon = old is None or t == status and v.get("on") != old.get("on") or "/beacon/" in t and v.get("t") != old.get("t")
                    if left and (soon or v != old and now - at >= SOONEST or t == status and now - at >= AGAIN):
                        say = dict({"t": int(time.time())}, **v) if t == status else v
                        m.publish(t, json.dumps(say, separators=(",", ":")).encode())
                        told[t], left = (v, now), left - 1
                for t, data, before in m.messages(1.0):
                    if sends and t.endswith("/" + me):
                        if before and data and t not in told and t not in want:
                            m.publish(t, b"")   # left over from a run that ended without a goodbye
                    elif looks:
                        self.take(t, data)
                self.write()
        finally:
            try:
                for t in told:
                    m.publish(t, b"")           # gone: the server forgets us
            except OSError:
                pass
            m.close()

    def run(self):
        wait = 5
        while True:
            self.save = self.saved()            # first this: a Save in between is then noticed
            self.conf = self.settings()
            if not self.conf:
                self.stations, self.log = {}, None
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
