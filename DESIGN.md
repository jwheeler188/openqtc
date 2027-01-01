# OpenQTC: design draft

Draft 1, 2026-12-21, by W5PL. OpenQTC: QTC is the Q code for "I have messages for you". Stages 1 to 3 (simulator, real modems joined by audio, receive-only station program) are built and pass: see RESULTS.md. Nothing has been on the air.

## 1. What it is

An open-source station program for amateur HF. It sits on a shared home frequency, shows who is on the air, and
carries messages between stations, directly or through others. For anything long, two stations agree on a clear channel,
move there, finish, and go back to the home frequency.

- APRS positions and messages, on a map
- Live chat, stored messages, group messages, bulletins and small files
- Stations share who they hear, and messages are routed using that
- Everything readable by anyone listening: no encryption, published formats
- Runs on a Pi, Linux, Mac or Windows, with the screen in a web browser

Not goals: compatibility with VarAC, replacing Winlink (it is used, see section 6), or internet-style traffic over HF.

## 2. What already exists

| Project | Open source | Has | Missing for this idea |
|---|---|---|---|
| VarAC | No | Chat, stored mail, relay notices, automatic channel change, path finder | Source code; multi-hop routing |
| APRStac | No ("not at this time") | APRS, map, BBS, gateways | HF channel change, neighbour sharing; BBS-to-BBS forwarding is only planned |
| JS8Call | Yes, GPL-3 | Weak-signal text, heard-list queries, relay, stored messages | Speed; automatic routing; automatic channel change |
| FreeDATA | Yes, GPL-3 | Messages, files, own modem | No routing described in its README; development has slowed |
| OpenSlot | Yes, MIT/Apache | VarAC-compatible client, rig control, phone apps | Its GitHub is gone |
| Mercury | Yes | HF modem with a reliable link, released May 2026 | It is a modem, not a client |

No open project was found that combines all of it. JS8Call is the closest in spirit and worth learning from. This was a
short search, not a full survey.

## 3. The limit that shapes everything: airtime

Measured from Xara's own tables at 500 Hz. Add about 1.4 s of start signal to each broadcast.

| What | Size | Time on air |
|---|---|---|
| Smallest useful broadcast | up to 21 bytes | about 6 s |
| Typical APRS position | about 40 bytes | about 11 s |
| 200-byte text sent as a broadcast | 5 pieces, no confirmation | about 23 s |
| Connected link, weak signal | 36-80 bits/s | 200 bytes in 20-45 s |
| Connected link, good signal | 250-850 bits/s | 200 bytes in 2-6 s |

A connection also needs time to set up and close. Everyone on the home frequency shares one channel, one transmitter at
a time. Twenty stations each sending a 6-second beacon every 15 minutes would already use 14 % of it; so a station beacons
once an hour (every 15 minutes only in test mode).

So: beacons must fit in one short frame, neighbour lists must be tiny, and long traffic must leave the home frequency.

## 4. FCC rules that shape the design

This is a reading of the rules, not legal advice. Other countries differ. For operators, with the reason for each default
setting: [docs/RULES.md](docs/RULES.md).

**Unattended stations (97.221).** This is the big one for a relay network.

- A station with nobody at the controls may transmit data freely only in these HF segments: 3.585-3.600, 7.100-7.105,
  10.140-10.150, 14.0950-14.0995, 14.1005-14.112, 18.105-18.110, 21.090-21.100, 24.925-24.930, 28.120-28.189 MHz.
- Elsewhere it may only *answer* a station that has an operator (local or remote), and in no more than 500 Hz.
- The present HF APRS frequency, 7.0835 MHz, is outside those segments. An unattended station there shouldn't beacon or
  start forwarding by itself.

Consequences:
- The network's home frequencies go **inside** those segments, with the whole signal inside, not just the dial reading.
- The program has an **Attended / Unattended** switch. When unattended and outside a segment it only answers, and only
  stations whose beacon says an operator is there. Built and tested.
- 500 Hz is the default everywhere.
- **xara's 500 Hz signal is wider than 500 Hz.** Measured on its own output by the definition in 97.3(a)(8): mostly 580 to
  720 Hz, about 1070 Hz at its fastest. Inside the segments that doesn't matter, as long as the whole signal fits. Outside
  them the 500 Hz limit does, so an unattended station answers there only if its owner sets `outside = yes`.
- **A caller doesn't become the control operator of the station called.** The licensee designates that person (97.103(b)).
  Commands by radio need an auxiliary station as the link (97.213(a)), and those exist only on 2 m and up (97.201(b)). A link
  over the internet counts as wireline and is allowed, with a 3-minute limit if it fails and protection against
  others. So the owner can be the operator from anywhere through the page, but a call on HF can't make the caller one.

**Other rules**
- No codes meant to hide meaning (97.113). Compression is allowed only with a published method and dictionary.
- Digital signatures hide nothing, so they fit. The first station to forward a message must authenticate the sender or
  take responsibility for it (97.219); signatures would serve that.
- Identify at least every 10 minutes and at the end (97.119). Every frame starts with the sender's call sign in plain ASCII;
  connections end with it in Morse on HF (Xara does that) and in plain text on FM. See docs/RULES.md.
- Messages on behalf of non-hams have extra limits, above all to other countries (97.115). Forwarding of those should be
  off by default.

## 5. How it fits together

```mermaid
flowchart TB
  UI["Web page: map, chat, inbox, stations, channel"] --> ST
  subgraph P["Station program"]
    ST["Messages, groups, files, APRS"] --> RT["Router: neighbours, routes, store and forward"]
    RT --> CH["Channel manager: home frequency, invitations, limits"]
    CH --> MD["Modem driver"]
    CH --> RG["Rig driver"]
  end
  MD --> X["Xara now; Mercury or others later"]
  RG --> R["rigctld / yaesu-netradio bridge"]
```

**Keep the modem replaceable.** Xara is the best starting point: it works, and it offers both needed
services. But it re-creates a commercial product's signal and its original author withdrew it. If the network depended
on it completely, a problem there would end the project. The program therefore uses a small interface: *broadcast a
frame*, *connect*, *send and receive bytes*, *busy*, *signal quality*. Mercury is the first alternative to test.

Everything needed from Xara exists today:
- Broadcast: KISS "generic" frames on port 8100, which carry any bytes unchanged. APRS uses the same port.
- Connection: command and data ports 8300/8301.

## 6. On-air protocol

### Frames on the home frequency

| Frame | Purpose |
|---|---|
| Beacon | Who I am, where, what I offer, three stations I hear |
| Invite / Accept / Decline | Agree on a channel |
| Part / Got | A message in parts, for a radio that stays on one frequency; which parts are there |
| Short message + receipt | Text too short to be worth a channel change |
| Route query / answer | "Who can reach W1XYZ?" |
| Mail waiting | "I hold messages for you" |

**Beacon, at most 21 bytes, one frame, about 6 s:**

| Bytes | Content |
|---|---|
| 1 | Version and type |
| 4 to 8 | Call sign in plain ASCII, then a byte with the suffix (`W5PL` takes 5) |
| 2 | Grid square, 4 characters |
| 1 | Flags: attended, will relay, holds mail, bandwidth |
| 1 | Sequence number |
| 1 | Sum of the bulletins held; different from yours = something to exchange |
| 9 | Three neighbours: 2-byte short code for the call, 1 byte signal and age. Two if our call has 6 or 7 characters |

**Beacon now.** An operator at the station may ask for a beacon, at most one a minute. An unattended station can't.

**Introductions.** A short code means nothing to someone who never heard that station. So every second beacon (every one when
they are an hour apart) may introduce one that a neighbour heard twice at least doesn't seem to hear: call sign and grid
square packed in 7 bytes, in place of two neighbours. That is done twice, an hour apart, then every 6 hours or when it
has moved. After that the short code is the "still there" sign. A beacon is one burst of fixed length either way, so this costs no airtime. The page uses it to show stations that only others hear, with the route.

Different ones go out each time, so four beacons share twelve neighbours, or eight. A beacon an hour; every 15 minutes in test mode,
which a simulation of six kinds of network found costs about three times the airtime for no better delivery (RESULTS.md).
A neighbour is remembered for three beacon intervals, two hours at least. Short codes can clash; when a code
is unknown or ambiguous, the router asks before using it. The interval stretches when the channel is busy, with
random timing and always listening first.

### Agreeing on a channel

```mermaid
sequenceDiagram
  participant A
  participant B
  Note over A: Picks 3 from the channel list
  A->>B: Invite: 3 channel numbers, message size (home)
  Note over B: Listens about 3 s on each, picks one
  B->>A: Accept: channel 7 (home)
  Note over A,B: Both tune, listen again
  A->>B: Connect and transfer (channel 7)
  Note over A,B: Disconnect, both return home
```

- This costs about 35 seconds, so it is used only when the transfer would hold the home frequency for over 25 seconds.
- No link within 45 seconds: both return home by themselves. There is also a hard limit per visit, so no station is
  ever lost on another channel.
- **Lost packets:** if nobody calls on the channel within 10 seconds, the station asked goes home, repeats its Accept and returns,
  up to three Accepts in one minute. The asking station waits until the other is home again, then repeats the question with
  another channel first: three questions in all, or one if the message also fits on the home frequency. After that such a
  message goes out there. If both ask each other, the last question heard counts.
- Channel lists are shared files with a version number. Both stations must have the same version.
- A radio that is tuned by hand can still take part: it declines and stays home.
- While away, a station can't hear the home frequency. Others see "away" and wait.

### A radio that stays on one frequency

With `tune = no` a station has no channels. A flag in its beacon says so, another says that a station takes parts (beta 9 on).
A message to or from it goes on the home frequency in up to 8 parts, 150 characters in all. A part is two pieces of the modem at
its middle speed, 11.3 s: whole broadcasts of that length need about 5 dB more. After three parts (four if one would be left
over) the sender asks, and the other answers with a bit for each part it has; only the missing ones go again. When all are there
it sends the usual receipt. The sender pauses 3 to 7 s between parts so that others get in, listens before each, and gives up for
a while after three rounds without progress. An invitation to such a station is answered with "I stay here". Bulletins
and direct connections need a channel and are left out.

Also between stations that can change channel, parts are used when the signal is too weak for a connection (-10 dB or less).
A path is judged by both directions: the message needs the one, its short receipt the other.

### Shorter messages

A station that reads packed text and brief frames says so with a bit (4) in its beacon. Everybody else gets what beta 14 sent.

- **Packed text:** `docs/TEXT.md`. In a message with the full header, 8 is added to the kind. In connections also chat (record 16).
  Bulletins sent to a whole channel stay plain, since not everybody there may read them.
- **Brief** (frame 13): a message or receipt from its author straight to the addressee. After the type and the sender's call sign in
  plain text: 3 bytes that stand for the addressee, 1 byte (1 receipt, 2 packed, 4 time in full, 16 and up the attempt), the
  number (2), the time in minutes (3; only its lowest byte if the message is at most 200 minutes old: the addressee takes the last such
  minute up to 28 from now), and the text. Every try is the same frame, byte for byte, so a modem can add up copies that failed. Everything else a message has follows from these.
- **Brief part** (frame 14): the same in parts, always with the time in full, so that every try gives the same parts.

The 3 bytes are the call sign's short code and one byte of another sum (`Call::mark`). Two call signs in 16 million share them. A
station that knows of another one with its own three bytes takes no brief frames and its beacon says so; a sender that knows two
such stations writes the call sign in full; and a receipt counts only from the station the message was sent to. What remains: a
station that never heard of its double could show a message meant for that one. The sender would still not count it as arrived.

After three failures in a row the fourth try is the old way, in case the station went back to an old version unheard.

### Direct connections

For chat, files and reading another station's bulletins. One operator calls: a Direct frame names the frequency and the
width, so the lists needn't match. Built and tested on simulated audio.

- **500 Hz** is accepted by itself, also by a station with nobody there. It then offers its bulletins, keeps chat lines for
  its operator, and declines files.
- **2300 Hz** needs the other operator to press Accept. When either one leaves, the connection ends at once.
- Files up to 200 kB, only after the receiver accepts, checked by CRC-32, never overwriting anything. Chat overtakes them.
- File area: what the operator puts into the folder `shared`. The list is asked for as a bulletin of the author `FILES`, which is
  nobody's call sign: an older program answers in words, where a new kind of record would make it hang up. 15 names at a time.
  `Fetch` names a file, how much of it is here already and its CRC-32; the answer is the offer and at once the pieces, the rest
  only if the sum still fits. At 500 Hz up to 10 kB, refused at both ends; the list shows everything. Files sent by hand, which
  the other operator accepts, may be larger.
- Ends after 10 minutes without traffic, 2 hours at most, 20 minutes with an unattended station. Plain-text call sign every
  9 minutes.

### Nobody at the radio

The operator says so on the page, or gives no sign for 30 minutes. The station then goes on alone, which is the default, or
stops with `unattended = no`. Alone: 500 Hz only (or FM), inside the segments, at most 10 minutes of transmitting an hour.
Transmitting is never switched *on* without the operator, not after a restart either. 97.109(d) and good sense call for a way
to stop it from afar: `openqtc stop`, for instance over ssh.

### Routing

HF paths come and go by the hour, and hearing someone doesn't mean they hear you. So the network passes messages from
station to station and doesn't attempt a live connection across several hops.

1. **Neighbours.** Each station records who it hears and how well. Seeing itself in another station's list proves the
   path works both ways. Only two-way paths are used for routing.
2. **Two hops** come free from beacons. Further away, the router sends a query, limited to 3 hops.
3. **Choice of route:** the least total airtime, using measured signal and success at this hour on earlier days.
4. **A broken connection.** The other station may only have restarted, and then knows nobody. Whoever holds mail for it tries again
   after about a minute; whoever doesn't sends its next beacon early and names the lost station first. One short signal, not both.
5. **Handover.** An answer of "I already had that one" sends the message another way. The next station confirms it has stored the message. Until then the sender keeps it.
6. **Delivery receipt** returns to the sender by the same method. Without one the author sends again, three times on the first day and then daily;
   the addressee still shows the message once.
7. **Loop protection:** unique message number, list of stations passed, hop limit of 5, expiry (14 days at most, own and relayed messages set apart).
8. **Fairness:** each station sets who it relays for, how much per hour, and its largest message. Relay is off until the
   operator turns it on.

The screen always shows the state honestly: *waiting, handed to K1ABC, delivered, expired*.

### APRS

- Standard APRS frames, so existing HF APRS stations see us and we see them.
- Our own frames would use airtime there that others can't read, so network traffic stays on its own home frequency.
- One receiver hears both only if they fit in the same 3 kHz. Two modem copies with the audio shifted might do that.
  It is an idea to test, not something to count on. Until then: a schedule, or a switch.

### BBS

- **Terminal (client):** connect to a station over a modem connection and use its BBS as plain text. That should work
  with any BBS that accepts a plain VARA-type connection, including APRStac's if its VARA port works on HF (untested).
- **Own BBS (server):** boards, private mail and a file area on each station that turns it on. Same storage as the
  message inbox, so mail left on the BBS and mail sent by relay are one mailbox.
- **Between our own stations** the program asks for lists and messages in a compact form and shows them as normal
  pages. Menus and prompts are not sent over the air, which saves most of the airtime of a classic BBS session.
- **Reading through a relay:** request a bulletin by number and it comes back as a stored message. A live BBS session
  across several hops is not planned; it would be too slow.
- BBS sessions move off the home frequency like any other long traffic.

### Sharing bulletins between BBSs

A bulletin posted on one BBS can spread to the others, hop by hop, as packet BBS networks and Usenet did.

1. Each bulletin gets a permanent number: the call it was posted at plus a counter, e.g. `W5PL-0042`. A station that
   already has that number never takes it again, which also stops loops.
2. The beacon has no room for a list, so a flag bit says "new bulletins". Neighbours that want them connect.
3. If the invited station already has the same set, it says so and no connection is made. Otherwise the two compare a short summary per board (the newest number from each station), then send only what the
   other lacks. Missed days catch up the same way.
   **When three or more neighbours lack something,** one 6-second call on the home frequency names a channel; all who
   need it tune there and hear it once. Connections only fill in what was missed.
4. Each station chooses the boards it carries, largest size, oldest age and which neighbours it exchanges with.
5. Each bulletin has a reach: *this BBS only*, *neighbours*, or *everywhere*, plus an expiry date. The default is
   *neighbours*.
6. The author's call and the stations it passed through stay visible. An author can take a bulletin back: the text goes,
   an empty one keeps its number, so that boards still compare as equal. Who has the text keeps it. Removing someone
   else's only hides it here. The empty one is the "removed" answer: a station that lacks the number gets it with its next
   routine comparison, in about 20 bytes, and shows nothing; it is never called out for, and a station that receives it calls
   nobody about it. Asked for in a direct connection, it is sent as it is, and the page reads "removed"; a number never seen
   is answered in words. The beacon's sum doesn't change when a bulletin is taken back, so stations that have it don't connect.

Private mail is different: it follows one route to one station (see Routing) and is not copied to every BBS. It is still
readable on the air.

**Cost.** With 20 stations a bulletin needs 19 transfers. For 500 bytes, allowing about 50 s each to move and connect,
that is roughly 20-30 minutes of total airtime, spread over hours and over several channels. So boards carry short text;
files stay where they were posted and are fetched on request. Bundling several bulletins into one connection helps most.

**Unattended.** Starting an exchange with nobody at the controls is limited to the segments in section 4.

### Winlink

Three separate things, from easy to hard:

| Part | What it gives | How | Doable |
|---|---|---|---|
| **A. Own mailbox** | Read and send your Winlink mail in the same page | Run Pat in the background. yaesu-netradio already does this with Xara | Yes, proven |
| **B. Mail through the network** | A station out of reach of a gateway sends short mail via relays to one with internet | That station passes it to Winlink's APRS mail service, APRSLink | Likely; short text only |
| **C. Real gateway** | Any Winlink user can call your station | Winlink's own gateway software and approval | Possible, but on Winlink's terms |

- **A** shares the radio: opening a Winlink session leaves the home frequency and returns afterwards, like any other
  channel visit. Mail stays in the sender's own Winlink account.
- **B** must never send a Winlink password over the air. As remembered, APRSLink logs in with a challenge that asks for
  a few characters of it; check that against Winlink's current instructions. The bridge station is the first to forward,
  so 97.219 applies to it, and third-party limits apply to mail for non-hams. Off by default.
- **C** is not to be re-created here. The program would hand the radio to the approved gateway software at set times. One
  radio can't watch the home frequency and serve gateway users at once, so a real gateway wants its own radio.

To check first: Winlink's gateway approval rules, which software it accepts for VARA on HF, and whether a third-party
bridge (B) is welcome. Its site refused automatic reading, so none of this is confirmed yet.

## 7. Best parts to keep

| From VarAC | From APRStac | New |
|---|---|---|
| Calling frequency and move to a slot | Map and stations | Shared neighbour lists |
| Mail left with a third station | APRS messages and gateways | Automatic multi-hop routing |
| Signal reports in chat | BBS-style boards and files | Confirmed handover at each hop |
| Alerts, canned texts | Runs as a server with a web page | Replaceable modem, published protocol |

These come from public descriptions. VarAC's program is not to be examined or copied.

## 8. Code base

**Recommendation: a new program, not a fork.**

- **Language:** Rust. One file to install on each system, and Xara is Rust too. The page is plain HTML.
- **Licence:** GPL-3, as for yaesu-netradio.
- **From yaesu-netradio:** the APRS reader, map, and VARA page ideas.
- **From OpenSlot:** its licence permits reuse. Its rig control is a candidate. Its VarAC protocol code and its
  encryption option stay out.
- **Reticulum** already routes between stations, but encryption is built into it, so it isn't the base for this.

## 9. Build order

Each stage must pass its test before the next one starts.

1. **Protocol and simulator. Done, 2026-12-21.** Frames, neighbours, routing, handover and channel change between simulated stations with
   fading, collisions and one-way paths. *Test: 20 stations, no lost or looping messages, home channel under 25 % busy. One bulletin
   reaches every reachable BBS once.*
2. **Real modem, no radio. Done, 2026-12-21.** Two to four copies of Xara joined by audio on one computer. *Test: messages and channel
   changes work through the real modem.*
3. **First station program. Done, 2026-12-21,** without the Winlink mailbox. Web page with stations, chat, inbox and BBS terminal; APRS; receive-only at first.
4. **On the air, two stations.** *The program is ready and tested on simulated audio (2026-12-22), with direct connections, bands, 2 m FM and unattended operation; not on the air.* Two stations, both attended, direct messages and channel change.
5. **Three stations.** One relays between two that can't hear each other. This is the proof of the whole idea.
   The Winlink mailbox (part A) can be added at stage 3 or 4, since Pat does the work.
6. **Growth.** Own BBS with boards and files, bulletin sharing between BBSs, gateways, installers, the second modem, published protocol document.

Stage 1 answers the main doubt, whether routing works at these speeds, before anything is transmitted.

## 10. Main risks

| Risk | Answer |
|---|---|
| Too few users for a relay network | Useful with two stations from the start; APRS works with everyone today |
| Home frequency fills up | Short beacons, adaptive interval, long traffic moves off; simulate first |
| Interference to others | Listen before every transmission, chosen channel list, time limits |
| Xara's status | Replaceable modem from day one |
| Unattended operation | Home frequencies inside the segments; the Attended switch |
| Radio stuck on a channel | Timers at both ends that always return home |

## 11. Frequencies

1. **Decided 2026-12-22:** 80 m to 2 m, with FM on 2 m, and since 2026-12-28 on 70 cm. Signals are 500 Hz wherever a station can be
   unattended. 2300 Hz is only for direct connections with an operator at both stations. Proposed dials, kHz, USB:

   | Band | Home | Channels, 500 Hz | Direct connections (w = 2300 Hz) |
   |---|---|---|---|
   | 80 m | 3591.0 | 3589.0 3592.0 3597.75 | 3594.0 3595.0 3565.0* 3567.0* 3570.0w |
   | 40 m | 7102.75 | 7099.5 7102.0 7119.0* | 7100.25 7101.0 7114.0* 7115.0* 7116.0* 7117.0* 7118.0* 7121.0w |
   | 30 m | 10143.0 | 10141.25 10142.0 10147.0 | 10144.0 10145.0 10147.0 |
   | 20 m | 14097.0 | 14094.5 14095.25 14096.0 | 14114.0* 14115.0* 14116.0* 14117.0* 14118.0* 14120.0w 14123.0w |
   | 15 m | 21092.0 | 21093.5 21095.5 21097.5 | 21109.0w 21111.5w |
   | 12 m | 24925.0 | 24925.75 24913.0* 24909.0* | 24911.0w |
   | 10 m | 28132.0 | 28134.0 28137.0 28140.0 | 28107.0w 28109.5w |
   | 6 m USB | 50345.0 | 50348.0 50351.0 50354.0 | 50360.0w 50365.0w |
   | 2 m USB | 144240.0 | 144243.0 144246.0 144249.0 | 144255.0w 144260.0w |
   | 2 m FM | 145570 | 145510 145670 145690 | the same |
   | 70 cm FM | 441025 | 441050 441075 441000 | the same |

   144.390 MHz, the APRS frequency, is refused for everything, with 10 kHz on each side.

   \* Outside the segments of 97.221(b): used only when a station with an operator makes the call. 17 m has too little room.

   - 40 m is crowded everywhere in its 5 kHz: 56 to 165 Winlink gateway channels overlap any spot.
   - 20 m sits below the beacons, since VarAC and Winlink fill 14100.5 to 14112.
   - 6 m and up: automatic stations may use any data frequency, so band plans and local coordination decide.
   - 70 cm: ARRL's suggested packet channels; reasons and sources in docs/TWO-RADIOS.md. The program takes 438 to 450 MHz only, by our own
     choice: below are weak signals, satellites and links, and 420 to 430 is closed near the Canadian border.

   From Winlink's gateway list of 2026-11-13, a survey of VarAC's published frequencies and commonly known calling frequencies. **Nobody has
   listened there yet.**
2. **Choosing in the page.** The operator switches bands on and off and picks each home frequency in the Settings tab. The
   choice goes through the same check as the settings file (whole signal inside 97.221(b), at least 750 Hz from the channels;
   15 kHz in FM) and is written into the file in place, remarks kept; a band switched off keeps its own frequencies on a line
   starting `#off`. Channels stay in the file only: they must match across the network in order, and a list is easy to get
   wrong in a form. Changing the frequency in use switches transmitting off; the radio is retuned only when nothing is being
   sent and no connection is open.

## Sources

- FCC rules: 47 CFR [97.113](https://www.law.cornell.edu/cfr/text/47/97.113),
  [97.115](https://www.law.cornell.edu/cfr/text/47/97.115), [97.119](https://www.law.cornell.edu/cfr/text/47/97.119),
  [97.219](https://www.law.cornell.edu/cfr/text/47/97.219), [97.221](https://www.law.cornell.edu/cfr/text/47/97.221)
- [APRStac FAQ](https://aprstac.com/faq.html), [APRStac documentation](https://aprstac.com/docs.html)
- [FreeDATA](https://github.com/DJ2LS/FreeDATA), [JS8Call](https://github.com/js8call/js8call),
  [JS8 guide](https://wiki.oarc.uk/js8)
- [Mercury](https://github.com/Rhizomatica/mercury), [ARRL on Mercury](https://www.arrl.org/mercury)
- [VarAC overview](https://hamradio.my/varac-hf-digital-chat-emcomm/)
- Airtime: computed from Xara's level tables, 2026-12-21
