# Net mode: a proposal

Several stations share one conversation, and one of them, the net control station (NCS), decides who sends when. Status:
proposal of 2026-12-27, simulated but not built, additions decided by W5PL on the same day. Asked for by a tester. Times are calculated from the program's own frame sizes and
Xara's 500 Hz speeds, with 3 s between transmissions. Unless marked *simulated*, they assume that everything is heard the first time.

## In short

- A net has its own frequency. The home frequency is only used to announce it.
- An operator is at every radio. There is no automatic net.
- Everybody reads along: each line is sent once, for all.
- NCS gives out turns as a list with fixed times, so stations that can't hear each other don't collide.
- Hearing three or four stations at once is a later step, for NCS only. In simulated sound with real modems it works. With 8 to 12
  stations, three at once would save about a quarter to 40 %.

## What an operator sees

**Starting one.** Tab *Net*, button *Start a net*: name, frequency, start time, longest duration (60 minutes unless changed).
The program announces it on the home frequency: 6 s each time, at most three times.

**Joining.** Others see "Q1AA starts *Sunday net* on 7118.0 kHz in 5 minutes" with a *Join* button. The radio changes by itself.
With `tune = no` the page says what to set the dial to, and the operator presses *Ready*. Nobody is ever moved without pressing something.

**During the net**
- The conversation in one column, each line with its call sign, number and signal report
- The list of stations: who has checked in, whose turn it is, who wants to speak, who has gone quiet
- Members: a text field, *I want to speak*, *Nothing from me*, *Urgent / Short Time*, *Fill in a form*, *Leave*
- NCS also: *Next round*, *Who wants to speak?*, *Call this station*, *Ask for late stations*, *Hand over*, *Send a form*, *Poll*, *Close the net*

**Ending.** NCS closes the net, everyone returns to the home frequency, and each station keeps the log. NCS can post a summary as a bulletin.

## How it runs

```mermaid
sequenceDiagram
  participant N as Net control
  participant A as Station 1
  participant B as Station 2
  Note over N,B: Home frequency
  N->>B: Net on 7118.0 in 5 minutes
  Note over N,B: 7118.0 kHz
  N->>B: Net is open, check in
  A->>N: Here, one message for the group
  B->>N: Here, nothing
  N->>B: List: 1 = A, 2 = B. Turns: 1
  A->>B: Line 1
  N->>B: Line 1 received. Who wants to speak?
```

1. **Check-in.** Each station picks one of several time windows at random. NCS answers with those it heard, and asks again until
   nobody new comes. Stations on the last net's list can be given a fixed window straight away.
2. **The list.** Everyone gets a number, 1 to 30. From then on one byte stands for a call sign when NCS gives out turns.
3. **Turns.** One transmission of NCS names the stations in order. Each has a fixed window counted from the *end of that
   transmission*, not from the station before it. So it doesn't matter if two members can't hear each other.
4. **Lines.** Up to about 90 letters, one transmission. Longer text takes several turns.
5. **Repeats.** NCS's next transmission says which lines it received. A missing one gets another turn. A member that lacks a line
   says so in its own turn, and NCS sends the missing lines together.
6. **Late stations.** Every few rounds there is an open window for newcomers. They get the last five lines, not the whole evening.

**Two styles**

| | Round | Raise a hand |
|---|---|---|
| Who gets a turn | Everybody, in order | Those who asked |
| Good for | Check-ins, reports, emergency practice | Conversation, larger groups |

**A long exchange between two stations** leaves the net: NCS sends them to another frequency with the direct connection that
exists already, and they come back. That is how traffic nets have always done it.

## How long it takes

| Transmission | Time on the air |
|---|---|
| Check-in, turn list, "nothing", very short text | 6.3 s |
| A line of 45 to about 90 letters | 11.3 s |

Whole rounds, pauses included:

| | 4 stations | 8 stations | 12 stations |
|---|---|---|---|
| Check-in, each called separately | 1.2 min | 2.5 min | 3.7 min |
| **Check-in, in order from one list** | **0.8 min** | **1.4 min** | **2.0 min** |
| Check-in, three at once | 0.6 min | 0.9 min | 1.2 min |
| A line from each, called separately | 1.6 min | 3.1 min | 4.7 min |
| **A line from each, in order** | **1.1 min** | **2.1 min** | **3.0 min** |
| A line from each, three at once, then repeated for all | 1.1 min | 1.6 min | 2.1 min |

It is a directed net and not a chat room. Up to about 12 stations it stays pleasant. The turn list alone brings most of the gain.
Repeats on a poor band come on top.

"In order" needs a list of who is there. The first check-in of a new net has none, see the next table. The last row counts about 60 letters a line, and the repeat for all goes at a faster
speed that needs about 5 dB more signal.

**Simulated**, with an average signal of 0 dB, fading, lost transmissions and repeats, 400 nets each. One pair in seven can't hear each other
at all. NCS counts as a station.

| | 4 stations | 8 stations | 12 stations | 20 stations |
|---|---|---|---|---|
| First check-in of a new net, random windows | 2.6 min | 4.4 min | 6.3 min | 10 min |
| Stations found that way | 85 % | 81 % | 82 % | 82 % |
| Extra time when two members also call for those NCS can't reach | 2.7 min | 3.3 min | 3.5 min | 4.2 min |
| Stations found then | 98 % | 99 % | 99 % | 99 % |
| A line from each, without / with relayed stations | 1.0 / 1.3 min | 2.1 / 3.2 min | 3.1 / 4.7 min | 5.1 / 7.8 min |
| Lines that reach NCS, up to three turns | 96 % | 96 % | 96 % | 96 % |
| Lines everyone has, before / after the closing check | 95 / 99 % | 91 / 99 % | 88 / 97 % | 85 / 97 % |
| Closing check after three rounds | 2 min | 6 min | 11 min | 24 min |

What follows from it:

- **The turn list works.** No two turns overlapped in any run, although stations knew the time only to within a second.
- **Keep the list from last time.** Check-in is the slowest part of a new net, and the roll call (addition 10) removes most of it.
- **Relays are worth it but expensive.** They bring in nearly everybody, and make a round about half longer. NCS decides whether to call for them.
- **The closing check is too slow for a large net.** NCS can end it at any time. The log then marks the lines that are missing.
- On a poor band (-8 dB) with 12 stations, 90 % are found, 77 % of the lines reach NCS and 85 % reach everybody. The net still runs, but not well.

## Which frequency

- NCS picks it and listens first, the program also checks. The suggestion is one of the band's direct
  frequencies, 7118.0 kHz on 40 m.
- With operators present the net isn't tied to the segments for automatic stations. It must stay in the data part of the
  band that everyone's license covers.
- While away, stations don't hear the home frequency. Mail for them waits, as it does during a direct connection.
- **If NCS disappears,** the backup net control station (BNCS), named in the list, takes over. It counts one minute of silence from the end of
  the turns it knows of, then asks twice whether NCS is there. Anyone who heard NCS lately answers, and any signal at all counts as an answer.
  Simulated: it takes over 4 to 5 minutes after the loss, and in 3600 net hours with NCS present it took over wrongly in one setting only, a poor band
  with 6 stations, about once in 50 hours. The simple rule of 3 minutes without NCS was wrong up to 13 times an hour, because a round of 20 stations lasts longer.
- After that about 70 to 85 % of the members hear BNCS directly. The others need a relay.
- Without a BNCS everybody goes home after 5 minutes of silence.

## Several stations at once

One SSB receiver passes about 300 to 2700 Hz. Xara's 500 Hz signal measures 580 to 720 Hz, and about 1070 Hz at its fastest
speed, counting everything down to -26 dB. The outer parts carry little, so signals may stand closer together than that.

- **Members need nothing new.** For its turn a station moves its dial, sends, and moves back: 750 Hz down, not at all, or up with
  three slots; 300 or 900 Hz down or up with four. A radio without computer control can't move. It fits the middle of three slots, but none of four.
- **NCS needs** a part that shifts the received sound, and one listening modem for each slot. It transmits in the middle only.
- **What it costs:** the stations can't hear each other, so NCS repeats their lines. For check-ins that isn't needed, so they gain most.

**Simulated** with real modems, fading, noise and a receiver filter of 300 to 2700 Hz. How often a transmission was read, averaged over the slots:

| | 6 s, -6 dB | Line, -5 dB | Fast, +3 dB |
|---|---|---|---|
| Alone | 99 % | 99 % | 100 % |
| **Three**, the others equally strong | 99 % | 99 % | 100 % |
| Three, the others 20 dB stronger | 99 % | 97 % | 100 % |
| Three, the others 30 dB stronger | 97 % | 92 % | 100 % |
| **Four**, the others equally strong | 94 % | 98 % | 100 % |
| Four, the others 10 dB stronger | 94 % | 96 % | 100 % |
| Four, the others 20 dB stronger | 72 % | 72 % | 98 % |

- Three at once tolerates large differences. Four need NCS to group stations within about 10 dB of each other.
- Radios up to 50 Hz off frequency did no harm in either case. Overdriven transmitters cost three stations at most a few percent.
- As a check, stations in the same slot or 300 Hz apart were practically never read, and at 500 Hz the shorter ones only half the time.
- 24 transmissions per slot and row for three, 48 for four, so differences of a few percent mean nothing.

**Not simulated,** and what a test on the air has to show: the receiver's automatic gain and its noise next to a strong signal, noise from other
transmitters, and four modems at once on a small computer. On the Raspberry Pi 4 measured, one modem used about 11 % of one of four cores.

Suggested: build it for three, and offer four when all radios can be tuned by computer and the signals are similar.

## On the air

- **One new frame type, 15**, the last free one. Its second byte says what it is: announcement, opening, check-in, list, turns,
  line, repeat, form, poll, handover, closing. Older versions ignore it, so they aren't disturbed, but can't join.
- **Every transmission carries its sender's call sign in plain text**, as today. NCS repeats a line under its *own* call sign and
  names the author in the content.
- **Nothing is encrypted.** Text is packed with the published table (`TEXT.md`), so anyone can read along.
- **Repeats are identical** byte for byte, so that a modem can add up copies that failed.
- A line fits in 41 bytes: 8 for the header, 33 for packed text.

## Run the simulations

`cargo run --release -p openqtc-sim --example net` and, in `tools/xara-lab`, `cargo run --release --example three -- 48`

## Rules (United States)

`RULES.md` has the reasoning about operators, frequencies and signal width. For a net:

- The program sends only while its operator is there. No sign for 10 minutes: it says "gone quiet" and gives up its turn.
  This is shorter than the usual 30 minutes, because a net runs outside the segments for automatic stations.
- NCS repeats what others wrote and must be able to stop it: *Hold this line* on its page.
- Third-party messages follow the same rules as on any other net.

This is a careful reading by amateurs, not legal advice.

## Additions

**From the start**

1. **Urgent / Short Time.** One press asks for the next turn. NCS's page shows it above everything else.
2. **Backup net control station (BNCS).** Named when the net opens, takes over when NCS drops out. NCS can also hand over on purpose.
3. **Who hears whom.** Each check-in carries the signals it has. NCS gets a table and sees who should relay, or run the net.
4. **Relay by a member.** NCS can't hear station 7, station 3 can: NCS asks station 3 to repeat it.
5. **Reading along without joining.** See *Listeners* below.
6. **Net log.** See *The log* below.
7. **Practice.** A net with simulated stations in the demo, so that NCS can learn it without transmitting.

15. **Writing ahead.** What you write waits until your station is called, and you can change it until then. See *Writing ahead* below.

**Later**

8. **Regular nets.** "Sundays at 20:00 on 7118": the page reminds you. An operator still starts it.
9. **Quick poll.** Yes, no, or a number from everyone, one 6 s transmission each. Suits three at once.
10. **Roll call.** A saved list of members, so a club net starts with fixed windows. It belongs to the local operator, who can add,
    change and remove call signs at any time, also during the net.
11. **Forms.** See *Forms* below. They also make check-ins simpler, so a check-in form comes with the first version of forms.
12. **Summary.** NCS posts the net's result as a bulletin, for those who weren't there.
13. **Announcement over the internet.** Name, time and frequency of a net through the MQTT sharing, if it is on. Never its text.
14. **FM on 2 m or 70 cm.** The same net locally, several times faster. Can be simulated, but has to wait for a second station within
    range before it is tested on the air.

### Writing ahead

Asked for by a tester, added 2026-12-28.

- The text field is always open. *Send when called* puts the text in your own waiting list. It is on your computer only: nobody sees it, and it costs no
  time on the air.
- **You can change, reorder or delete it until your turn begins.** The program takes the first text in the list at the moment it starts to transmit. From then on
  it is fixed, because repeats must be identical.
- The page shows how much fits: about 90 letters a turn. Longer text says "needs 2 turns" before you send it.
- With something waiting, your station says so at check-in, and in the style *Raise a hand* it raises the hand for you. With nothing waiting it
  answers "nothing", as before.
- If others have spoken since you wrote it, the page says "4 new lines since you wrote this", so that you can change it.
- **It doesn't replace the operator.** If there is no sign of you for 10 minutes, the station gives up its turns and the text stays in the list. When the net closes, what
  is left stays too, and can go out as an ordinary message or bulletin.

### Listeners

Someone without a license has no call sign, and must not enter an invented one: every call sign is taken as real, and it goes out
on the air. So a listener enters none.

- The program can do this already: `openqtc listen` needs no call sign and contains no way to transmit. It isn't a switch that
  someone could turn on by mistake, the transmitting part isn't running.
- What is missing is the way there. The setup asks first: *Are you a licensed operator?* With *No* it skips the call sign, the radio's
  transmit settings and the sharing login, and starts the listening program.
- The page then shows "Listening only" in place of a call sign, and the net's lines without a list of buttons.
- NCS and the others never see a listener, because it sends nothing. A licensed station can follow a net the same way without joining.
- The program can't check a license. It refuses what can't be a call sign, no more.

### The log

- Every station writes its own log during the net: stations, times, signals, text. *Save* makes a text file or a table (CSV).
- **No automatic transfer of the whole log.** Everyone has read along, so nearly all of it is there already. Sending all of it again
  would take minutes.
- Instead, closing the net includes a check: NCS sends the number of lines and a checksum in one 6 s transmission. Only a station
  that lacks something answers, and only the missing lines are repeated. After that all logs hold the same text.
- Who came late can ask NCS for the full log over a direct connection, or gets the file by email.

### Forms

- A form is a list of questions, each with fixed answers to pick from, and *Other* with a short text.
- On the air goes the form's number, one byte per picked answer, and the text of *Other*. A form with 8 answers and no text fits in
  one 6 s transmission, where the same report written out would take 11 s or more.
- Some forms come with the program: check-in, welfare message, damage report, weather report. So their questions are never sent.
- NCS can write its own. Its questions are sent once before use and kept by the stations, recognized by a checksum.
- NCS sees all answers as one table, and it goes into the log.

**Would leave out:** private lines within a net (everyone can read them anyway), files to everybody (they block the net for
minutes), and nets that run without operators.

## Steps

| Step | What | Done when |
|---|---|---|
| 1 | Simulate the turns: 4 to 30 stations, poor band, stations that can't hear each other, NCS lost | **Done.** No overlaps; at 0 dB 97 % or more of the lines reach everybody with up to 20 stations and 95 % with 30; 85 % at -8 dB with 12 stations |
| 2 | Test several at once with real modems and simulated sound | **Done.** Three: neighbors up to 30 dB stronger. Four: about 10 dB |
| 3 | Build the net, one station at a time, with additions 1 to 7 and 15 | Works with real modems on simulated radio, next to older versions |
| 4 | First net on the air with 3 or 4 testers | They get through a check-in and two rounds |
| 5 | Additions 8 to 13, and several at once for NCS | Used on a real net |
| 6 | FM on 2 m | Two stations within range of each other run the program |

## To decide

1. **Style:** start with *Round*, *Raise a hand*, or both? Suggested: both, since the turn list is the same.
2. **Frequency:** fixed net frequencies for every band, or whatever NCS picks? Suggested: NCS picks, with a suggestion.
3. **Largest net:** suggested 30 in the format, and a warning on NCS's page above 12.

4. **Several at once:** three, or also four? Suggested: three first, the format has room for four.

Decided on 2026-12-27: the additions above, listening without joining, simulations before anything is built.
