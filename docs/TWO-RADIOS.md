# Two radios: local on 2 m or 70 cm FM, far on HF. A proposal

Status 2026-12-28: steps 1 to 3 are done, tested on simulated radios only. The station program still runs one radio. Marked *checked* where it was
looked up in the program.

The plan was made with 2 m, and the simulator uses 2 m. **70 cm works the same way:** wherever it says 2 m, the local radio can be on 70 cm instead. What
differs is under *Local frequencies*.

## In short

- One computer, one call sign, one page, one mailbox, two radios: 2 m FM for stations nearby, HF for everyone else.
- You write to a call sign. The station picks the radio.
- A station with only 2 m reaches HF through yours, and gets its receipt back the same way.
- Nothing new on the air. Stations with beta 19 can use such a gateway without an update.

```mermaid
flowchart LR
  A["Q1AA, 2 m only"] -- FM --> G["Q0AAA: both radios"]
  B["Q1BB, 2 m only"] -- FM --> G
  G -- HF --> R["Q2RR, relay"]
  R -- HF --> F["Q3FF, far away"]
```

## What there is already (*checked*)

- 2 m FM works with one radio: messages, bulletins, direct connections, files up to 200 kB. Tested with real modems on simulated
  audio, never on the air. Single transmissions there took 0.25 to 4.8 s; on HF at 500 Hz they take 6 to 27 s.
- `2mfm` must be the only band, because Xara is started either for FM or for sideband. So two radios need two copies of Xara.
- Messages already find their way over several stations, five at most, with receipts, and no message runs in circles.

## How a message crosses

**From 2 m to HF.** Q1AA doesn't know Q3FF and asks on 2 m "who can reach Q3FF?", as today. The gateway answers yes: with the real cost
if it knows a way, otherwise with a high one, meaning "I'll look for it". A station that reaches Q3FF on 2 m answers with less and wins.
The gateway takes the message, confirms it, and passes it on over HF. If there is no way now it keeps it, up to 14 days.

**From HF to 2 m.** A station on HF asks for Q1AA. The gateway hears Q1AA on 2 m and answers yes. The receipt comes this way too.

**Where both work,** the cheaper one wins, which nearby is nearly always 2 m. If 2 m fails, HF is tried.

**What stays off HF:** 2 m beacons, the names of local stations, and messages between two local stations.

## What has to be built

1. **One mailbox, two radio sides.** Each radio keeps its own neighbours, timing, channels and limits, as one station has today.
   Messages, their numbers, receipts and what has been seen are shared, in one file. Otherwise the two sides would give two messages the
   same number, or refuse each other's as already seen. *Done* (`modem/src/pair.rs`), not used by the station program yet. See *The mailbox* below.
2. **Costs that can be compared.** *Done.* FM has its own figures, measured on simulated audio (`tools/xara-lab`, `fm`): up to about 100 bytes in
   1.9 s, where HF takes 6 to 14 s, from about 3 dB up; a connection carries 70 to 1100 bytes a second.
3. **The gateway's answer** described above. *Done* (`core/src/node/pair.rs`).
4. **Settings:** a second section for the second radio with its modem, ports, sound device and radio control. Without it all stays as it is.
5. **Start and setup:** two Xaras on their own ports, the second sound device, the second radio. Each radio works on if the other one fails.
6. **Blocked stations** (see *Decided*). *Done,* for one radio too.
7. **Page:** state and *Stop transmitting* for each radio and one button for both, the radio in each line of Heard, on the map and at a message
   ("to Q3FF: over 2 m to Q0AAA, then HF"). A direct connection on one radio while the other goes on.

## The mailbox

- **One file, always written whole.** It holds both sides, so a message on its way from one to the other is on disk exactly once. A receipt goes out
  only after the file is written, and if it can't be written, neither radio sends.
- **Adding the second radio** takes over the file there is. What waits for stations nearby moves to FM by itself, and message numbers go on.
- **Going back to one radio** loses no message: the one left takes over what waited on the other side. The other radio's bulletin board isn't kept.
- **Going back to beta 20 or older doesn't work** with such a file: the program says that it can't read it and doesn't start, and the file stays as it is. Start once with
  one radio in a newer version, and wait until something was saved, for instance after sending a message.
- **Each radio has its own bulletin board,** see below. Nothing crosses from one to the other by itself.
- **A message you take back** stops on both sides.

## Two bulletin boards

What stays local belongs on FM, what everybody should read belongs on HF (W5PL, 2026-12-28). So a station with two radios has two boards.

| | FM board | HF board |
|---|---|---|
| Who has it | the stations on FM nearby | the stations on HF |
| How it spreads | as today, on FM only | as today, on HF only |
| Someone with FM only | reads and writes as today | reads it at the gateway, and can ask the gateway to post |

*Done:* the two boards are kept apart, each with its own numbers. Shared numbers would leave gaps, and a bulletin sent to everybody is only taken when it is the next in line.

**Still to build, with step 4:**

- **Reading the HF board from FM.** You connect to the gateway directly and choose *HF board*. It holds what HF stations wrote, so the gateway needs no HF airtime for it. The
  list has titles, and only what you open is sent. It is asked for in a way that programs without it answer in words, as with the list of files.
- **Posting on the HF board from FM.** You write it, choose *HF board* and the gateway. The gateway posts it as its own bulletin, starting with "From Q1AA:".
  - Why under the gateway's call sign: every author's bulletins are numbered. Two gateways posting for Q1AA would give out the same number twice, and stations would then take one
    text and ignore the other. It also shows who put it on HF, and any program can read it.
  - The same rules as for messages: blocked stations can't, and the page shows what was posted for whom, with a button to take it back. Proposed limit: 3 a day for each station, 1000 characters each.
- **Connections on the home frequency of FM.** Bulletins and direct connections move to another channel today, so a radio that stays on one frequency has neither.
  The first version is planned for just such a radio. On FM a connection could stay on the home frequency, as on packet radio, if it is kept short. Without this, someone on such a radio
  can only send and receive messages.

## Limits and rules

- **HF stays small.** The 10 minutes of transmitting an hour while alone still count for HF as a whole. Of these at most half go to messages from
  2 m, so that a busy local group can't use up your station. 2 m gets a limit of its own.
- **HF alone** stays in the segments for automatic stations. On 2 m automatic data is allowed wherever data is (docs/RULES.md).
- **You answer for what you forward first** (97.219(d)), unless you know for certain who sent it. A gateway makes that the normal
  case. A call sign on the air proves nothing.
- **Technicians** may write to HF stations this way: on HF your station transmits, under your license.
- **Local frequencies** follow local band plans, see below.

## Local frequencies

All FM simplex, narrow, in MHz. These are proposals: ask your coordinator and listen before you use one regularly.

| | Home | Others, for connections |
|---|---|---|
| 2 m, `2mfm` | 145.570 | 145.510, 145.670, 145.690 |
| 70 cm, `70cmfm`, after beta 20 | 441.025 | 441.050, 441.075, 441.000 |

**Why these on 70 cm.** 441.000, 441.025, 441.050 and 441.075 are packet channels suggested by the ARRL, 25 kHz apart, and
digital simplex in Western Pennsylvania's plan. The ARRL's national plan itself only has amateur TV and links between 438 and 444, so local use differs. 441.000 is the one most used for packet, so it comes last.
Others may be there too: at least one Winlink gateway with VARA FM is on 441.050. Where a channel is taken, use another one, or make do with one frequency.

**Stay off these:**

- 446.000, the national FM calling frequency for voice
- 440.975, another ARRL packet channel: in some areas a digital repeater listens there
- 441.100 and up: repeaters in some areas, digital simplex in others
- Below 438 MHz, which the program refuses, by our own choice:
  432.0-433.0 (weak signals, Moon bounce) and 435-438 (satellites); 433-435 (links);
  420-430, not allowed near the Canadian border, north of *Line A* (97.303(m))

**Rules on 70 cm.** Automatic data is allowed on the whole band, as on 2 m (97.221(b) covers 6 m and shorter; 97.305(c) data). Technicians have all of it.
Amateurs are secondary there: you may not disturb government stations, mostly radar, and have to put up with them (97.303(b)). Around some military
sites the limit is 50 W PEP (97.313(f)).

**2 m or 70 cm?** A group must agree on one, since stations on 2 m and on 70 cm don't hear each other. 2 m usually reaches farther between houses and over hills. 70 cm
gets out of buildings better, its antennas are smaller, and it is often quieter. As the second radio next to 2 m it could later link two local groups; that would be a third
side of the station, and isn't planned.

**In the program** since 2026-12-28, with one radio, like 2 m: `bands = 70cmfm`, or `2mfm 70cmfm` for a radio the computer can tune on both. Tested on simulated audio only.

Sources, looked up 2026-12-28: [FCC part 97](https://www.ecfr.gov/current/title-47/chapter-I/subchapter-D/part-97); [ARRL band plan](https://www.arrl.org/band-plan);
the coordinators of [Western Pennsylvania](https://www.qsl.net/wprc/spectrum.htm) and
[Connecticut](https://www.ctspectrum.com/band%20plans/420-mhz/CSMA%20420%20-%20450%20MHz%20Band%20Plan%2010%2018%202017.pdf), which quotes the ARRL's packet channels; [a Winlink gateway on 441.050](https://winlink.org/node/1730).

## Hardware

- A 2 m or 70 cm FM radio with its own sound interface and its own way to key it. Two identical USB sound devices can swap names after a
  restart: the setup must tell them apart.
- No computer control is needed if the radio stays on one frequency: only sound and a way to key it. Longer messages then go in parts on that frequency.
  This is what the first version is planned for.
- Separate antennas, well apart. The radios may disturb each other when one sends while the other listens. If they do:
  a setting `one_at_a_time = yes`, so that one waits for the other.

## What the simulator says

`sim/tests/twin.rs`, 24 random runs each: a message goes 2 m → gateway → HF relay → gateway → 2 m and its receipt comes back; the gateway's operator writes to
both sides; local messages stay off HF, also when the addressee is off the air; both gateways restart on the way; a blocked station doesn't get
onto HF. With 18 power cuts per run at random moments and only the file left each time, 24 messages in all directions arrived. Nothing was shown twice.

`cargo run --release --example twin`: 16 stations on HF, four of them gateways with a 2 m group of five more, 150 messages a day, 2 days, 8 runs, without bulletins:

| | Gateways | Everybody on HF instead |
|---|---|---|
| Arrived | 100 % | 100 % |
| Within a group: half / 90 % within | 0.2 / under 0.5 min | 0.5 / 2 min |
| All others: half / 90 % within | 1.7 / 8 min | 0.5 / 4 min |
| HF home frequency in use | 10.1 % | 12.0 % |
| Busiest station's broadcasts | 0.7 min an hour | 0.3 min an hour |

So a gateway hardly relieves HF, whose load is mostly beacons and questions for the way. **What it brings is people on HF who have no HF radio,** at a cost of
well under the 10 minutes an hour. When answers to the question for a way get lost on HF twice, the next try comes only after 80 minutes; that is so without
gateways too.

### What copying bulletins costs

`cargo run --release -p openqtc-sim --example boards`: 20 stations on HF, 60 messages a day, 2 days, 12 runs, bulletins of 300 to 900 characters.

| Bulletins a day | Home frequency in use | Airtime of all stations on all frequencies |
|---|---|---|
| none | 7.9 % | 151 min a day |
| 1.3 | 8.6 % | 188 min a day |
| 3.6 | 8.8 % | 226 min a day |
| 8.5 | 10.1 % | 358 min a day |
| 16.4 | 12.9 % | 586 min a day |

So one bulletin takes 21 to 29 minutes of airtime in all until 19 other stations have it, mostly away from the home frequency. Half have it within half an hour, and in the end all do.

Not simulated: disturbance between the two radios, weak FM paths, and more than one gateway in a group.

## What real modems say

`tools/xara-lab/tests/twin.rs`: two groups of three on FM, whose gateways reach each other through a relay on HF (8 dB, fading). Every station has its own Xara, a gateway
two, one with `--fm` and one without. Radios and air are simulated.

- **There and back:** the first message took 8 to 16 minutes until its author had the receipt, since each direction first has to ask for the way. In the one followed step
  by step it was there after 4 minutes. The answer took 3 minutes, receipt included.
- **A gateway's program dies on the way,** at six different moments, and starts again from its file: the message arrives, once, and the receipt comes back.
- **A busy evening:** 18 messages in all directions, three power cuts, 4 runs. All arrived, none twice. Both radios of a station were on the air at the same time now and then.
- **Local stays local:** a message next door took 17 s and never touched HF. Bulletins stayed on the board of their radio and reached everybody there.
- With FM radios that stay on one frequency, and with such that change it.

**Could be faster:** a gateway asks for the way back although the message just came from there. That is so with one radio too.

## Steps

| | What | Shown to work when |
|---|---|---|
| 1, *done* | Simulator with two radios per station | Two local groups 1000 km apart exchange messages through their gateways; HF airtime with and without gateways |
| 2, *done* | FM figures; one mailbox with two sides | All of today's tests still pass; a restart in the middle loses and doubles nothing |
| 3, *done* | Real modems on simulated audio | 2 m only → gateway → HF → gateway → 2 m only, receipt back, one gateway restarted on the way |
| 4 | Settings, setup, page | Set up from the package with two pretend radios |
| 5 | On the air, operator present | First 2 m alone between two stations, then one message from 2 m to an HF station |

Step 5 can begin with today's program: 2 m alone between two stations shows whether radio, levels and frequency are right.

## Decided

**Everyone may send from 2 m to HF, except stations you block** (W5PL, 2026-12-28).

- A list *Blocked stations* in the settings and on the page, and *Block* at each station. Still to come: at each message that crossed.
- Your station doesn't pass on what a blocked station wrote, on either radio, whoever hands it over. It declines instead of staying silent, where
  the other program understands that, so that the message can go another way. What is waiting from that station is dropped, after a question on the page. The same goes for its bulletins:
  they are shown to you, but not passed on.
- Messages from a blocked station *to you* still arrive, and it is still heard and shown. Receipts for others' messages still pass.
- The list stays on your station: it is neither sent by radio nor shared over MQTT.
- It is no proof of identity: someone can use another call sign. So the page shows every message that crossed to HF, with its author,
  time and text, and one switch stops all crossing at once.
- You answer for what crosses (see above). The page says so when the second radio is set up.

## To be decided

1. **Should every bulletin be copied to every station?** Today it is. W5PL asked the testers on 2026-12-28, with topics as the first choice: each bulletin has a topic, and each station chooses which it copies. A station that skips a topic doesn't pass it on either, and each topic would need numbers of its own. See *What copying bulletins costs*, and TOPICS.md for topics as group messages.
2. **2 m alone on another computer?** Proposed: not in the first version. Both radios are at one computer.
