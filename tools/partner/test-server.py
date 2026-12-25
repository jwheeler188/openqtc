#!/usr/bin/env python3
"""Checks the real server: the login, and what its rules let it do.  python3 test-server.py
It asks for the password without showing it, keeps nothing, and leaves nothing on the server. Testers share one login; for the test it speaks as Q9TEST, a call sign nobody has."""
import getpass, importlib.util, os, random, sys, time
here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("share", os.path.join(here, "openqtc-share.py"))
share = importlib.util.module_from_spec(spec); spec.loader.exec_module(share)

def main():
    server = sys.argv[1] if len(sys.argv) > 1 else "u9409243.aka.us-east-1.emqxsl.com"
    host, _, port = server.partition(":")
    tls = host != "127.0.0.1"
    login = input("Login: ").strip()
    password = getpass.getpass("Password (it isn't shown): ")
    bad = 0

    def connect(will=None):
        return share.Mqtt(host, int(port or 8883), tls, login, password, "openqtc-%08x" % random.getrandbits(32), will)

    def came(m, topic, data, seconds=4):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if (topic, data) in [x[:2] for x in m.messages(0.5)]:
                return True
        return False

    def say(good, text):
        nonlocal bad
        bad += not good
        print(("ok    " if good else "WRONG ") + text)

    own, report, note = share.TOPIC + "status/Q9TEST", share.TOPIC + "heard/Q9TEST/Q9TEST", b'{"test":%d}' % random.getrandbits(30)
    try:
        ear = connect()
        say(True, "the server lets this login in")
        for k in share.KINDS:
            ear.subscribe(share.TOPIC + k)
        ear.messages(2)
        mouth = connect(own)            # the same login twice at once, as when several testers use it
        mouth.publish(own, note)
        say(came(ear, own, note), "a station can be shared, and seen by another")
        mouth.publish(report, note)
        say(came(ear, report, note), "so can a report of who heard whom")
        mouth.publish(report, b"")
        came(ear, report, b"")
        mouth.s.close()                 # gone without a goodbye
        say(came(ear, own, b"", 10), "a station that vanishes is taken off the list")
        mouth = connect()
        mouth.publish(own, b"")
        mouth.close()
        nose = connect()
        try:
            nose.subscribe("openqtc/#")
            end = time.monotonic() + 4
            while time.monotonic() < end:
                nose.messages(0.5)
            shut = False
        except (share.Refused, OSError):
            shut = True
        say(shut, "it can't listen to anything else")
        nose.close()
        ear.close()
    except (share.Refused, OSError) as e:
        say(False, str(e))
    print("All as it should be." if not bad else "%d thing(s) wrong." % bad)
    return bad != 0

if __name__ == "__main__":
    sys.exit(main())
