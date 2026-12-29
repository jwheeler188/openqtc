#!/usr/bin/env python3
"""Tests openqtc-rig-adapter.py on made-up radios, without a real one:  python3 tools/partner/test-rig-adapter.py"""
import os, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__)); sys.dont_write_bytecode = True
CASES = "text ken khz mute retry stop dead menu menub menuslow basic fixed".split()
if len(sys.argv) < 2:
    J = [(c, subprocess.Popen([sys.executable, __file__, c], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)) for c in CASES]; bad = 0
    for c, p in J:
        o = p.communicate(timeout=90)[0]; bad += p.returncode != 0; print(c, "ok" if p.returncode == 0 else "FAILED\n" + o)
    sys.exit(bad and f"{bad} failed")
import importlib.util as iu,os,pty,threading,time,socket,sys,tty,builtins,re,json,io,contextlib
sp=iu.spec_from_file_location("ad",HERE+'/openqtc-rig-adapter.py'); ad=iu.module_from_spec(sp); sys.dont_write_bytecode=True; sp.loader.exec_module(ad)
case=sys.argv[1]
def con(p): c=socket.create_connection(("127.0.0.1",p)); f=c.makefile("rw"); return c,lambda q,n=1:(f.write(q+"\n"),f.flush(),[f.readline().strip() for _ in range(n)])[2],f
if case in ("basic","fixed"):
    m,s=pty.openpty(); tty.setraw(m); st={"hz":7000000,"tx":0,"dead":False}; P=4600+CASES.index(case)
    def answers():
        b=b""
        while True:
            b+=os.read(m,99)
            while b"\n" in b:
                l,b=b.split(b"\n",1)
                if st["dead"]: continue
                if l==b"FREQ?": os.write(m,b"%d\n"%st["hz"])
                elif l.startswith(b"FREQ "): st["hz"]=int(l[5:]); os.write(m,b"OK\n")
    threading.Thread(target=answers,daemon=True).start()
    ad.Link.rts=lambda self,on: st.update(tx=int(on)); ad.Link.dtr=lambda self,on: None
    class R(ad.MyRadio):
        def set_frequency(self,hz): self.link.ask(b"FREQ %d\n"%hz,b"\n")
        def get_frequency(self): return int(self.link.ask(b"FREQ?\n",b"\n"))
    link=ad.Link(os.ttyname(s)); ad.LONGEST=2
    threading.Thread(target=ad.serve,args=(ad.Rig(R(link) if case=="basic" else ad.FixedRadio(link,7102750)),P),daemon=True).start(); time.sleep(.5)
    c,ask,f=con(P)
    if case=="fixed":
        assert ask("f")==["7102750"] and ask("F 7102750")==["RPRT 0"] and ask("F 7099500")==["RPRT -5"] and ask("f")==["7102750"]
        assert ask("T 1")==["RPRT 0"] and st["tx"]==1 and ask("T 0")==["RPRT 0"] and st["tx"]==0
        assert ask("M FM 0")==["RPRT 0"] and ask("m",2)==["FM","0"]; sys.exit()          # its mode was set by hand too
    assert ask("F 7102750")==["RPRT 0"] and ask("f")==["7102750"] and ask("m",2)==["USB","0"] and ask("M USB 0")==["RPRT 0"] and ask("M FM 0")==["RPRT -1"] and ask("Z")==["RPRT -11"]
    st["hz"]=7105000; assert ask("f")==["7105000"]                                      # a turned dial is noticed
    c2,ask2,f2=con(P); assert ask2("T 1")==["RPRT 0"] and st["tx"]==1 and ask("F 7100000")==["RPRT -9"]      # no tuning while keyed
    f2.close(); c2.close(); time.sleep(.5); assert st["tx"]==0                           # the program that keyed has gone
    ask("T 1"); assert st["tx"]==1; time.sleep(3); assert st["tx"]==0                    # never longer than the limit
    st["dead"]=True; assert ask("f")==["RPRT -5"]; sys.exit()
m,s=pty.openpty(); tty.setraw(m); port=os.ttyname(s)
st={"hz":7102750,"tx":0,"keyed":0,"lines":{}}
def key(v): st["tx"]=v; st["keyed"]+=v
def text(l):                       # FREQ? / FREQ n, line feed
    if l=="FREQ?": return "7.1 ready %d\n"%st["hz"]
    if l.startswith("FREQ "): st["hz"]=int(l[5:]); return "OK\n"
def ken(l):                        # Kenwood-like, no line end
    if l=="FA;": return "FA%011d;"%st["hz"]
    if l.startswith("FA"): st["hz"]=int(l[2:-1])
    if l in("TX;","RX;"): key(int(l=="TX;"))
def khz(l):                        # kHz, echoes, carriage return
    if l=="V": return "V\r\nVFO1 %.2f USB\r\n"%(st["hz"]/1000)
    if l.startswith("V"): st["hz"]=round(float(l[1:])*1000); return l+"\r\n"
def mute(l):
    if l.startswith("S"): st["hz"]=int(l[1:])
fn,end={"text":(text,b"\n"),"ken":(ken,b";"),"khz":(khz,b"\r"),"mute":(mute,b"\n"),"retry":(text,b"\n"),"stop":(text,b"\n"),"dead":(lambda l:None,b"\n"),"menu":(None,b""),"menub":(None,b""),"menuslow":(None,b"")}[case]
def draw(): return b"\x1b[2J\x1b[Hfreq: %d.%03d.%02d mode: USB filter-bw:3000hz\r\noptions\r\n"%(st["hz"]//10**6,st["hz"]//1000%1000,st["hz"]%1000//10)
def menu():                         # a menu: tab moves, enter selects, digits, enter; drops keys typed while drawing
    pos,edit,buf=0,False,b""
    home=case!="menub"; T=ad.time
    while True:
        k=os.read(m,1)
        if edit:
            if k==b"\r":
                x=buf.decode().split("."); edit=False; buf=b""
                if len(x)==3: st["hz"]=int(x[0])*10**6+int(x[1])*1000+int(x[2])*10
                if st.get("break"): st["hz"]=7107270
                if home: pos=0
                T.sleep(.05 if case=="menu" else .3); os.write(m,draw())
            else: buf+=k; os.write(m,k)
        elif k==b"\t": pos=(pos+1)%4; os.write(m,b"\x1b[%dC"%(pos+1))
        elif k==b"\r":
            if pos==3: edit=True; os.write(m,b"\r\nnew: ")
            else: st["oops"]=st.get("oops",0)+1; os.write(m,b"\r\nmode? ")
def radio():
    if case.startswith("menu"): return menu()
    b=b""
    while True:
        b+=os.read(m,99)
        while end in b:
            l,b=b.split(end,1); a=fn((l+(end if end==b";" else b"")).decode())
            if a: os.write(m,a.encode())
threading.Thread(target=radio,daemon=True).start()
def line(self,w,on):
    n="RTS" if w==ad.termios.TIOCM_RTS else "DTR"; st["lines"][n]=on
    if n==("DTR" if case=="mute" else "RTS"): key(int(on))
ad.Link.line=line; ad.SAVED=os.path.join(tempfile.mkdtemp(),"set.json")
if os.path.exists(ad.SAVED): os.remove(ad.SAVED)
A={"text":["y",port,"","","FREQ?","7102.75","FREQ {hz}","1","y","y",""],
"ken":["y",port,"9600","4","FA;","7102.75","FA{hz:011d};","3","TX;","RX;","y","y","USB"],
"khz":["y",port,"115200","2","V","7102.75","V{khz:.2f}","1","n",""],
"mute":["y",port,"","1","","7102.75","S{hz}","y","2","y","y",""],
"retry":["y","77",port,"1234","38400","1","WHAT","seven","7102.75","FREQ?","7102.75","FREQ","FREQ {hertz}","FRQ {hz}","FREQ {hz}","2","y","n","y","1","y","y",""],
"stop":["y",port,"","","FREQ?","7102.75","FREQ {hz}","1","y",KeyboardInterrupt],
"menu":["y",port,"","2","","7102.75","\\t\\p\\t\\p\\t\\p\\r\\p{dots}","y","1","y","y",""],"menub":["y",port,"","2","","7102.75","\\t\\p\\t\\p\\t\\p\\r\\p{dots}","y","y",KeyboardInterrupt],
"dead":["y",port,"","","FREQ?","7102.75","","7102.75" and "FREQ {hz}","n",EOFError]}["menu" if case=="menuslow" else case]
it=iter(A)
def inp(p):
    a=next(it); print(p,end="")
    if isinstance(a,type): raise a
    print(f"<<{a}>>"); return a
builtins.input=inp; out=io.StringIO(); err=None
with contextlib.redirect_stdout(out):
    try: ad.setup()
    except (KeyboardInterrupt,EOFError) as e: err=type(e).__name__
    except BaseException as e: err=repr(e)
t=out.getvalue()
if case in("retry",) or err and case not in("stop","dead","menub") or case.startswith("menu"): print(t)
done={"stop":"KeyboardInterrupt","menub":"KeyboardInterrupt","dead":"EOFError"}.get(case)
assert err==done and os.path.exists(ad.SAVED)==(done is None) and st["tx"]==0,(err,t)
print(f"[{case}] error {err}, unused answers {len(list(it))}, back on {st['hz']}, tx {st['tx']}, keyed {st['keyed']}x, saved {os.path.exists(ad.SAVED)}")
if os.path.exists(ad.SAVED):
    c=json.load(open(ad.SAVED)); print("  ",{k:v for k,v in c.items() if k!="port"})
    st["keyed"]=0; ad.MODE=c["mode"]; rig=ad.Rig(ad.TextRadio(ad.Link(c["port"],c["speed"]),c)); P=4600+CASES.index(case)
    with contextlib.redirect_stdout(io.StringIO()):
        threading.Thread(target=ad.serve,args=(rig,P),daemon=True).start(); time.sleep(.4)
        k=socket.create_connection(("127.0.0.1",P)); f=k.makefile("rw")
        def q(x,n=1):
            a=time.time(); f.write(x+"\n"); f.flush(); return [f.readline().strip() for _ in range(n)],round(time.time()-a,2)
        r=[q("F 7104750"),q("f"),q("m",2),q("T 1")]; on=st["tx"]; r+=[q("T 0")]
    print("   run:",r,"radio on",st["hz"],"tx",on,"->",st["tx"]); assert st["hz"]==7104750 and on==1 and st["tx"]==0

    if case in ("menu","menuslow"):
        assert c.get("screen"),c
        st["break"]=1; import contextlib as C
        with C.redirect_stdout(io.StringIO()): b=[q("F 7099500"),q("f"),q("T 0")]; st["break"]=0
        assert b[0][0]!=["RPRT 0"] and b[1][0][0].startswith("RPRT -"),b
        print("   radio went elsewhere:",b,"wrong keys",st.get("oops",0))
