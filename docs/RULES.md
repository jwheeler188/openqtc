# Recommended settings, and why

The settings this program comes with are meant to keep a United States station within the FCC's Part 97. This page gives the
rule behind each one, and says what changes if you change it.

**You are responsible for what your station sends.** The licensee and the control operator answer for it (97.103(a),
97.105(a)), whatever the program does. This is a careful reading of the rules by radio amateurs, not legal advice. The rules
were read on 2026-12-22 (eCFR as of 2026-12-18). Outside the United States other rules apply, and this program doesn't know them.

## In short

| Setting | Recommended | Why | If you change it |
|---|---|---|---|
| Transmitting at start | off (fixed) | An operator should decide that the station goes on the air | No setting |
| `away` | 30, or less | After this long without you it treats the station as unattended | Longer: it counts you as present when you may not be |
| `unattended` | `yes` | The network needs stations that stay on. Alone it keeps to 500 Hz, inside the segments below. Allowed, with duties | `no`: no operator, no transmitting. Simplest to get right |
| `outside` | `no` | Xara's "500 Hz" signal is wider than the 500 Hz limit there | `yes`: answers operators elsewhere too. Not within the rules as we read them, except in an emergency |
| `hourly` | 10 | Leaves room for others. Our choice, not an FCC number | Up to 30. More of a shared frequency |
| Home frequencies | as listed | Whole signal inside a segment for automatic stations | Elsewhere in the data part of the band: only while you are there. The station stops when you leave, whatever `unattended` says |
| `class` | `general` | Keeps out of the parts for Extra class | `extra`: also the first 25 kHz of 80, 40, 20 and 15 m. Only with that license |
| `bands` | those your license covers | The program checks for General class, not for yours | See "Your license class" |

## The four questions

### 1. Is an operator there?

- **Local control:** you are at the station.
- **Remote control:** you operate it over a link (97.3(a)(39)). An internet link counts as wireline (97.213(a)). The station
  must stop within 3 minutes if the link fails, and must be protected against use by others (97.213(b), (c)). **This program
  doesn't provide that 3-minute stop:** `away` is 5 minutes at the least. If you operate from afar, provide it yourself.
- **Automatic control:** nobody is at a control point (97.3(a)(6)). Only stations the rules name may do this (97.109(d)); for
  data that is 97.221.

The program takes a click, key or movement on its page as a sign of you. `away` is only a safety net. **When you leave, press
"I'm leaving".** The rules don't give you 30 minutes of grace.

### 2. Which frequency?

With nobody there, a station may send data in these segments (97.221(b)), and on 6 m and up wherever data is allowed:

| Band | Segment, MHz |
|---|---|
| 80 m | 3.585-3.600 |
| 40 m | 7.100-7.105 |
| 30 m | 10.140-10.150 |
| 20 m | 14.0950-14.0995 and 14.1005-14.112 |
| 17 m | 18.105-18.110 |
| 15 m | 21.090-21.100 |
| 12 m | 24.925-24.930 |
| 10 m | 28.120-28.189 |

The **whole signal** must fit, not just the dial reading. In upper sideband this program counts from 700 to 2150 Hz above the
dial, measured on Xara. That is why 40 m home is 7102.75 and not 7104.

A home frequency outside the segments is possible with an operator present: beacons, answers and relaying are then sent under
your control. So the program stops transmitting when you press "I'm leaving", after `away` minutes without a sign of you, or
when someone turns the dial, and doesn't start again by itself. **Stay at the station; the `away` minutes are no grace period.**

Being inside a segment is not a right to the frequency. Others may use it too, and no one may interfere willfully (97.101).

### 3. Who started it?

Outside the segments, a station with nobody there may only *answer* a station that has an operator (97.221(c)(1)). It may not
send beacons, call, or pass a message on to another unattended station.

The FCC's reason, from its 1995 order (FCC 95-163, paragraph 6): the operator of the calling station must keep the automatic
one from causing interference. **So when you call an unattended station, listen first, and disconnect if it disturbs someone.**

Stations here say in their beacon whether an operator is present. This only works if everyone sets it honestly.

### 4. How wide is it?

Outside the segments the unattended station's signal may occupy no more than 500 Hz (97.221(c)(2)). Bandwidth means the width
outside of which the power is at least 26 dB down (97.3(a)(8)), not the name of the mode. Measured on Xara's own output:

| Xara setting | Measured |
|---|---|
| 500 Hz | 580 to 720 Hz, about 1070 Hz at its fastest |
| 2300 Hz | 1020 to 1840 Hz |

So `outside = no`. Inside the segments the limit is 2.8 kHz (97.307(f)(3)), and Xara's 500 Hz mode is well within it.
Too much audio drive makes any signal wider: keep the ALC from moving.

2300 Hz always needs an operator at both stations. Inside a segment the rules would allow it unattended; we don't, because the
segments are small.

## What you may override

**`unattended`** comes as `yes`, which is within the rules as we read them. `no` stops the station when you leave. With `yes` you take on:

- a way to stop the station from afar: `openqtc stop`, for instance over ssh. If an FCC Regional Director tells you to stop
  automatic operation, you must, and need approval to resume (97.109(d));
- the messages it passes on. The first station to forward a message must know who sent it or answer for its content
  (97.219(d)). The program doesn't prove who sent a message, so **you answer for what your station forwards first**.
  `relay = no` avoids that; *Block* does for one station.

One point is unsettled. 97.221 doesn't cover "beacon stations", and those may run automatically on HF only at 28.20-28.30 MHz
(97.203(d)). Our beacons are there to set up two-way contacts, not to study propagation (97.3(a)(9)), so we don't think that
limit applies. We found no FCC decision on it. `unattended = no` avoids the question.

**`outside = yes`** lets the unattended station answer an operator outside the segments. It still starts nothing there. With
Xara's measured width this doesn't meet 97.221(c)(2). The setting exists because it's your station and your decision, above all
in an emergency.

## Emergencies

97.403 says that nothing in the amateur rules prevents an amateur station from using any means of radiocommunication at its
disposal, when **all** of this is so:

- the communication is essential,
- it concerns the immediate safety of human life and immediate protection of property,
- normal communication systems are not available.

97.405 says much the same for a station in distress and those helping it.

That is a wide permission for a narrow situation. Drills, nets, being prepared, and a disaster area where phones work are not
covered: the ordinary rules apply. When you do use it:

1. Set `outside = yes`, and `unattended = yes` if nobody can stay. Restart the program, then switch transmitting on.
2. Write down when, why, and what you changed. The program's `radio.log` keeps what was sent and heard.
3. Set both back to `no` afterwards. The program doesn't do that for you.

Some limits have no setting: starting transmissions outside the segments with nobody there, frequencies outside the data parts of
the bands, and 2300 Hz with nobody there. Nor has one choice of our own: nothing may reach into 144.380-144.400 MHz, the APRS
frequency in North America with the width of an FM signal.

## Your license class

The program allows the data frequencies of a **General** class operator, unless you say `class = extra` (also under Settings). It
can't check your class.

- **Extra:** `class = extra` adds 3500-3525, 7000-7025, 14000-14025 and 21000-21025 kHz (97.301(b)), always with you there: no segment
  for automatic stations lies in them. Stations with a General class operator can't follow you there.
- **Technician:** of the HF bands here only 10 m (97.301(e), 97.307(f)(9)), with 200 W at most (97.313(c)(2)). Set for instance `bands = 10m`,
  or 6 m or 2 m. The example settings start on 30 m: change them.
- **Everyone:** 200 W at most on 30 m (97.313(c)(1)), and never more power than needed (97.313(a)).

**60 m is left out.** Automatic operation is prohibited on its four channels. For the band added in 2026, 5351.5-5366.5 kHz,
the wording of 97.221(c) is unclear, and government stations come first there.

## What you send

- **Nothing hidden.** No encryption or codes meant to hide the meaning (97.113(a)(4)). "Private" messages here only means
  addressed to one station: everybody can read them. Text is shortened on the air by a published method, with a published table and
  no key (`docs/TEXT.md`); the sender's call sign is always in plain text.
- **Published method.** Data techniques on HF must be publicly documented (97.309(a)(4)). The protocol is
  described in [DESIGN.md](../DESIGN.md), section 6; the exact layout is in the open source, `core/src/wire.rs`.
- **Call sign** at least every 10 minutes and at the end of each contact (97.119(a)). The program does it by itself:
  - every broadcast starts with the sender's call sign in plain ASCII, one of the codes the rules name (97.119(b)(3), 97.309(a)(3));
  - on HF, Xara ends each connection with it in Morse. For US call signs that can't be switched off, as in VARA;
  - on FM there is no Morse, so stations send it in plain text before a connection ends;
  - long direct connections also repeat it in plain text every 9 minutes.

  This is how VarAC with VARA does it, as far as public descriptions tell. A connection that breaks off may end without it.
- **Messages for others.** For people without a license there are limits, above all to other countries (97.115(a)).
- **No business** (97.113(a)(3)).

## Sources

- [47 CFR Part 97](https://www.ecfr.gov/current/title-47/chapter-I/subchapter-D/part-97)
- [FCC 95-163](https://docs.fcc.gov/public/attachments/FCC-95-163A1.pdf), 1995: created 97.221
- [DA 08-1082](https://docs.fcc.gov/public/attachments/DA-08-1082A1.pdf), 2008: the FCC keeps 97.221(c)
- [FCC 11-171](https://www.govinfo.gov/content/pkg/FR-2012-02-03/html/2012-2477.htm), 2012: no automatic operation on the 60 m channels
- [FCC 23-93](https://docs.fcc.gov/public/attachments/FCC-23-93A1.pdf), 2023: 2.8 kHz instead of a symbol rate limit
- [FCC 25-60](https://docs.fcc.gov/public/attachments/FCC-25-60A1.pdf), in force 2026: the new 60 m band
- Signal width: [RESULTS.md](../RESULTS.md), measured with `width` in `tools/xara-lab`
