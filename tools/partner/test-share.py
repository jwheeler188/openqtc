#!/usr/bin/env python3
"""Tests openqtc-share.py with a pretend MQTT server and pretend stations, all in this computer. python3 test-share.py"""
import http.server, importlib.util, json, os, shutil, socket, ssl, struct, subprocess, sys, tempfile, threading, time, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
PROG = os.path.join(HERE, "openqtc-share.py")
spec = importlib.util.spec_from_file_location("share", PROG)
share = importlib.util.module_from_spec(spec)
spec.loader.exec_module(share)


class Broker:
    """Logins, kept messages, last wills and one-level wildcards. Several stations may use one login, as on the real server."""

    def __init__(self, tls=None):
        self.kept, self.subs, self.count, self.log, self.conns = {}, {}, 0, [], {}
        self.lock = threading.RLock()
        self.l = socket.create_server(("127.0.0.1", 0))
        self.port, self.tls = self.l.getsockname()[1], tls
        self.password = "pässword"
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            try:
                s, _ = self.l.accept()
            except OSError:
                return
            threading.Thread(target=self.serve, args=(s,), daemon=True).start()

    def serve(self, s):
        will = None
        try:
            if self.tls:
                s = self.tls.wrap_socket(s, server_side=True)
            f = s.makefile("rb")
            while True:
                kind = f.read(1)
                if not kind:
                    raise ConnectionError
                n = shift = 0
                while True:
                    b = f.read(1)[0]
                    n |= (b & 127) << shift
                    shift += 7
                    if b < 128:
                        break
                b, k = f.read(n), kind[0]

                def word(at):
                    n = struct.unpack(">H", b[at:at + 2])[0]
                    return b[at + 2:at + 2 + n].decode(), at + 2 + n
                if k == 0x10:
                    assert b[:7] == b"\0\4MQTT\4"
                    flags, at = b[7], 10
                    name, at = word(at)
                    if flags & 4:
                        assert flags & 32
                        will, at = word(at)
                        text, at = word(at)
                        assert text == ""
                    login, at = word(at) if flags & 128 else ("", at)
                    pw, at = word(at) if flags & 64 else ("", at)
                    assert at == len(b)
                    self.count += 1
                    if (login, pw) != ("tester", self.password):
                        s.sendall(b"\x20\2\0\5")
                        will = None
                        return
                    self.conns[name] = s
                    s.sendall(b"\x20\2\0\0")
                elif k == 0x82:
                    t, _ = word(2)
                    s.sendall(b"\x90\3" + b[:2] + b"\0")
                    with self.lock:
                        self.subs.setdefault(s, []).append(t)
                        for topic, d in self.kept.items():
                            if self.fits(t, topic):
                                s.sendall(share.packet(0x31, share.words(topic) + d))
                elif k == 0xA2:
                    t, _ = word(2)
                    with self.lock:
                        self.subs[s].remove(t)
                    s.sendall(b"\xb0\2" + b[:2])
                elif k & 0xF0 == 0x30:
                    t, at = word(0)
                    self.publish(t, b[at:], k & 1)
                elif k == 0xC0:
                    s.sendall(b"\xd0\0")
                elif k == 0xE0:
                    will = None
                    return
        except (OSError, ConnectionError, IndexError, ssl.SSLError):
            pass
        finally:
            with self.lock:
                self.subs.pop(s, None)
            if will:
                self.publish(will, b"", 1)
            s.close()

    @staticmethod
    def fits(sub, t):
        a, b = sub.split("/"), t.split("/")
        return len(a) == len(b) and all(x in ("+", y) for x, y in zip(a, b))

    def give(self, s, t, d):
        if any(self.fits(x, t) for x in self.subs.get(s, [])):
            s.sendall(share.packet(0x30, share.words(t) + d))

    def publish(self, t, d, keep):
        with self.lock:
            self.log.append((time.time(), t, d))
            if keep:
                self.kept.pop(t, None)
                if d:
                    self.kept[t] = d
            for s in list(self.subs):
                try:
                    self.give(s, t, d)
                except OSError:
                    pass

    def drop(self):
        for s in list(self.conns.values()):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def stop(self):
        self.l.close()
        self.drop()


class Station:
    """What OpenQTC answers at /api/share, and the helper beside it."""

    def __init__(self, call, server, mode="both", login="tester", password="pässword", tls="no", env=None, **more):
        self.say = dict({"v": 2, "call": call, "grid": "EM00", "ver": "0.1.0-beta.14", "band": "40m", "khz": 7102.75, "on": True, "alone": False, "test": False,
                         "next": int(time.time()) + 600, "last": None, "bulletin": None, "heard": [], "by": [], "wait": []}, **more)
        self.asked = []
        me = self

        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                me.asked.append(self.path)
                b = json.dumps(me.say).encode()
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b)

            def do_POST(self):
                me.asked.append("POST " + self.path)

            def log_message(self, *_):
                pass
        self.h = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.h.serve_forever, daemon=True).start()
        self.dir = tempfile.mkdtemp()
        self.set(mode, server, login, password, tls)
        self.p = subprocess.Popen([sys.executable, PROG, "--folder", self.dir, "--page", str(self.h.server_address[1])], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=dict(os.environ, **(env or {})))

    def set(self, mode, server, login="tester", password="pässword", tls="no"):
        with open(os.path.join(self.dir, "sharing.conf"), "w", encoding="utf-8") as f:
            f.write("# remark\nmode = %s\nserver = %s\nlogin = %s\npassword = %s\nschedule = yes\nwaiting = yes\ntls = %s\n" % (mode, server, login, password, tls))

    def seen(self):
        try:
            with open(os.path.join(self.dir, "shared.json")) as f:
                return json.load(f)
        except OSError:
            return {}

    def calls(self):
        return [s["s"]["call"] for s in self.seen().get("stations", [])]

    def kill(self, hard=False):
        self.p.kill() if hard else self.p.terminate()
        out = self.p.communicate(timeout=10)[0].decode()
        self.h.shutdown()
        self.h.server_close()
        shutil.rmtree(self.dir, ignore_errors=True)
        return out


def until(f, seconds=15):
    end = time.time() + seconds
    while time.time() < end:
        if f():
            return True
        time.sleep(0.1)
    return False


class Tests(unittest.TestCase):
    def setUp(self):
        self.b = Broker()
        self.all = []
        self.at = "127.0.0.1:%d" % self.b.port

    def tearDown(self):
        for s in self.all:
            if s.p.poll() is None:
                s.kill()
        self.b.stop()

    def start(self, call, **k):
        s = Station(call, k.pop("server", self.at), **k)
        self.all.append(s)
        return s

    def test_three_stations_see_each_other(self):
        now = int(time.time())
        a = self.start("Q1AA", last=now - 30, bulletin=now - 900, heard=[["Q2BB", -5, now - 60, "beacon"], ["Q5EE", 1, now - 90, ""]], by=[["Q2BB", 3]], wait=[["Q3CC", 1, 2, now - 7200]])
        b = self.start("Q2BB")
        c = self.start("Q3CC", mode="view")
        d = self.start("Q4DD", mode="share")
        self.assertTrue(until(lambda: c.calls() == ["Q1AA", "Q2BB", "Q4DD"] and a.calls() == ["Q2BB", "Q4DD"]), (a.seen(), c.seen()))
        # who only looks tells nothing, who only shares sees nothing
        self.assertTrue(until(lambda: d.seen().get("state") == "connected"))
        self.assertEqual(d.calls(), [])
        self.assertFalse([t for t in self.b.kept if t.endswith("/Q3CC")])
        self.assertEqual(c.asked, [])
        s = c.seen()["stations"][0]["s"]
        self.assertTrue(until(lambda: len(c.seen()["stations"][0]["s"]["heard"]) == 2))
        s = c.seen()["stations"][0]["s"]
        self.assertEqual((s["heard"], s["by"], s["wait"], s["khz"]), ([["Q2BB", -5, now - 60, "beacon"], ["Q5EE", 1, now - 90, ""]], [["Q2BB", 3]], [["Q3CC", 1, 2, now - 7200]], 7102.75))
        self.assertEqual((s["last"], s["next"], s["bulletin"]), (now - 30, a.say["next"], now - 900))
        # each kind in its own place, whose it is at the end, and nothing twice
        k = {t: json.loads(d) for t, d in self.b.kept.items() if t.endswith("/Q1AA")}
        self.assertEqual(set(k), {"openqtc/2/" + t for t in ("status/Q1AA", "beacon/Q1AA", "bulletin/Q1AA", "heard/Q2BB/Q1AA", "heard/Q5EE/Q1AA")})
        self.assertEqual(k["openqtc/2/heard/Q2BB/Q1AA"], {"t": now - 60, "db": -5, "type": "beacon"})
        self.assertEqual(k["openqtc/2/beacon/Q1AA"], {"t": now - 30, "next": a.say["next"], "khz": 7102.75})
        self.assertEqual(k["openqtc/2/bulletin/Q1AA"], {"t": now - 900})
        self.assertFalse({"heard", "last", "next", "bulletin", "call"} & set(k["openqtc/2/status/Q1AA"]))
        # a beacon is told within seconds, and touches nothing else
        n = len(self.b.log)
        a.say = dict(a.say, last=now, next=now + 900)
        self.assertTrue(until(lambda: c.seen()["stations"][0]["s"]["last"] == now))
        self.assertEqual([t for _, t, _ in self.b.log[n:]], ["openqtc/2/beacon/Q1AA"])
        # a report that got too old is taken back
        a.say = dict(a.say, heard=a.say["heard"][:1])
        self.assertTrue(until(lambda: len(c.seen()["stations"][0]["s"]["heard"]) == 1 and "openqtc/2/heard/Q5EE/Q1AA" not in self.b.kept))
        # transmitting off is told within seconds, other changes at most once a minute
        a.say = dict(a.say, on=False, next=None, last=None)
        self.assertTrue(until(lambda: c.seen()["stations"][0]["s"]["on"] is False and "openqtc/2/beacon/Q1AA" not in self.b.kept))
        n = len(self.b.log)
        for i in range(6):
            a.say = dict(a.say, by=[["Q2BB", i]])
            time.sleep(1.1)
        self.assertEqual(len(self.b.log), n)
        # a goodbye, and a power cut: gone for the others, and nothing is left at the server
        a.kill()
        self.assertTrue(until(lambda: "Q1AA" not in c.calls()))
        b.kill(hard=True)
        self.assertTrue(until(lambda: c.calls() == ["Q4DD"]))
        self.assertFalse([t for t in self.b.kept if t.endswith("/Q1AA")])
        self.assertIn("openqtc/2/status/Q4DD", self.b.kept)
        # the helper only ever asks the station, it never tells it anything
        for s in (a, b, d):
            self.assertEqual(set(s.asked), {"/api/share"})

    def test_off_and_on_while_running(self):
        a = self.start("Q1AA", mode="off")
        self.assertTrue(until(lambda: a.seen().get("state") == "off"))
        self.assertEqual((self.b.count, a.asked), (0, []))
        a.set("both", self.at)
        self.assertTrue(until(lambda: "openqtc/2/status/Q1AA" in self.b.kept))
        a.set("off", self.at)
        self.assertTrue(until(lambda: a.seen().get("state") == "off" and not self.b.kept))

    def test_it_connects_again(self):
        a = self.start("Q1AA")
        self.assertTrue(until(lambda: "openqtc/2/status/Q1AA" in self.b.kept))
        self.b.drop()
        self.assertTrue(until(lambda: self.b.count == 2 and "openqtc/2/status/Q1AA" in self.b.kept, 25))

    def test_what_a_power_cut_left_is_tidied_up(self):
        now = int(time.time())
        others = {"openqtc/2/heard/Q7GG/Q2BB": b"{}", "openqtc/2/heard/Q1AA/Q2BB": b"{}"}
        for mode in ("both", "share"):
            self.b.kept.update({"openqtc/2/heard/Q7GG/Q1AA": b"{}", "openqtc/2/bulletin/Q1AA": b"{}", "openqtc/2/heard/Q2BB/Q1AA": b"{}", **others})
            a = self.start("Q1AA", mode=mode, heard=[["Q2BB", -5, now - 60, "beacon"]])
            self.assertTrue(until(lambda: {t for t in self.b.kept if t.endswith("/Q1AA")} == {"openqtc/2/" + t for t in ("status/Q1AA", "beacon/Q1AA", "heard/Q2BB/Q1AA")}), self.b.kept)
            self.assertIn(b"beacon", self.b.kept["openqtc/2/heard/Q2BB/Q1AA"])
            a.kill()
            self.assertTrue(until(lambda: self.b.kept == others), self.b.kept)

    def test_many_neighbours_come_bit_by_bit(self):
        now = int(time.time())
        a = self.start("Q1AA", heard=[["Q%dA%c" % (i % 10, 65 + i // 10), 0, now, "beacon"] for i in range(40)])
        self.assertTrue(until(lambda: len(self.b.kept) == 42, 25), len(self.b.kept))
        at = [t for t, _, _ in self.b.log]
        self.assertGreater(at[-1] - at[0], 5)
        self.assertEqual(next(t for _, t, d in self.b.log if d), "openqtc/2/status/Q1AA")

    def test_a_wrong_password_is_tried_once(self):
        a = self.start("Q1AA", password="wrong")
        self.assertTrue(until(lambda: a.seen().get("state") == "refused"))
        self.assertIn("password", a.seen()["why"])
        time.sleep(8)
        self.assertEqual(self.b.count, 1)
        a.set("both", self.at)
        self.assertTrue(until(lambda: a.seen().get("state") == "connected"))
        self.assertNotIn("wrong", a.kill())

    def test_saving_the_same_again_tries_again(self):
        """The login was right all along, but the server only learned it later. Once connected, saving it doesn't disturb."""
        a = self.start("Q1AA", password="later")
        self.assertTrue(until(lambda: a.seen().get("state") == "refused"))
        self.b.password = "later"
        time.sleep(3)
        self.assertEqual(self.b.count, 1)
        a.set("both", self.at, password="later")
        self.assertTrue(until(lambda: a.seen().get("state") == "connected"), a.seen())
        a.set("both", self.at, password="later")
        time.sleep(4)
        self.assertEqual(self.b.count, 2)
        self.assertEqual(a.seen()["state"], "connected")

    def test_nothing_goes_out_unencrypted(self):
        a = self.start("Q1AA", server="mqtt.example.org:1883")
        self.assertTrue(until(lambda: a.seen().get("state") == "refused"))
        self.assertIn("encryption", a.seen()["why"])

    def test_encrypted_with_a_checked_certificate(self):
        d = tempfile.mkdtemp()
        cert, key = os.path.join(d, "c.pem"), os.path.join(d, "k.pem")
        conf = os.path.join(d, "o.cnf")
        with open(conf, "w") as f:
            f.write("[req]\ndistinguished_name=n\nx509_extensions=e\nprompt=no\n[n]\nCN=localhost\n[e]\nsubjectAltName=DNS:localhost\nbasicConstraints=critical,CA:TRUE\n")
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", key, "-out", cert, "-days", "2", "-config", conf], check=True, capture_output=True)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(cert, key)
        b = Broker(ctx)
        try:
            at = "localhost:%d" % b.port
            good = self.start("Q1AA", server=at, tls="yes", env={"SSL_CERT_FILE": cert})
            self.assertTrue(until(lambda: "openqtc/2/status/Q1AA" in b.kept), good.seen())
            n = b.count
            bad = self.start("Q2BB", server=at, tls="yes")
            self.assertTrue(until(lambda: bad.seen().get("state") == "trouble"))
            self.assertIn("certificate", bad.seen()["why"])
            self.assertEqual(b.count, n, "the login went to a server that wasn't checked")
        finally:
            b.stop()
            shutil.rmtree(d)

    def test_a_log_goes_only_to_who_looks(self):
        now = int(time.time())
        l = [[now - 50 + i, "in", -5, "line %d" % i] for i in range(30)]
        # one left over from a crash is taken back when the log isn't shared any more
        self.b.publish("openqtc/2/log/Q4DD", b'{"t":1,"lines":[]}', 1)
        a, b, c, d = self.start("Q1AA", log=l), self.start("Q2BB"), self.start("Q3CC", mode="view"), self.start("Q4DD", log=None)
        self.assertTrue(until(lambda: b.calls() == ["Q1AA", "Q4DD"] and c.calls() == ["Q1AA", "Q2BB", "Q4DD"]))
        self.assertTrue(until(lambda: "openqtc/2/log/Q1AA" in self.b.kept and "openqtc/2/log/Q4DD" not in self.b.kept))
        flags = lambda s: {x["s"]["call"]: x["s"]["log"] for x in s.seen()["stations"]}
        self.assertEqual(flags(c), {"Q1AA": True, "Q2BB": False, "Q4DD": False})
        topics = lambda: [t for v in self.b.subs.values() for t in v if "/log/" in t]
        self.assertEqual((topics(), c.seen()["log"]), ([], None))

        def look(s, who):
            with open(os.path.join(s.dir, "looking"), "w") as f:
                f.write(who)
        look(c, "Q1AA")
        self.assertTrue(until(lambda: (c.seen()["log"] or {}).get("lines") == l), c.seen()["log"])
        self.assertEqual((topics(), b.seen()["log"], c.seen()["log"]["call"]), (["openqtc/2/log/Q1AA"], None, "Q1AA"))
        # not a call sign, and one's own
        look(b, "+")
        look(d, "Q4DD")
        # new lines are added to those we have, also when the oldest have left the list, and when a line comes twice
        time.sleep(2)
        self.assertEqual(topics(), ["openqtc/2/log/Q1AA"])
        more = l + [[now, "out", None, "same"], [now, "out", None, "same"]]
        for x in (more[10:], more[10:] + [[now + 1, "info", None, "a\nb<i>"]], [[now + 5, "info", None, "later"]]):
            self.b.publish("openqtc/2/log/Q1AA", json.dumps({"t": now, "lines": x}).encode(), 1)
        want = more + [[now + 1, "info", None, "ab<i>"], [now + 5, "info", None, "later"]]
        self.assertTrue(until(lambda: c.seen()["log"]["lines"] == want), c.seen()["log"])
        # nonsense adds nothing
        for x in (b"{", b"[]", {"lines": 5}, {"lines": [1, ["x", "in", 1, "y"], [now, "up", 1, "y"], [now, "in", 1, 7], [now + 9e5, "in", 1, "y"]]}):
            self.b.publish("openqtc/2/log/Q1AA", x if isinstance(x, bytes) else json.dumps(x).encode(), 1)
        time.sleep(1.5)
        self.assertEqual(c.seen()["log"]["lines"], want)
        # the page looks at another one, then at none
        look(c, "Q2BB")
        self.assertTrue(until(lambda: topics() == ["openqtc/2/log/Q2BB"]))
        self.assertEqual(c.seen()["log"], {"call": "Q2BB", "lines": []})
        os.utime(os.path.join(c.dir, "looking"), (now - 100, now - 100))
        self.assertTrue(until(lambda: c.seen()["log"] is None and not topics()))
        # switched off: the server forgets it
        a.say = dict(a.say, log=None)
        self.assertTrue(until(lambda: "openqtc/2/log/Q1AA" not in self.b.kept))

    def test_nonsense_from_others(self):
        c = self.start("Q3CC", mode="view")
        self.assertTrue(until(lambda: c.seen().get("state") == "connected"))
        now = int(time.time())
        ok = {"t": now}

        def tell(topic, d):
            self.b.publish("openqtc/2/" + topic, d if isinstance(d, bytes) else json.dumps(d).encode(), 1)
        st = "status/Q6FF"
        tell(st, b"\xff\xfe{")
        tell(st, b"[" * 5000)
        tell(st, [1])
        tell(st, dict(ok, t=now + 90000))       # from the future
        tell(st, dict(ok, t=now - 90000))       # long gone
        tell(st, dict(ok, x="y" * 9000))
        tell("status/<b>1A", ok)
        tell("status/Q8HH\n", ok)
        tell("heard/Q1AA/Q7GG", dict(ok, db=1))  # without a status: not on the air
        tell("status/Q5EE", dict(ok, grid="<img>", ver="1\n2", band=7, khz=True, on="yes", secret="x", by={"a": 1}, wait=[["Q1AA", -1, 0, now], ["Q1AA", 1, 0, now]] * 40))
        tell("beacon/Q5EE", dict(t="x", next="soon"))
        tell("bulletin/Q5EE", dict(t=now + 9000))
        for call, d in (("Q1AA", dict(ok, db=float("nan"))), ("Q2BB", dict(ok, db="5")), ("<i>1A", dict(ok, db=5)), ("Q3CC", {"db": 5}), ("Q4DD", dict(ok, db=5, type="<b>")), ("Q9JJ", {"t": now - 80000, "db": 1})):
            tell("heard/%s/Q5EE" % call, d)
        self.assertTrue(until(lambda: c.calls() == ["Q5EE"]), c.seen())
        time.sleep(1.5)
        self.assertEqual(c.calls(), ["Q5EE"])
        s = c.seen()["stations"][0]["s"]
        self.assertEqual({k: s[k] for k in ("grid", "ver", "band", "khz", "on", "next", "last", "bulletin", "by", "heard")},
                         {"grid": None, "ver": None, "band": None, "khz": None, "on": False, "next": None, "last": None, "bulletin": None, "by": [], "heard": [["Q4DD", 5, now, ""]]})
        self.assertEqual(len(s["wait"]), 25)
        self.assertNotIn("secret", s)
        # floods: one station's reports, stations that are nowhere, and made-up stations
        many = ["Q%dA%c%c" % (i % 10, 65 + i // 10 % 26, 65 + i // 260) for i in range(700)]
        for x in many:
            tell("heard/%s/Q5EE" % x, dict(ok, db=1))
        for x in many:
            tell("heard/Q1AA/" + x, dict(ok, db=1))
        for x in many:
            tell("status/" + x, ok)
        self.assertTrue(until(lambda: len(c.calls()) == share.MOST), len(c.calls()))
        self.assertEqual(len(next(s for s in c.seen()["stations"] if s["s"]["call"] == "Q5EE")["s"]["heard"]), share.EACH)


if __name__ == "__main__":
    unittest.main()
