# OpenQTC

Open source messages, bulletins, chat and small files between amateur radio stations, passed on from station to station.
It runs over the VARA-compatible Xara modem, and you work it from a page in your web browser. QTC is the Q code for "I have messages for you".

> **Beta, looking for testers.** Beacons, short messages and a longer one have gone between stations on the air (40 m), and a first direct connection came up. Files and most of
> what is new **have only run on simulated audio**. Transmitting is off at every start. Once on, it stays on when you leave and goes on by itself (`unattended = no` stops it instead). You are the control operator and answer for what it sends. The frequencies are proposals for US stations.

![The page: a map with stations, the route to one that only a neighbor hears, and the station list](docs/manual/route.jpg)

*Made-up stations in the built-in demo.*

- Messages that hop through up to 5 stations, with a receipt when they arrive
- A map of who is on the air, also of stations only your neighbors hear, with the route to them
- Bulletins that spread from station to station
- Direct connections: chat, files to send and to fetch, the other station's bulletins
- Short beacons on a home frequency; longer traffic moves to another channel and comes back
- A radio that the computer can only key can take part: messages up to 150 characters go in parts on the home frequency
- 80 m to 2 m, SSB, and FM on 2 m and 70 cm. No encryption
- HF and FM together, with two radios: stations nearby on FM reach HF through yours

## New in 0.22.1 beta

For radios that don't answer while they transmit, such as the uSDX:

- **The station no longer stops after a transmission** with "COULD NOT RELEASE PTT". It asks the radio nothing until a second after transmitting
- **The radio is found with `ptt = CAT`** also when the interface can key by RTS or DTR, such as a Digirig: both lines are switched off at the start

## New in 0.22 beta

- **Two radios, HF and FM, in one station:** one page and one mailbox. You write to a call sign and the station picks the radio. Stations with FM only reach HF through yours, and the receipt comes back the same way. Off until you switch it on under Settings. Tried on simulated radios only, and you start the second modem yourself: [docs/TWO-RADIOS.md](docs/TWO-RADIOS.md)
- **FM stations need this update:** the modem could miss what others sent after it had sent something itself
- **Setup asks: HF, FM or both.** Until now FM had to be put into the settings file by hand
- **Blocked stations stay blocked:** until now the list was forgotten at the next start
- **144.390 MHz is refused.** That is the APRS frequency. A station that was set to it or close to it doesn't start until you choose another

New in 0.21.1 beta:

- **A radio without CAT** starts with `openqtc-station` like any other: the adapter it needs is started and stopped by itself, from the settings. No second terminal and no script of your own

New in 0.21 beta:

- **One place, one command:** earlier betas each left a folder and a zip in your home folder. Now the program lives in `~/.local/share/OpenQTC`, is started with `openqtc-station` and updated with `openqtc-station update`. The first install offers to delete what the older ones left behind
- **New numbering:** after beta 20 comes 0.21 beta, then 0.22 beta, and one day 1.0
- **70 cm FM**, and FM radios whose data mode Hamlib calls `FM-D` can switch transmitting on

New in beta 20:

- **Files to fetch:** put files into the new Files tab, and others can list and fetch them over a direct connection, also when you are away. Up to 10 kB at 500 Hz, 200 kB at 2300 Hz. An interrupted file goes on where it stopped. Both stations need beta 20
- **Direct connections:** the page suggests a frequency that suits the other station, warns when it will probably refuse, and offers more side frequencies. *Connect directly* is in the station list
- **Check marks:** ✓ sent, ✓✓ arrived, in chat and messages. Reading bulletins shows how far the request is
- **Block a station:** yours no longer passes on what it writes
- Since beta 19, `xara_listen = 0.0.0.0` in `my-station.conf` opens the modem to your network. Since beta 18, an updated Xara reads weak repeats together
- Since beta 17: stations close together share one dot on the map and spread out on a click, a station can be asked for its location, and bulletins show which other stations have them
- Since beta 15: messages take about a third of the airtime between two stations that have it, by a published method with no key: [docs/TEXT.md](docs/TEXT.md)

All changes are in the [release notes](https://github.com/jwheeler188/openqtc/releases).

## Install

For a Mac or 64-bit Linux (Debian, Ubuntu, Raspberry Pi OS). Paste this into a terminal:

```
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/jwheeler188/openqtc/main/install.sh)"
```

On a Linux without `curl`, first `sudo apt-get install curl`. The line gets the newest version and checks the download, then builds it, which takes a few minutes. It asks before it installs what is missing: build tools, Hamlib, Rust, and on a Mac
Homebrew with Apple's command line tools (on an Intel Mac, which Homebrew no longer supports, it builds Hamlib itself). Then it asks about your station (HF, FM or both), finds your radio, lists the sound cards, and asks whether other devices on your home network may open the page (no, unless you say so). A new HF station starts on 40 m. It never transmits. Windows doesn't work yet.

| | |
|---|---|
| **Start it** | `openqtc-station`, then open http://127.0.0.1:8470 |
| **Look around without a radio** | `openqtc-station demo`, then the same page |
| **Answer the questions again** | `openqtc-station setup` |
| **Get the newest version** | `openqtc-station update` |
| **Go back to the version before** | `openqtc-station back` |
| **Everything it can do** | `openqtc-station help` |

- **Coming from betas 4 to 20:** stop OpenQTC and paste the line above. Your settings and messages are in `~/.config/OpenQTC` and stay. It lists the old folders and zips and deletes them if you say yes. From beta 2 or 3,
  see the [release notes](https://github.com/jwheeler188/openqtc/releases)
- **Where things are:** the program in `~/.local/share/OpenQTC` (the present version and the one before), the command in `~/.local/bin`, settings and messages in `~/.config/OpenQTC`. Rust, Hamlib and Homebrew go to their usual places
- **New versions:** at every start it asks GitHub once whether there is one, and tells you. It never updates by itself. `update_check = no` in `my-station.conf` switches that off
- **Share with other testers over the internet (optional):** the package brings the login for the MQTT test server, and setup asks whether you take part. Built from source, you put a login in under Settings, which also switches it off. It shows who is on the air and who hears whom. Messages only go by radio
- **By hand:** download the newest `openqtc-….zip` from [Releases](https://github.com/jwheeler188/openqtc/releases), unpack it, and run `./setup.sh` in its folder. After that the folder isn't needed any more

On the air you need a license, a radio that Hamlib can control and a sound interface. A radio without CAT works too: answer `none` when the setup asks for its model. [MANUAL.pdf](MANUAL.pdf) has the rest.

Beta 1 to 0.22.1 beta work together (messages in parts need beta 9 at both ends, fetching files beta 20); the protocol may still change. Reports are welcome as [issues](https://github.com/jwheeler188/openqtc/issues): radio, computer, band, what you saw.
Issues are public, so leave out what is private.

## Read more

- [MANUAL.pdf](MANUAL.pdf): the manual, with pictures
- [docs/RELEASE.md](docs/RELEASE.md): what is checked before a release
- [docs/RULES.md](docs/RULES.md): the recommended settings, the FCC rule behind each, and what overriding them means
- [DESIGN.md](DESIGN.md): how it works
- [docs/TWO-RADIOS.md](docs/TWO-RADIOS.md): a plan, simulated only: local linking on 2 m or 70 cm FM, and HF for the rest, at one station
- [docs/NET.md](docs/NET.md): a plan, simulated only: nets, with a control station that decides who sends when
- [RESULTS.md](RESULTS.md): test results

## From the source

Build:

```bash
cargo build --release
```

Try it on a simulated network, no radio needed. Then open http://127.0.0.1:8470

```bash
./target/release/openqtc demo
```

Show what a modem on this computer receives:

```bash
./target/release/openqtc listen --call N0CALL --grid EM12
```

For a modem on another computer, first open a tunnel to its KISS port and add `--modem 127.0.0.1:18100`:

```bash
ssh -N -L 18100:127.0.0.1:8100 user@station
```

Run a real station. Make the settings file, then edit it: call sign, grid, frequencies, modem, radio.

```bash
./target/release/openqtc settings > station.conf
```

```bash
./target/release/openqtc radio --settings station.conf
```

It starts receiving, with transmitting **off**, and leaves the radio alone. Only the button on the page switches
transmitting on. From then on the station sends beacons, answers and messages by itself. It switches off again when

- you press the button,
- there is no sign of you at the page for 30 minutes (`away`), or you press **I'm leaving**, and the settings
  say `unattended = no`. As they come, it goes on alone instead,
- someone turns the radio's dial or changes its mode (it then leaves the radio where it is). Once nobody has touched the radio or the
  page for 10 minutes, it goes back to its frequency and carries on alone, at most three times a day. Not with `unattended = no`. To listen
  elsewhere for longer, switch transmitting off first,
- the modem's connection breaks, the computer slept, or the program is restarted.

**Alone** it sends 500 Hz signals only (or FM), inside the segments for automatic stations (47 CFR 97.221(b)), at most
10 minutes an hour (`hourly`). Coming back to the page ends that. To stop it from afar, on its computer:

```bash
./target/release/openqtc stop
```

**Bands:** the settings list them, the page switches between them. Transmitting goes off with every change. For FM
start xara with `--fm narrow` and set `mode = PKTFM` and `bands = 2mfm`, `70cmfm` or both.

**Direct connections** (tab Direct): chat, files up to 200 kB, and the other station's bulletins. 2300 Hz needs an operator at
both stations. Files land in `station-data/files`, chat is also kept in `station-data/direct.log`. Everything heard and sent is listed in `station-data/radio.log`, with UTC times. A restart keeps the last day of that list and the stations heard.

It sends nothing while the radio doesn't answer or messages can't be saved. A frame the modem already holds can't be called back: at most one, 27 seconds.

To try two stations with real modems but pretend radios, start these, then open ports 8481 and 8482:

```bash
tar -xzf third_party/xara-0.1.4a-w5pl-20261231.tar.gz -C third_party
```

```bash
(cd tools/xara-lab && cargo run --release --bin air -- /tmp/air)
```

```bash
./target/release/openqtc radio --port 8481 --settings /tmp/air/one.conf
```

```bash
./target/release/openqtc radio --port 8482 --settings /tmp/air/two.conf
```

The listener opens only the port that broadcasts arrive on, and has no code to write to it. What it hears is kept in
`heard.log` and shown again after a restart (two days). The page answers on this computer only, unless you open it to your network with `--listen` (no password). Map pictures come from
OpenStreetMap, so they need the internet; everything else works without it.

| Folder | |
|---|---|
| `core` | station logic, no network or files |
| `modem` | driver for Xara's ports |
| `station` | this program and its page |
| `sim` | simulator |
| `tools/partner` | `make.sh` builds the zip to download: setup and start scripts, guide, sources of this and Xara |
| `tools/xara-lab` | tests with real Xara modems joined by simulated audio |
| `third_party` | the source of Xara, by x0rro, with fixes by W5PL |

## Licenses

OpenQTC: [GPL 3 or later](LICENSE). Xara: MIT. The map uses Leaflet (BSD) and pictures from OpenStreetMap. No warranty.
OpenQTC isn't affiliated with VARA, VarAC or Hamlib.
