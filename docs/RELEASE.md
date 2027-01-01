# Before a release

Every point, every time. 0.21 beta passed all its tests and still stopped a station whose radio the computer can only key: nobody
had tried the way that station starts.

## 1. Every kind of station still starts

Install the last release in an empty home folder, set it up, update to the new package, and start it **with the settings, commands
and scripts its owner uses now**. Nothing should need a change. If something does, the release notes say so first.

| Kind of station | How it starts | Tested by |
|---|---|---|
| Radio with CAT, through Hamlib | `openqtc-station` | `test-handshake.sh`, `test-setup.sh` |
| Radio that doesn't answer while it transmits (uSDX) | `openqtc-station`, with `ptt = CAT` or `RTS` | `modem/tests/quiet.rs`, `test-handshake.sh` |
| A `rigctld` of one's own | `rigctld =` in the settings | by hand, with `rigctld -m 1` |
| Radio that is only keyed (`tune = no`) | `openqtc-station`; also with the adapter in a second terminal | `test-nocat.sh` |
| Radio with commands of its own | `openqtc-station adapter --setup` | `test-nocat.sh`, `test-rig-adapter.py` |
| FM bands | `bands = 2mfm` | `test-nocat.sh`, `test-handshake.sh` |
| Page or modem open to the network | `listen`, `xara_listen`, `openqtc-station listen` | `test-handshake.sh`, `test-nocat.sh` |
| Started by the computer (systemd, launchd, cron) | the path in that file | `test-install.sh` |

- [ ] All tests in `tools/partner` pass, and a complete start with the real modem and a pretended radio
- [ ] **Everything ever handed to a tester outside the package** (scripts, commands from the chat, wrappers) runs with the new
      version, or the notes say what replaces it. Search for what they rely on: folders, file names, ports, options
- [ ] If folders, file names, commands or settings changed: who uses the old ones? A command with words it doesn't know says so
- [ ] Every command in the manual, the README and the release notes was run as it is written there

## 2. The program

- [ ] `cargo test` for all, and `tools/xara-lab` if the protocol, the modem or the radio control changed
- [ ] It works on the air with the last release: old and new station in one simulation
- [ ] Open issues, pull requests and testers' questions were read

## 3. The package

- [ ] Version numbers, README, manual with its PDF, release notes with the SHA-256
- [ ] No private details, call signs or logins in it
- [ ] The workflows `install` and `new mac` pass

## 4. After publishing

- [ ] The download's checksum fits, and the install line works in an empty home folder
- [ ] `openqtc-station update` works from the last release
- [ ] Announce it. Tell the owners of unusual stations directly what changes for them
