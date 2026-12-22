#!/usr/bin/env python3
"""Compares the APRS reader with yaesu-netradio's on made-up and damaged packets.
aprs.py <folder with ft897_aprs.py> <built examples/aprs>"""
import random, subprocess, sys
sys.path.insert(0, sys.argv[1])
import ft897_aprs as A
R = random.Random(5); N = 40000
PR = "".join(chr(c) for c in range(33, 125))
def b91(n): return "".join(R.choice(PR[:90]) for _ in range(n))
def pos():
    f = lambda w, m: f"{R.randint(0, m):0{w}d}{R.randint(0, 59):02d}.{R.randint(0, 99):02d}"
    return f(2, 90) + R.choice("NS") + R.choice("/\\1Az.") + f(3, 180) + R.choice("EW") + R.choice(">-_k#&[")
def wx(): return R.choice(["", "220/004", ".../...", "c220s004"]) + "".join(R.choice(["g005", "t077", "t-05", "r000", "p012", "P003", "h50", "h00", "b10132", "g...", "L123", "s012", "#044"]) for _ in range(R.randint(0, 6))) + R.choice(["", ".DsVP", "eMB", " hello"])
def cm(): return "".join(R.choice(["", "088/036", "000/000", "/A=001234", "/A=-00012", "!W12!", "!wa}!", "|ss1122|", "  two  spaces ", "146.520MHz", "test", "PHG5132"]) for _ in range(3))
def comp(): return R.choice("/\\A") + b91(8) + R.choice(">_-") + R.choice([" ", b91(1)]) + b91(2)
def one():
    k = R.randint(0, 12); dst = "APRS"
    if k < 3: i = R.choice("!=") + pos() + cm()
    elif k == 3: i = "@092345z" + pos() + wx()
    elif k == 4: i = "!" + comp() + R.choice([cm(), wx()])
    elif k == 5: dst = "".join(R.choice("0123456789ABJKLPQRXYZ") for _ in range(6)); i = R.choice("`'") + "".join(chr(R.randint(38, 126)) for _ in range(6)) + R.choice(">[k") + R.choice("/\\") + R.choice(["]", ">", ""]) + cm()
    elif k == 6: i = ":" + R.choice(["N0CALL", "BLN1", "NWS-WARN", "Q1XYZ-12"]).ljust(9) + ":" + R.choice(["hello", "ack12", "rejA}", "ack toolong", "text{42", "a{b{7}", "x{123456"])
    elif k == 7: i = ">" + cm()
    elif k == 8: i = ";" + R.choice(["LEADER", "145.170"]).ljust(9) + R.choice("*_") + "092345z" + R.choice([pos(), comp()]) + cm()
    elif k == 9: i = ")" + R.choice(["AID #2", "abc", "ab", "0123456789"]) + R.choice("!_") + pos() + cm()
    elif k == 10: i = "_10090556" + wx()
    elif k == 11: i = "}Q9ZZZ>APRS,TCPIP:" + "!" + pos() + cm()
    else: i = R.choice(["", "T#005,199", "$GPRMC,1", "?APRS?", "{x"])
    if R.random() < .3 and i:                       # damaged on the way
        for _ in range(R.randint(1, 3)):
            j = R.randrange(len(i)); i = R.choice([i[:j], i[:j] + chr(R.randint(32, 126)) + i[j + 1:], i[:j] + i[j + 1:]]) or "x"
    return f"Q1ABC-7>{dst},WIDE1-1*:{i}" if i else None
lines = [x for x in (one() for _ in range(N)) if x]
def show(l):
    q = A.parse(A.parse_tnc2(l)); g = q.get
    m = lambda k: "" if g(k) is None else str(g(k))
    w = " ".join(sorted(f"{k}={v:.2f}" for k, v in (g("wx") or {}).items()))
    text = m("text") if g("kind") in ("message", "bulletin", "status") else m("comment")
    return [m("kind"), f"{q['lat'] + 0.0:.5f},{q['lon'] + 0.0:.5f}" if "lat" in q else "", m("table") + m("sym") if "sym" in q else "", m("name"), m("to"), m("msgno"), text,
            f"{q['course']:.0f},{q['speed']:.0f}" if g("course") is not None else "", w]
out = subprocess.run([sys.argv[2]], input="\n".join(lines).encode("latin-1"), capture_output=True, check=True).stdout.decode().splitlines()
assert len(out) == len(lines), (len(out), len(lines))
import ast, collections
bad = wx_bad = 0; kinds = collections.Counter()
for l, o in zip(lines, out):
    a = show(l); b = [ast.literal_eval(x.replace("\\u{", "\\x").replace("}", "}") if "\\u{" in x else x) for x in o.split("\t")]
    kinds[a[0]] += 1
    d = [i for i in range(9) if a[i] != b[i]]
    if d == [1] and all(abs(float(x) - float(y)) < 2e-5 for x, y in zip(a[1].split(","), b[1].split(","))): d = []
    if d == [7] and all(abs(float(x) - float(y)) <= 1 for x, y in zip(a[7].split(","), b[7].split(","))): d = []
    if d and 8 in d and b[0] in ("weather", "object", "item"): wx_bad += 1; d = []   # a digit missing: the Python one guesses or gives up
    if d:
        bad += 1
        if bad <= 15: print(l); [print("   ", i, repr(a[i]), repr(b[i])) for i in d]
print(f"{len(lines)} packets, {bad} differ, {wx_bad} damaged weather reports read more strictly; {dict(kinds)}"); sys.exit(bool(bad) or wx_bad > 40)
