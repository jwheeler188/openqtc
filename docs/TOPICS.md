# Topics as group messages

**An idea that was simulated on 2026-12-28. Nothing of it is in the program.**

Each bulletin belongs to a topic. A station follows the topics it wants and copies only those. A topic then works like a group: anyone who follows it posts once, and every follower gets it.

## What it costs

20 simulated stations on 40 m, 60 ordinary messages a day besides, 2 days. Airtime of all stations on all frequencies, for one post until every member has it. "Short" is 20 to 150 characters, "long" 300 to 900.

| Post, members | Message to each member | Copied to all 20 stations | Topic |
|---|---|---|---|
| short, 5 | 9 min | 9 min | 4 min |
| short, 10 | 22 min | 10 min | 6 min |
| short, 20 | 43 min | = topic | 10 min |
| long, 5 | 19 min | 23 min | 8 min |
| long, 10 | 36 min | 21 min | 14 min |
| long, 20 | 70 min | = topic | 22 min |

Topics: 48 runs, margin 1 to 2 min. The other two columns: 16 runs, margin about twice that.

- **It is slower for small groups.** Half the members have a short post within 29 minutes with 5 members, 19 with 10 and 9 with 20. A message to each takes 3 to 19 minutes. The last 10 % take 6 to 8 hours either way, since those stations are off the air.
- **In the end everybody had every post**, also without anyone passing on topics they don't follow. Having stations carry a topic for neighbours who can't hear each other cost two to four times the airtime and reached nobody else. In a wider or thinner network that may differ; not simulated.
- **Stations must say in the beacon which topics they follow** (about two bytes, not counted here). Without it, every pair has to connect once just to find out: 78 connections a day instead of 31 in a trial of 3 runs.
- **Several groups:** with 4 topics half of all bulletin connections found nothing to do, because the beacon has only one checksum for all of a station's bulletins. A checksum per topic would save those.

## Reading along

A station near two others who are exchanging a topic could simply listen and keep a copy. Nothing on the air is encrypted, and `xara-monitor` follows other stations' connections already.

How much it gets, measured with the real modem through simulated fading, 16 connections each: whole pieces of 160 bytes, in a 500 Hz connection.

| The two hear each other at | Reader 6 dB weaker | 3 dB weaker | as well | 3 dB better |
|---|---|---|---|---|
| -3 dB | 1 % | 24 % | 79 % | 96 % |
| 3 dB | 25 % | 71 % | 96 % | 99 % |
| 9 dB | 40 % | 81 % | 96 % | 100 % |

The two connected stations choose a speed for their own path, and nobody repeats anything for the reader. What it misses it gets later in the ordinary way.

| Topic, short posts | one radio, stays home | one radio, goes along | second receiver on all channels |
|---|---|---|---|
| 5 members | 3.6 min, half within 29 min | 4.2 min, 27 min | 2.9 min, 14 min |
| 10 members | 5.6 min, 19 min | 6.6 min, 18 min | 6.0 min, 7 min |
| 20 members | 9.7 min, 9 min | 8.2 min, 9 min | 8.6 min, 7 min |

- **With one radio it isn't worth it:** no difference beyond the margin, and the station is away from the home frequency meanwhile.
- **A second receiver (an SDR) makes posts arrive sooner**, in about half the time with 5 or 10 members. With one group it saved no airtime beyond the margin; with 4 groups, 10 to 15 %.
- Here every station has the second receiver. It hears as well as the radio does, but nothing while its own station is transmitting or connected. Overload by strong signals and the computing power for a decoder per channel weren't simulated.

The simulated changes to the program are kept outside this repository, as they aren't meant for a release.
