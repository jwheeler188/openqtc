OpenQTC 0.22.1 beta, test version
===============================

A new open source program for amateur radio: messages, bulletins and chat between stations, passed on from station to
station, over the Xara modem (it speaks VARA's signals). Beacons and a few short messages have gone between two
stations on the air; longer messages, bulletins and direct links have ONLY been tested on simulated audio. You would be
among the first. Thank you!

MANUAL.pdf explains the program with pictures. This page is about setting up and the first test.

You need
--------
- a licence for the band used (the frequencies below are for US stations, General class or higher)
- an HF radio that takes commands from the computer (CAT) and that Hamlib knows: the program changes frequency
- a sound connection to the radio, such as a Digirig, SignaLink or the radio's own USB
- 64-bit Linux (Raspberry Pi with 64-bit Pi OS, or a PC) or a Mac. Windows doesn't work yet
- about 1500 MB of free space while it is being built, and the internet for that

Set up
------
1. Unpack the zip, open a terminal in this folder and run      ./setup.sh
   It builds the program and asks before it installs what is missing on your system (on a Mac also Homebrew). The program
   goes to ~/.local/share/OpenQTC, so this folder isn't needed afterwards.
2. Then it asks about your station: call sign, grid, HF, FM or both, radio, sound card, whether other devices at home may open the page
   (no, unless you say so), and whether it may go on alone when you leave (yes, unless you say no). It finds the radio's speed by itself. A new HF station starts on 40 m: the  bands  line.
   Again later:  openqtc-station setup . It never transmits. The settings are in  ~/.config/OpenQTC/my-station.conf , to change by hand:
      openqtc-station radios ft-991     your radio's number (put your own model there)
      openqtc-station ports             serial ports
      openqtc-station sound             sound cards
3. openqtc-station check                says in plain words what is missing. Transmits nothing
4. openqtc-station                     then open  http://127.0.0.1:8470  in a browser on this computer
   Ctrl-C in the terminal stops everything.
   From another computer or a phone at home, if you said no in the setup:  openqtc-station listen 0.0.0.0:8470 , then open this computer's own address, such
   as  http://10.0.0.20:8470 . There is no password: anyone on your network can transmit. Never open it to the internet.
   To have it so at every start, take the # off the  listen  line in my-station.conf.
   The line  xara_listen  does the same for the modem, for programs on other computers. New versions keep both.

New versions:  openqtc-station update .  Back to the one before:  openqtc-station back .  Everything:  openqtc-station help
Your settings and messages are in ~/.config/OpenQTC (my-station.conf and data), where every version finds them.
Coming from beta 3 or older, move them there once, with OpenQTC stopped, from the OLD folder:
      mkdir -p ~/.config/OpenQTC
      mv my-station.conf data ~/.config/OpenQTC/
      [ ! -f openqtc-rig-adapter.json ] || mv openqtc-rig-adapter.json ~/.config/OpenQTC/

A radio without CAT: answer  none  when the setup asks for its model. OpenQTC then does the rest by itself (MANUAL.pdf, part 3).

Transmitting
------------
- It always starts with transmitting OFF. Only the button on the page switches it on.
- Switching it on tunes your radio to the home frequency. From then on the station sends BY ITSELF: a beacon every hour
  (every 15 minutes with  test = yes  in my-station.conf), answers, and messages.
- It listens before it sends, but a person hears more than a modem: listen yourself first, and stop if someone is there.
- To stop: the button on the page, or  openqtc-station stop , or your radio's power switch. A signal under way can take a few
  seconds to end; one already handed to the modem still goes out, at most 27 seconds.
- Turning the dial also switches it off.
- After 30 minutes without you at the page, or when you press I'm leaving, it GOES ON ALONE: 500 Hz only, in the segments for
  automatic stations, at most 10 minutes of transmitting an hour, until you use the page again. You answer for what it sends.
  To have it stop instead:  unattended = no  in my-station.conf (openqtc-station setup asks). To stop it from afar: openqtc-station stop
- Your call sign is sent with every frame. Nothing may be encrypted, and everybody can read what you write.

The first test, step by step
----------------------------
Agree on a time and band by phone or email, and stay in touch that way. Both use the same package and the same bands line.
Proposed dial frequencies, kHz, upper sideband. NOBODY HAS LISTENED ON THEM YET, so listen for a few minutes first:

   Band    Home       It also uses these for longer messages
   30 m    10143.0    10141.25  10142.0  10147.0
   20 m    14097.0    14094.5   14095.25 14096.0
   40 m     7102.75    7099.5    7102.0   7119.0
   80 m     3591.0     3589.0    3592.0   3597.75

The signal is 500 to 1100 Hz wide, about 1500 Hz above the dial.

1. Level. Dummy load on, low power. Switch transmitting on and wait for the beacon, about 6 seconds long, within a few
   minutes. The ALC should barely move. Change "drive" in my-station.conf and start again until it does.
   Switch transmitting off, antenna back on.
2. Hear each other. Both switch on. Within some minutes each should see the other under "Stations".
   Below 50 watts is enough to begin with; no more than the contact needs. On 30 m the limit is 200 watts.
3. Short message, both ways. It should change to "arrived".
4. Long message, more than about 200 letters. Both radios change to another frequency, exchange it, and come back.
   Watch that both really come back.
5. A bulletin from each side. It should appear at the other station.
6. Direct connection (tab "Direct"), 500 Hz: chat, then read each other's bulletins, then a small file of a few kB.
   With beta 20 at both ends: put a small file into the Files tab, and let the other one fetch it with "See their files".
7. Stop one station in the middle of a long message with the button. How long until it is silent?
Leave 2300 Hz for another day.

What to send back
-----------------
To W5PL, or as an issue at https://github.com/jwheeler188/openqtc/issues (public: leave out what is private).
Run  openqtc-station report  . It packs the logs and your settings into one file in your home folder and says what is in it. It
sends nothing. Your password for sharing over the internet, your saved messages and received files are left out. radio.log
does hold the text of messages that went over the air: look through it first if that matters to you.
Don't send the whole data folder instead: data/station/sharing.conf holds that password.
And please a few lines: radio, power, antenna, band, what surprised you.

Sharing over the internet (setup asks whether you take part)
------------------------------------------------------------
Shows testers who is on the air, the next beacons and who hears whom, through a private MQTT server. Messages only ever go by
radio, and nothing from the internet can make your station transmit. The login comes with
this package (testers.conf): when setup asks, Enter means yes. Switch it off under Settings in the page. It needs python3. What is shared and what isn't: chapter 7 of the manual.

If something doesn't work
-------------------------
- "the radio doesn't answer": radio on? Right number, port, and the same CAT speed as in the radio's menu? Another program
  (WSJT-X, flrig) may be holding the port. Some cables lack the CTS wire that Hamlib waits for: openqtc-station setup tries without
  it, or set  handshake = None  in my-station.conf.
- The page says the radio refuses the mode: set  mode = USB  in my-station.conf.
- PTT doesn't work: with a Digirig try  ptt = RTS .
- Nothing is ever heard: is the radio's sound reaching the computer? On a Mac allow the microphone for Terminal in System
  Settings, Privacy & Security.
- "is in use": VARA, another Xara or an earlier start is still running.
- To try it without a radio:  radio = 1  is Hamlib's pretend radio. Use a sound card that isn't connected to your radio.

Licences
--------
OpenQTC: GPL 3 or later, source in source/openqtc (without tools/, which its README mentions). Its map: Leaflet,
BSD licence. Xara: MIT, by x0rro, with fixes by W5PL; its source is the other file in source/. Hamlib isn't included.
There is no warranty. You are the control operator of your station.
