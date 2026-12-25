# Test results, stages 1 to 3, and stage 4 without a radio

2026-12-22. Everything here ran on a computer. Nothing was transmitted.

- **Stage 1, simulator:** passes. Messages reach their station through others, none lost, none shown twice.
- **Stage 2, real Xara modems joined by audio:** passes. The simulator and the real modems agree closely.
- **Stage 3, station program, receive only:** passes. It has not heard another OpenQTC station yet: there are none.
- **Stage 4, transmitting:** built and passes on simulated audio, with direct connections, bands, FM and unattended
  operation. **Never used on a real radio.**

## Stage 4: transmitting, on simulated audio

Complete station programs, settings file to disk, on real Xara modems with pretend radios tuned over the network.
`tools/xara-lab/tests/radio.rs`

| Checked | Result |
|---|---|
| Transmitting off, messages waiting, others calling | Nothing sent, dial not touched, calls not answered |
| Three stations: short and long message, bulletin | All arrive; dials end on the home frequency |
| Switched off in the middle of a transfer | Silent after 2.3 and 5.5 s; the other station goes home; message arrives once on again |
| Program killed in a transfer | Modem silent after 2.3 s; restarts switched off; message arrives later |
| Someone turns the dial in a transfer | Silent after 4.6 s; the radio is left where they put it |
| Radio refuses to tune, or stops answering | Nothing sent away from the home frequency; delivered once it recovers |
| No sign of the operator, computer slept, modem lost, mode changed | Switches off, says why |
| Restart | Starts off; messages and bulletins kept; nothing shown twice; a second copy of the program is refused |

The modem driver itself holds the lock: while transmitting is off, no broadcast, call or data passes it.

### Direct connections, unattended operation, bands and FM

`tools/xara-lab/tests/direct.rs`. After most tests, the width of every transmission is measured from its sound and compared,
with its frequency, to what that station was allowed at that moment.

| Checked | Result |
|---|---|
| 2300 Hz connection | Only after the other operator accepts; 500 Hz again afterwards |
| Chat and a 12 kB file at 2300 Hz, good signal | File identical, about 2 minutes; chat overtakes it; a name with `../` stays in the folder |
| Declined, or no answer | Ends; nothing sent on that frequency |
| Reading bulletins at an unattended station | Works; chat kept for its operator, file declined, 2300 Hz refused |
| Unattended, called outside the segment | Doesn't answer, unless `outside = yes` |
| Operator leaves in a 2300 Hz connection | Wide signal gone after 2.8 s here, up to 7.2 s seen; goes on alone at home |
| Unattended relay with 2 minutes an hour allowed | Relays, rests at the limit, delivers the rest later |
| Band change | Nothing sent until switched on again; then works on the new band |
| 2 m FM, one station unattended | Message, bulletin and direct connection work. No fading simulated |

### Introducing stations in beacons

Every second beacon may name a station that a neighbour doesn't seem to hear, in 7 bytes that take the place of two short codes.
Twenty stations, six simulated days; share of the stations known only through a neighbour:

| Paths | With a name, before | after | With a place, before | after |
|---|---|---|---|---|
| normal | 58 % | 69 % | 36 % | 59 % |
| 10 dB weaker | 73 % | 84 % | 39 % | 73 % |
| 16 dB weaker | 80 % | 88 % | 29 % | 70 % |

Use of the home frequency and delivery stay the same within the scatter. In 1600 demo networks 95 of 8000 messages weren't confirmed after
4 hours, 88 without introductions; after 24 hours all were, both ways. Introducing only once was too little: the one
beacon can get lost. `cargo run --release -p openqtc-sim --example far` repeats the first measurement.

### Messages in parts, for a radio that stays on one frequency

Real modems over simulated audio, both signals equally strong; 45 characters one way and 150 the other at the same time, until
both were confirmed: 4.6 min at -5 dB, 12 min at -8 dB, 15 min at -9 dB. Nobody left the home frequency.

Simulator, 20 runs of two days, 20 stations, 60 messages a day of up to 150 characters, with none or a quarter of the stations
staying on the home frequency (`OPENQTC_SHORT=1 OPENQTC_STAY=4`):

| | Arrived | Half within | 90% within | Home frequency in use |
|---|---|---|---|---|
| all can change | 100% | 1 min | 407 min | 9.4% |
| a quarter stays | 100% | 1 min | 382 min | 8.6% |
| 10 dB worse, all can change | 100% | 7 min | 482 min | 12.7% |
| 10 dB worse, a quarter stays | 100% | 8 min | 482 min | 14.7% |

### Signals between -10 and -11 dB

Up to beta 9 a station counted a path of -10 dB or weaker as useless and only asked others for a way. Now short messages go
there directly and longer ones (to about 150 characters) in parts; a connection is still only called for above -10 dB. Two
stations at -10.4 dB, 24 runs: every message arrived within a day, "Howdy!" typically after 8 minutes (at worst 2.5 hours), 120
characters typically after 27 minutes (at worst 9.6 hours). In the network of 20 stations (60 runs) as many arrive as before; with every
path 16 dB worse 90% arrive within 843 instead of 918 minutes, and the home frequency is in use 22.9% instead of 20.0%. At home
use it stays at about 9%.

Each direction is judged by itself: a message must reach the other, but only a short receipt must come back, which still works
from about -13 dB. How much better or worse the other hears us is remembered from its last report and applied to what is heard
now, also after a restart. In the network of 20 stations this changes nothing measurable (300 runs); it helps pairs where one
side has more power or less noise.

### The partner's package

Built from the zip on a Mac. Two stations with Hamlib's real `rigctld` and its pretend radio, sound over a virtual cable, in
real time: short and long messages arrive; Ctrl-C in a transfer releases the pretend radio at once and ends everything; after a
restart transmitting is off, and the held messages arrive. Not tried: Linux, a real radio.

This found two weak spots, both fixed: mail held by a restarted station waited up to 8 minutes although the other was heard
again; and a "who can reach…?" that nobody heard was repeated only after 40 minutes, now after 4 to 8. That second question
costs up to 1 % more of the home frequency in the simulator.

### After a connection breaks

One of two stations restarts in the middle of a 2500-byte message. The other one's modem is assumed to notice after a minute. 400
simulated runs each, minutes from the restart until the message is there (`cargo run --release -p openqtc-sim --example recover`):

| | Half, before | after | 90 %, before | after |
|---|---|---|---|---|
| Good signal, sender restarts | 7.5 | 3.4 | 10.3 | 3.8 |
| Good signal, receiver restarts | 7.3 | 3.7 | 8.5 | 4.2 |
| Weak signal, sender restarts | 10.9 | 6.8 | 14.4 | 9.3 |
| Weak signal, receiver restarts | 10.7 | 6.9 | 13.3 | 8.7 |

The station that is left behind gives one sign: its next try after about a minute if it holds mail for the other, otherwise its next
beacon, sent early, naming the lost station first. A station that answers a question is also no longer avoided. In the networks of
stage 1, delivery and use of the home frequency stay the same within the scatter.

### Removed bulletins

`sim/tests/small.rs`, 24 seeds each, three stations in a row; `core/src/node.rs` and `station/tests/station.rs`.

| Checked | Result |
|---|---|
| Removed before the others had it | All three end with the empty one under its number and the next bulletin complete; nothing shown; then no more connections in 12 hours |
| Removed after everyone had it | No connection at all in 6 hours; beacons as before; the others keep the text |
| Removed right after posting | Not in the call to everyone; an empty one that arrives starts no call |
| Asked for in a direct connection | The empty bulletin (under 30 bytes); not in the listing; an unknown number is answered in words. The asking page then says "Its author removed this bulletin" (not yet tried in a browser) |
| Restart | Stays removed, here and on disk |

A beta 1 station asking for a removed one by number gets the empty bulletin and shows an empty page.

### Bands and home frequencies from the page

`station/tests/station.rs`, and the page itself in Firefox on a copy with no modem and no radio.

| Checked | Result |
|---|---|
| Outside 97.221(b), too close to a channel, no band, FM with sideband, a band twice, not a number | Refused with the reason; the file untouched; transmitting stays on |
| Another band switched on, the one in use unchanged | Transmitting stays on; saved |
| The home frequency in use changed | Transmitting off; the radio goes to the new home frequency when switched on again |
| A band switched off, and on again | Its own home frequency kept on an `#off` line, and back |
| The file afterwards | Every remark still there; the old one kept as `.bak`; reads back the same |
| The package's `my-station.conf` | Only the bands line changes and one line is added (`--bands-in`) |
| Every home frequency offered | Allowed for automatic stations on its band; the plan's own is among them |

### How wide the signal is

`cargo run --release --bin width` in `tools/xara-lab`, by the definition in 97.3(a)(8), without the Morse call sign at 750 Hz:

| xara setting | Measured |
|---|---|
| 500 Hz | 580 to 720 Hz, about 1070 Hz at the fastest speed |
| 2300 Hz | 1020 to 1840 Hz |

Audio reaches from 700 to 2150 Hz and from 200 to 2800 Hz. The frequency rules now use these edges.

## Stage 3: the station program

| Checked | How |
|---|---|
| Never transmits | Every byte it sends to the modem is counted: none, also with a real Xara modem, messages addressed to it, and rubbish |
| Reads the air | Next to a real Xara modem it shows that station's messages and beacons, and APRS sent by another program |
| APRS | Same as yaesu-netradio's reader on 39,397 made-up and damaged packets, apart from 18 damaged weather reports it reads more strictly |
| Power cut | State file cut off or changed at every byte: the one before is used. In the simulator, stations restart from their saved bytes alone |
| Full disk | No receipt goes out until the message is safely stored. The test fails when that rule is taken out |
| Web page | Refuses requests from other web sites; answers on this computer only |
| Demo | 8 random networks: every message arrives, is answered, and bulletins reach all 16 stations |

## Stage 2: real modems

Each station is complete: station logic, modem driver, Xara's own network ports, Xara. Only the radio and the air are
simulated, with two-path fading, noise and separate frequencies. `tools/xara-lab`

Seven tests, two to four random runs each, all pass:

| Test | Checks |
|---|---|
| Two stations | Short message on the home frequency; 1500 bytes on another channel, then home |
| Relay | Two stations that can't hear each other, both directions, through a third |
| Bulletins over four stations in a row | All get both, once |
| One call for everyone | A bulletin reaches four others with one announcement instead of four connections |
| Taken channels | Half the channels have a carrier: nobody transmits there |
| Partner vanishes in a transfer | Comes home by itself, keeps the message |
| A stranger calls | Refused; nothing disturbed |

Every test also checks that no station moves its dial while transmitting.

**The same six stations and messages, both ways** (8 random networks, an hour of traffic and an hour to finish):

| | Real modems | Simulator |
|---|---|---|
| Messages arrived | 97 of 97 | 95 of 97 |
| Half within | 2.2 min | 2.0 min |
| 90 % within | 8.6 min | 8.8 min |
| Home frequency in use | 18.5 % | 16.5 % |
| Connections | 63 | 59 |

## Stage 1: many stations

20 random networks a line, two days of traffic. 20 stations over 2400 x 1400 km, on 16 hours and off 6 on average.
"Possible" is a perfect network that knows every path and needs no airtime.

| Case | Relaying | Arrived, of possible | Half within | 90 % within | Home frequency in use |
|---|---|---|---|---|---|
| Good band | yes | 100.0 % | 1 min | 6.2 h | 15 % |
| Good band | no | 99.7 % | 1 min | 8.8 h | 13 % |
| 10 dB worse | yes | 99.9 % | 7 min | 7.2 h | 19 % |
| 10 dB worse | no | 95.2 % | 20 min | 15 h | 14 % |
| 16 dB worse | yes | 99.6 % | 32 min | 13 h | 25 % |
| 16 dB worse | no | 78.2 % | 3.3 h | 25 h | 15 % |
| 4 times the messages | yes | 100.0 % | 3 min | 6.5 h | **28 %** |
| 40 stations, twice the messages | yes | 100.0 % | 4 min | 7.6 h | **28 %** |

The long waits are mostly stations that are switched off: always on, 90 % arrive within 6 minutes.

## A beacon an hour, or every 15 minutes (test mode)

Same networks, 20 runs a line. Since 2026-12-22 a station beacons once an hour; `test = yes` makes it every 15 minutes.
The table above was made with 15 minutes.

| Case | Arrived, hour / 15 min | Home frequency in use, hour / 15 min | Half the stations have a bulletin within |
|---|---|---|---|
| 6 stations | 100.0 / 100.0 % | 1.9 / 4.1 % | 18 / 12 min |
| 20 stations | 100.0 / 99.8 % | 9.6 / 15.4 % | 24 / 12 min |
| Always on | 100.0 / 100.0 % | 7.4 / 15.8 % | 12 / 6 min |
| 10 dB worse | 99.9 / 100.0 % | 13.7 / 19.0 % | 48 / 18 min |
| 4 times the messages | 99.9 / 100.0 % | 25.7 / 28.8 % | 36 / 18 min |
| 40 stations | 100.0 / 99.9 % | 19.8 / 27.9 % | 42 / 18 min |

Nothing lost with either. Beacons alone take about 70 % less airtime. The name of a station two hops away appears after
about 3 hours instead of 1.4.

## What the improvements did

| | Before | After |
|---|---|---|
| 16 dB worse: half arrive within | 87 min | 32 min |
| 16 dB worse: home frequency in use | 42 % | 25 % |
| 40 stations: home frequency in use | 37 % | 28 % |
| 40 stations: connections | 11,565 | 5,209 |

- **Bulletin call:** a 6 s notice on the home frequency; everyone who lacks something tunes to one channel and hears it once.
- **Weak paths:** a long message goes over a connection straight away instead of as repeated broadcasts.
- **Route queries** are repeated less often.

## Faults found by testing, all fixed

- Receipts inside a connection were lost when data came in several blocks.
- Two stations could meet on a channel in use: Xara only reports *changes* between busy and clear.
- A station could tune away with a beacon still waiting in the modem, and send it on the wrong frequency.
- Each good connection counted as a failure for one side.
- Xara's signal report reads about 6 dB below the 3 kHz figure used for routing; now corrected.
- One noisy channel made a station avoid a good neighbour for 20 minutes.

## Attended and unattended

A station marked unattended transmits on its own only where 97.221(b) allows it, judged by the signal's edges and not
the dial. Elsewhere it is silent, or with `outside = yes` only answers stations whose beacon says an operator is present. Tested in the simulator with
random traffic, and the test fails when the rule is taken out. A reading of the US rules, not legal advice. It relies on
operators setting the switch honestly.

## Measured, and guessed

**Measured** on the real modem: how often broadcasts arrive, connection speed, signal reports, and the busy detector
(0.1 s to notice, 1.5 s to let go).

**Guessed**, to be checked on the air: 40 m path strength by distance and hour, how many others use the frequency, real
interference such as voice and RTTY, and the delays of a real radio's transmit switching and tuning.

## Still open

1. 40 stations or heavy traffic use 28 to 30 % of the home frequency, over the 25 % goal. Beacons are now the largest part.
2. Messages for a station that is switched off still wander, sometimes over 5 hops.
3. A frame the modem already holds can't be called back when transmitting is switched off: at most one, 27 seconds.
4. The frequencies are suggestions; nobody has listened on them. The network needs an agreed list.
5. The hourly limit can be passed a little: a connection already agreed may finish.
6. A direct connection keeps both stations off the home frequency, so mail waits.
7. Stations with different channel lists don't notice it; they only fail to meet.

## Run it

```bash
cargo test --release
```

```bash
cargo run --release -p openqtc-sim -- 20
```

In `tools/xara-lab`, after unpacking Xara (`tar -xzf third_party/xara-*.tar.gz -C third_party`):

```bash
cargo test --release
```

`compare`, `calibrate` and `busy` there repeat the measurements; `tools/measure-xara` measures the modem alone.
