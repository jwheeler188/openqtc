# python3 crawl.py SITE HOW_MANY SERVER: the prose of a Stack Exchange ZIM file, from a Kiwix server
import os,urllib.request,urllib.parse,re,sys,html,time,concurrent.futures as F
from html.parser import HTMLParser
B=sys.argv[3].rstrip("/")+"/content/"          # the Kiwix server, e.g. http://localhost:8080
def get(u):
    for _ in range(3):
        try: return urllib.request.urlopen(u,timeout=20).read().decode("utf-8","replace")
        except Exception as e: time.sleep(.5)
    return ""
class P(HTMLParser):                 # prose of posts, and the comments; no code, no names
    V={"br","img","hr","input","link","meta","path","use"}
    def __init__(s): super().__init__(convert_charrefs=True); s.st=[]; s.out=[]
    def handle_starttag(s,t,a):
        a=dict(a); c=(a.get("class") or "").split()
        if t in s.V:
            if t=="br": s.out.append("\n")
            return
        on=s.st[-1][1] if s.st else 0
        if "s-prose" in c or "comment-copy" in c: on=1; s.out.append("\n")
        if t in("pre","code","script","style"): on=0
        s.st.append((t,on))
    def handle_endtag(s,t):
        while s.st:
            x,on=s.st.pop()
            if on and t in("p","li","div","span","h1","h2","blockquote") and t!="span": s.out.append("\n")
            if x==t: break
    def handle_data(s,d):
        if s.st and s.st[-1][1]: s.out.append(d)
def text(u):
    p=P(); p.feed(get(u)); return re.sub(r"\n\s*\n+","\n",re.sub(r"[ \t]+"," ","".join(p.out))).strip()
site,limit=sys.argv[1],int(sys.argv[2]); base=B+site+"/"; ids={}; n=1
while len(ids)<limit:
    h=get(base+("questions" if n==1 else urllib.parse.quote(f"questions_page={n}"))); f=re.findall(r'href="(?:\./|\.\./)*(questions/\d+/[^"#]+)"',h)
    if not f:
        break
    for x in f: ids[x.split("/")[1]]=x
    n+=1
ids=list(ids.values())[:limit]
with F.ThreadPoolExecutor(5) as ex: t=list(ex.map(lambda x:text(base+x),ids))
os.makedirs("raw",exist_ok=True); open("raw/"+site.split(".")[0]+".txt","w").write("\n\x00\n".join(t)); print(site,"pages",n,"questions",len(ids),"chars",sum(map(len,t)))
