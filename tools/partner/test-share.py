#!/usr/bin/env python3
"""Tests openqtc-share.py with a pretend MQTT server and pretend stations, all in this computer. python3 test-share.py"""
import http.server, importlib.util, json, os, shutil, socket, ssl, struct, subprocess, sys, tempfile, threading, time, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
PROG = os.path.join(HERE, "openqtc-share.py")
spec = importlib.util.spec_from_file_location("share", PROG)
share = importlib.util.module_from_spec(spec)
spec.loader.exec_module(share)


class Broker:
    """Logins, kept messages, last wills and one-level wildcards."""

    def __init__(self, tls=None):
        self.kept, self.subs, self.count, self.log, self.conns = {}, {}, 0, [], {}
        self.lock = threading.RLock()
        self.l = socket.create_server(("127.0.0.1", 0))
        self.port, self.tls = self.l.getsockname()[1], tls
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
                    if (login, pw) != ("tester", "pässword"):
                        s.sendall(b"\x20\2\0\5")
                        will = None
                        return
                    self.conns[name] = s
                    s.sendall(b"\x20\2\0\0")
                elif k == 0x82:
                    t, _ = word(2)
                    s.sendall(b"\x90\3" + b[:2] + b"\0")
                    with self.lock:
                        self.subs[s] = t
                        for topic, d in self.kept.items():
                            self.give(s, topic, d)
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

    def give(self, s, t, d):
        if t.rsplit("/", 1)[0] + "/+" == self.subs.get(s):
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
        self.say = dict({"v": 1, "call": call, "grid": "EM00", "ver": "0.1.0-beta.8", "band": "40m", "khz": 7102.75, "on": True, "alone": False, "test": False,
                         "next": int(time.time()) + 600, "last": None, "heard": [], "by": [], "wait": []}, **more)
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
        a = self.start("Q1AA", heard=[["Q2BB", -5, now - 60]], by=[["Q2BB", 3]], wait=[["Q3CC", 1, 2, now - 7200]])
        b = self.start("Q2BB")
        c = self.start("Q3CC", mode="view")
        d = self.start("Q4DD", mode="share")
        self.assertTrue(until(lambda: c.calls() == ["Q1AA", "Q2BB", "Q4DD"] and a.calls() == ["Q2BB", "Q4DD"]), (a.seen(), c.seen()))
        # who only looks tells nothing, who only shares sees nothing
        self.assertTrue(until(lambda: d.seen().get("state") == "connected"))
        self.assertEqual(d.calls(), [])
        self.assertNotIn("openqtc/1/Q3CC", self.b.kept)
        self.assertEqual(c.asked, [])
        s = c.seen()["stations"][0]["s"]
        self.assertEqual((s["heard"], s["by"], s["wait"], s["khz"], s["next"]), ([["Q2BB", -5, now - 60]], [["Q2BB", 3]], [["Q3CC", 1, 2, now - 7200]], 7102.75, a.say["next"]))
        # transmitting off is told within seconds, other changes at most once a minute
        a.say = dict(a.say, on=False, next=None)
        self.assertTrue(until(lambda: c.seen()["stations"][0]["s"]["on"] is False))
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
        self.assertEqual(list(self.b.kept), ["openqtc/1/Q4DD"])
        # the helper only ever asks the station, it never tells it anything
        for s in (a, b, d):
            self.assertEqual(set(s.asked), {"/api/share"})

    def test_off_and_on_while_running(self):
        a = self.start("Q1AA", mode="off")
        self.assertTrue(until(lambda: a.seen().get("state") == "off"))
        self.assertEqual((self.b.count, a.asked), (0, []))
        a.set("both", self.at)
        self.assertTrue(until(lambda: "openqtc/1/Q1AA" in self.b.kept))
        a.set("off", self.at)
        self.assertTrue(until(lambda: a.seen().get("state") == "off" and not self.b.kept))

    def test_it_connects_again(self):
        a = self.start("Q1AA")
        self.assertTrue(until(lambda: "openqtc/1/Q1AA" in self.b.kept))
        self.b.drop()
        self.assertTrue(until(lambda: self.b.count == 2 and "openqtc/1/Q1AA" in self.b.kept, 25))

    def test_a_wrong_password_is_tried_once(self):
        a = self.start("Q1AA", password="wrong")
        self.assertTrue(until(lambda: a.seen().get("state") == "refused"))
        self.assertIn("password", a.seen()["why"])
        time.sleep(8)
        self.assertEqual(self.b.count, 1)
        a.set("both", self.at)
        self.assertTrue(until(lambda: a.seen().get("state") == "connected"))
        self.assertNotIn("wrong", a.kill())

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
            self.assertTrue(until(lambda: "openqtc/1/Q1AA" in b.kept), good.seen())
            n = b.count
            bad = self.start("Q2BB", server=at, tls="yes")
            self.assertTrue(until(lambda: bad.seen().get("state") == "trouble"))
            self.assertIn("certificate", bad.seen()["why"])
            self.assertEqual(b.count, n, "the login went to a server that wasn't checked")
        finally:
            b.stop()
            shutil.rmtree(d)

    def test_nonsense_from_others(self):
        c = self.start("Q3CC", mode="view")
        self.assertTrue(until(lambda: c.seen().get("state") == "connected"))
        now = int(time.time())
        ok = {"v": 1, "call": "Q5EE", "t": now}

        def tell(call, d):
            self.b.publish("openqtc/1/" + call, d if isinstance(d, bytes) else json.dumps(d).encode(), 1)
        tell("Q6FF", b"\xff\xfe{")
        tell("Q6FF", b"[" * 5000)
        tell("Q6FF", dict(ok, call="Q7GG"))                     # in someone else's name
        tell("Q6FF", dict(ok, call="Q6FF", v=2))
        tell("Q6FF", dict(ok, call="Q6FF", t=now + 90000))      # from the future
        tell("Q6FF", dict(ok, call="Q6FF", t=now - 90000))      # long gone
        tell("Q6FF", dict(ok, call="Q6FF", x="y" * 9000))
        tell("<b>1A", dict(ok, call="<b>1A"))
        tell("Q8HH\n", dict(ok, call="Q8HH\n"))
        tell("Q5EE", dict(ok, grid="<img>", ver="1\n2", band=7, khz=True, on="yes", next="soon", secret="x",
                          heard=[["Q1AA", float("nan"), now], ["Q1AA", 5, now], ["Q1AA", 5], "x", ["<i>1A", 5, now]], by={"a": 1}, wait=[["Q1AA", -1, 0, now], ["Q1AA", 1, 0, now]] * 40))
        self.assertTrue(until(lambda: c.calls() == ["Q5EE"]), c.seen())
        time.sleep(1.5)
        self.assertEqual(c.calls(), ["Q5EE"])
        s = c.seen()["stations"][0]["s"]
        self.assertEqual({k: s[k] for k in ("grid", "ver", "band", "khz", "on", "next", "by", "heard")}, {"grid": None, "ver": None, "band": None, "khz": None, "on": False, "next": None, "by": [], "heard": [["Q1AA", 5, now]]})
        self.assertEqual(len(s["wait"]), 25)
        self.assertNotIn("secret", s)
        # a flood of made-up stations
        for i in range(700):
            c1 = "Q%dA%c%c" % (i % 10, 65 + i // 10 % 26, 65 + i // 260)
            tell(c1, dict(ok, call=c1))
        self.assertTrue(until(lambda: len(c.calls()) == share.MOST))


if __name__ == "__main__":
    unittest.main()
