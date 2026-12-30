#!/usr/bin/env python3
"""Lets OpenQTC and Xara control a radio that has its own serial protocol instead of CAT.

It answers like Hamlib's rigctld on 127.0.0.1:4532. Nothing to install: Python 3 on Linux or a Mac.

OpenQTC starts it by itself when my-station.conf says  rigctld = 127.0.0.1:4532  and nothing answers there: with
tune = no  as --fixed below, on the home frequency and the  port  of my-station.conf, otherwise with what --setup saved.
Only for other programs, or to watch it, start it yourself:

  openqtc-station adapter --setup                asks a few questions, tests the radio, saves the answers
  openqtc-station adapter                        runs with the saved answers; leave it running
  openqtc-station adapter --pretend              try it without a radio
  openqtc-station adapter --fixed 7102.75 /dev/ttyUSB0      no radio control: the Digirig only keys, by RTS

With --fixed you set the radio to that frequency by hand and leave it there, and put  tune = no  in
my-station.conf. Beacons and messages up to 150 characters work. Bulletins and direct links need another channel: they don't.

Setup is for protocols made of plain text, such as  FREQ 7102750 . If yours is binary or has checksums, fill in the
functions of MyRadio below instead, and start it with your port:  openqtc-station adapter /dev/ttyUSB0

In my-station.conf:   rigctld = 127.0.0.1:4532
                      mode    = USB         (FM for the FM bands)

FIRST START INTO A DUMMY LOAD: opening a serial port can raise RTS for a moment, which keys a Digirig."""
import array, fcntl, glob, json, os, re, select, signal, socketserver, sys, termios, threading, time

SPEED = 38400        # your radio's serial speed
MODE = "USB"         # what the radio is in; the same as  mode  in my-station.conf
LONGEST = 60         # seconds: never key longer than this
SAVED = os.path.splitext(os.path.abspath(__file__))[0] + ".json"        # what --setup found out
HOME = os.path.join(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), "OpenQTC")
if os.path.isdir(HOME) and (os.path.exists(HOME + "/openqtc-rig-adapter.json") or not os.path.exists(SAVED)): SAVED = HOME + "/openqtc-rig-adapter.json"


class MyRadio:
    """>>> Yours to fill in. self.link.ask(bytes, until) sends bytes and returns the answer up to `until`."""
    def __init__(self, link): self.link = link; self.hz = 0

    def set_frequency(self, hz):
        # example:  self.link.ask(b"FREQ %d\n" % hz, b"\n")
        raise NotImplementedError("set_frequency")

    def get_frequency(self):
        # Ask the radio if you can: then a turned dial is noticed, and OpenQTC stops transmitting.
        # If it can't tell, return self.hz (the last one set).
        # example:  return int(self.link.ask(b"FREQ?\n", b"\n"))
        raise NotImplementedError("get_frequency")

    def key(self, on):
        # The Digirig keys with RTS. For a command instead:  self.link.ask(b"TX\n" if on else b"RX\n", b"\n")
        self.link.rts(on)


class PretendRadio(MyRadio):
    def set_frequency(self, hz): pass
    def get_frequency(self): return self.hz or 7000000
    def key(self, on): pass


class FixedRadio(MyRadio):
    """No control of the frequency: it says where the radio was put by hand, and refuses to go anywhere else."""
    def __init__(self, link, hz): super().__init__(link); self.hz = self.home = hz
    def set_frequency(self, hz):
        if abs(hz - self.home) > 25: raise OSError(f"can't go to {hz / 1000:.2f} kHz: the radio stays on {self.home / 1000:.2f}")
    def get_frequency(self): return self.home
    def key(self, on):
        if self.link: self.link.rts(on)


class Link:
    """The serial port, with nothing but the standard library."""
    def __init__(self, port, speed=None):
        self.fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK); self.rts(False); self.dtr(False)
        a = termios.tcgetattr(self.fd); s = getattr(termios, f"B{speed or SPEED}")
        a[0] = a[1] = a[3] = 0; a[2] = termios.CS8 | termios.CREAD | termios.CLOCAL; a[4] = a[5] = s       # raw, 8N1
        termios.tcsetattr(self.fd, termios.TCSANOW, a); self.rts(False); self.dtr(False)
    def line(self, which, on): fcntl.ioctl(self.fd, termios.TIOCMBIS if on else termios.TIOCMBIC, array.array("i", [which]))
    def rts(self, on): self.line(termios.TIOCM_RTS, on)
    def dtr(self, on): self.line(termios.TIOCM_DTR, on)
    def talk(self, data, first=0.6, quiet=0.1):
        """Sends, and returns all that comes back until it is quiet for a moment."""
        termios.tcflush(self.fd, termios.TCIFLUSH); os.write(self.fd, data); got = b""
        while select.select([self.fd], [], [], quiet if got else first)[0]:
            d = os.read(self.fd, 256)
            if not d or len(got) > 4096: break
            got += d
        return got
    def ask(self, data, until=None, secs=0.6):
        termios.tcflush(self.fd, termios.TCIFLUSH); os.write(self.fd, data)
        got, end = b"", time.time() + secs
        while until and until not in got:
            if not select.select([self.fd], [], [], max(0, end - time.time()))[0]: raise OSError(f"no answer to {data!r}")
            got += os.read(self.fd, 256)
        return got.split(until)[0].strip() if until else b""


def raw(text):
    r"""Text as typed, with \r \n \x1b and the like, to bytes."""
    return re.sub(rb"\\(r|n|t|\\|x[0-9a-fA-F]{2})", lambda m: bytes([int(m[1][1:], 16)]) if m[1][:1] == b"x" else {b"r": b"\r", b"n": b"\n", b"t": b"\t"}.get(m[1], b"\\"), text.encode())

def numbers(b): return [float(x) for x in re.findall(r"\d+(?:\.\d+)?", b.decode("latin1"))]

def filled(text, hz):
    """The command with the frequency in it; {dots} is 7.102.75"""
    return text.format(hz=hz, khz=hz / 1000, mhz=hz / 1e6, dots=f"{hz // 1000000}.{hz // 1000 % 1000:03d}.{hz % 1000 // 10:02d}")

def shown_as(b):
    """Hz in the last  freq: 7.102.75  (or 7102.75, 7.10275, 7102750) of a screen; 0 = unreadable, None = not there."""
    m = re.findall(r"freq[^\d\r\n]{0,12}([\d.]+)", re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", b.decode("latin1")), re.I)
    if not m: return None
    t = m[-1].strip("."); d = re.fullmatch(r"(\d{1,3})\.(\d{3})\.(\d{2,3})", t)
    if d: return int(d[1]) * 1000000 + int(d[2]) * 1000 + int(d[3].ljust(3, "0"))
    try: v = float(t)
    except ValueError: return 0
    return round(v * (1e6 if v < 1000 else 1000 if v < 1e6 else 1))


class TextRadio(MyRadio):
    """A radio as described in --setup: commands, or the keys of a menu."""
    lost = False; trying = False                             # trying: in --setup, when it isn't known yet what comes back
    def __init__(self, link, c): super().__init__(link); self.c, self.end = c, raw(c["end"])
    def send(self, text, first=0.6, quiet=0.1):
        *before, last = text.split("\\p")                  # \p = wait a moment, for menus
        for p in before: self.link.talk(raw(p), 0.15)
        return self.link.talk(raw(last) + self.end, first, quiet)
    def set_frequency(self, hz):
        self.lost = True                                     # until it is certain: then nothing is transmitted
        slow = self.trying or self.c.get("screen")             # a menu can take a moment to draw its screen again
        a = self.send(filled(self.c["set"], hz), 0.6 if slow else 0.25, 0.4 if slow else 0.1); self.answer = a
        if self.c.get("screen") and abs((shown_as(a) or 0) - hz) > 25: raise OSError(f"the screen doesn't show {hz / 1000:.2f} kHz: {a[-120:]!r}")
        self.lost = False
    def get_frequency(self):
        if not self.c["get"]:
            if self.lost: raise OSError("the last change of frequency failed. Look at the radio, set it by hand, and start again")
            return self.hz
        a = self.send(self.c["get"]); n = numbers(a)
        if len(n) <= self.c["nth"]: raise OSError(f"no frequency in the answer {a!r}")
        return round(n[self.c["nth"]] * self.c["times"])
    def key(self, on):
        if self.c["ptt"] == "RTS": self.link.rts(on)
        elif self.c["ptt"] == "DTR": self.link.dtr(on)
        else: self.send(self.c["tx"] if on else self.c["rx"], 0.1)


class Stop(Exception): pass

def ask(q, other="", ok=lambda a: True, why="That doesn't fit. Once more:"):
    while True:
        a = input(f"{q}{f' [{other}]' if other else ''}: ").strip() or other
        if ok(a): return a
        print(why)
def yes(q, other="n"): return ask(q + " (y/n)", other, lambda a: a.lower() in ("y", "n", "yes", "no"), "Please answer y or n.").lower()[0] == "y"
def number(a):
    try: return float(a) > 0
    except ValueError: return False

def setup():
    print("""
This sets up the adapter for a radio with its own text commands. Enter takes the answer in [brackets], Ctrl-C stops.

BEFORE YOU GO ON: connect a dummy load, or turn the power all the way down. Opening the port can key a Digirig for a moment.
""")
    if not yes("Is the radio on, with a dummy load or no power?"): raise Stop("Come back when it is.")
    P = sorted(glob.glob("/dev/serial/by-id/*")) or sorted(glob.glob("/dev/ttyUSB*") + glob.glob("/dev/ttyACM*"))
    P += [p for p in sorted(glob.glob("/dev/cu.*")) if not re.search("Bluetooth|debug|wlan", p)]
    print("\n1. The serial port"); [print(f"   {i}  {p}") for i, p in enumerate(P, 1)]
    if not P: print("   None found. Is the cable plugged in? You can also type a port.")
    a = ask("   Number, or the port itself", "1" if len(P) == 1 else "", lambda a: a.startswith("/dev/") or a.isdigit() and 1 <= int(a) <= len(P))
    c = {"port": a if a.startswith("/") else P[int(a) - 1]}
    c["speed"] = int(ask("   Speed", "38400", lambda a: a.isdigit() and hasattr(termios, "B" + a), "Not a usual speed, such as 9600, 38400 or 115200."))
    try: link = Link(c["port"], c["speed"])
    except PermissionError: raise Stop(f"No permission for {c['port']}. On Linux:  sudo usermod -aG dialout $USER  then log out and in.")
    except OSError as e: raise Stop(f"{c['port']} doesn't open: {e}. Does another program use it?")
    c.update(ptt="RTS", tx="", rx=""); radio = TextRadio(link, {**c, "end": ""})
    try:
        print("\n2. How a command ends\n   1  line feed (\\n)\n   2  carriage return (\\r)\n   3  both (\\r\\n)\n   4  nothing more than what you type")
        c["end"] = {"1": "\\n", "2": "\\r", "3": "\\r\\n", "4": ""}[ask("   Number", "1", lambda a: a in ("1", "2", "3", "4"))]
        shown = lambda: float(ask("   What frequency does the radio show now, in kHz? (such as 7102.75)", "", number)) * 1000
        print("\n3. Reading the frequency. Type the command as you would send it, such as  FREQ?  . Just Enter if there is none.")
        c["get"] = ask("   Command"); c["nth"] = 0; c["times"] = 1; now = shown()
        while c["get"]:
            radio = TextRadio(link, c); a = radio.send(c["get"]); print(f"   The radio answered {a!r}" if a else "   No answer.")
            f = [(i, t) for i, n in enumerate(numbers(a)) for t in (1, 1000, 1e6, 10, 100) if abs(n * t - now) < 100]
            if f: c["nth"], c["times"] = f[-1]; print(f"   Good: that is {now / 1000:.2f} kHz."); break
            print("   I don't find the shown frequency in that. Check the speed, how a command ends, and the command.")
            c["get"] = ask("   Command again (just Enter: go on without reading)")
            if c["get"]: now = shown()
        if not c["get"]: print("   Without reading, nobody notices when you turn the dial: leave it alone while OpenQTC transmits.")
        print("\n4. Setting the frequency. Write {hz}, {khz} or {mhz} where the number goes, such as  FREQ {hz}  .\n   With digits: {hz:011d} = eleven digits, {khz:.2f} = two decimals, {dots} = 7.102.75\n   For a menu, the keys: \\t is Tab, \\r is Enter, \\p waits a moment. Such as  \\t\\p\\t\\p\\t\\p\\r\\p{dots}")
        def fits(a):
            try: return filled(a, 7102750) != a
            except (ValueError, KeyError, IndexError): return False
        while True:
            c["set"] = ask("   Command", "", fits, "It needs {hz}, {khz}, {mhz} or {dots} in it."); radio = TextRadio(link, c); radio.trying = True; to = int(now) + 1000
            print(f"   Trying {to / 1000:.2f} kHz."); radio.set_frequency(to); radio.hz = to; time.sleep(0.3)
            if c["get"]: is_ = radio.get_frequency(); good = abs(is_ - to) <= 25; print(f"   The radio says {is_ / 1000:.2f} kHz.")
            else:
                print(f"   It answered {radio.answer[-200:]!r}"); see = shown_as(radio.answer)
                good = yes(f"   Does the radio show {to / 1000:.2f} kHz, and is nothing else changed?")
                if good and see is not None and abs(see - to) <= 25: c["screen"] = True; print("   Its screen says so too. From now on that is checked at every change.")
                elif good: print("   Its answer has no  freq: ...  to check. So a failed change goes unnoticed: watch the radio.")
                if not good: print(f"   Set the radio back to {now / 1000:.2f} kHz by hand, and leave the menu where you found it."); yes("   Done?", "y"); continue
            try: radio.set_frequency(int(now))
            except OSError as e: print(f"   The way back failed: {e}\n   So it doesn't work twice in a row. Does the menu start somewhere else after a change?"); c.pop("screen", None); yes("   Radio set back by hand?", "y"); continue
            if good: print(f"   Good. It is back on {now / 1000:.2f} kHz."); break
            print("   That didn't work, or not to within 25 Hz. Try the command once more.")
        print("\n5. Keying the transmitter\n   1  RTS line (a Digirig)\n   2  DTR line\n   3  commands")
        while True:
            c["ptt"] = {"1": "RTS", "2": "DTR", "3": "command"}[ask("   Number", "1", lambda a: a in ("1", "2", "3"))]
            if c["ptt"] == "command": c["tx"] = ask("   Command to transmit", "", bool); c["rx"] = ask("   Command to receive", "", bool)
            radio = TextRadio(link, c)
            if not yes("   Test it? This TRANSMITS for one second. Is the dummy load on?"): print("   Not tested."); break
            try: radio.key(True); time.sleep(1)
            finally: radio.key(False)
            if yes("   Did it transmit, and stop again?"): break
            if not yes("   Try another way?", "y"): print("   Saved as it is, but not working yet."); break
        c["mode"] = ask("\n6. The radio's mode, as OpenQTC should call it", "USB", str.isalnum)
    finally:
        try: radio.key(False)
        finally: link.rts(False); link.dtr(False); os.close(link.fd)
    with open(SAVED, "w") as f: json.dump(c, f, indent=1)
    print(f"""
Saved in {SAVED}

These lines belong in my-station.conf (radio, port, speed and ptt there then don't count):
   rigctld = 127.0.0.1:4532
   mode    = {c['mode']}

Then:   openqtc-station check      OpenQTC starts the adapter by itself""")


class Rig:
    def __init__(self, radio): self.radio, self.lock, self.keyed, self.who = radio, threading.RLock(), 0.0, None
    def key(self, on, who=None):
        with self.lock:
            self.radio.key(on)
            if on != bool(self.keyed): print(time.strftime("%H:%M:%S"), "KEYED" if on else f"un-keyed after {time.time() - self.keyed:.1f} s", flush=True)
            self.keyed, self.who = (self.keyed or time.time(), who) if on else (0.0, None)
    def answer(self, line, who):
        global MODE
        w = line.split(); c = w[0].lstrip("\\") if w else ""
        with self.lock:
            if c in ("f", "get_freq"): return f"{int(self.radio.get_frequency())}\n"
            if c in ("m", "get_mode"): return f"{MODE}\n0\n"
            if c in ("t", "get_ptt"): return f"{int(bool(self.keyed))}\n"
            if c in ("F", "set_freq"):
                if self.keyed: return "RPRT -9\n"                       # never tune while transmitting
                hz = int(float(w[1])); self.radio.set_frequency(hz); self.radio.hz = hz
                print(time.strftime("%H:%M:%S"), f"tuned to {hz / 1000:.2f} kHz", flush=True); return "RPRT 0\n"
            if c in ("M", "set_mode") and isinstance(self.radio, FixedRadio): MODE = w[1]; return "RPRT 0\n"       # set by hand
            if c in ("M", "set_mode"): return "RPRT 0\n" if w[1] == MODE else "RPRT -1\n"
            if c in ("T", "set_ptt"): self.key(w[1] != "0", who); return "RPRT 0\n"
        return "RPRT -11\n"                                              # not available


def serve(rig, port):
    class Client(socketserver.StreamRequestHandler):
        def handle(self):
            try:
                for l in self.rfile:
                    l = l.decode(errors="replace").strip()
                    if l in ("q", "\\quit"): break
                    try: a = rig.answer(l, self)
                    except (OSError, ValueError, IndexError, NotImplementedError) as e: print("trouble:", type(e).__name__, e, flush=True); a = "RPRT -5\n"
                    self.wfile.write(a.encode())
            except OSError: pass
            finally:
                if rig.who is self: print("the program that keyed has gone", flush=True); rig.key(False)
    class Server(socketserver.ThreadingTCPServer): allow_reuse_address = daemon_threads = True
    def watch():
        while True:
            time.sleep(0.5)
            try:
                if rig.keyed and time.time() - rig.keyed > LONGEST: print(f"keyed for {LONGEST} s: stopped", flush=True); rig.key(False)
            except OSError as e: print("trouble:", e, flush=True)
    threading.Thread(target=watch, daemon=True).start()
    with Server(("127.0.0.1", port), Client) as s: print(f"ready on 127.0.0.1:{port}", flush=True); s.serve_forever()


if __name__ == "__main__":
    a = sys.argv[1:]; port = int(a.pop(a.index("--port") + 1)) if "--port" in a else 4532
    a = [x for x in a if x != "--port"]
    if a == ["--setup"]:
        try: setup()
        except (KeyboardInterrupt, EOFError): print("\nStopped. Nothing was saved.")
        except (Stop, OSError) as e: sys.exit(f"\n{e}\nNothing was saved.")
        sys.exit()
    fixed = None
    if "--fixed" in a:
        i = a.index("--fixed")
        try: fixed = round(float(a[i + 1]) * 1000)
        except (IndexError, ValueError): fixed = 0
        del a[i:i + 2]
        if not 1_800_000 <= fixed <= 450_000_000 or len(a) != 1: sys.exit("Such as:  --fixed 7102.75 /dev/ttyUSB0    (kHz, then the Digirig's port)")
    if not a and not os.path.exists(SAVED): sys.exit(__doc__ + "\nNothing is set up yet. Start with:  --setup")
    if len(a) > 1 or a and a[0] != "--pretend" and not a[0].startswith("/dev/"): sys.exit(__doc__)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    try:
        if fixed:
            radio = FixedRadio(None if a[0] == "--pretend" else Link(a[0]), fixed)
            if 145e6 <= fixed < 148e6 or fixed >= 438e6: MODE = "FM"
            print(f"No radio control. Set the radio to {fixed / 1000:.2f} kHz {MODE} by hand and leave it there.", flush=True)
        elif not a: c = json.load(open(SAVED)); MODE = c["mode"]; radio = TextRadio(Link(c["port"], c["speed"]), c)
        else: radio = PretendRadio(None) if a[0] == "--pretend" else MyRadio(Link(a[0]))
    except (OSError, ValueError, KeyError) as e: sys.exit(f"{e}\nIs the cable plugged in? Does another program use the port? Otherwise run --setup again.")
    rig = Rig(radio)
    try: serve(rig, port)
    except KeyboardInterrupt: pass
    except OSError as e: print(f"port {port}: {e}. Does rigctld or another adapter run already?")
    finally: rig.radio.key(False)
