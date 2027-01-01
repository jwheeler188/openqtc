use openqtc_core::{call::Call, place};
use openqtc_modem::{rig::RigCtl, xara::Xara};
use openqtc::{bands, config::{self, Settings}, demo::Demo, http::{self, Reply, Request}, json::J, listen::{self, Listener}, radio::{Clock, Radio}, shack::Shack, unix, view::View};
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use std::time::{Duration, Instant};

const HELP: &str = "\
openqtc demo                  a simulated network to try the program with; no radio
openqtc listen                show what a modem receives; it can not transmit
openqtc radio                 a real station; transmitting is off until you switch it on in the page
openqtc stop                  switches a running station's transmitter off, for instance over ssh
openqtc settings              print an example of the settings file
openqtc check station.conf    only check a settings file

  --port 8470                       the page is at http://127.0.0.1:8470
  --listen 0.0.0.0:8470             open the page to your local network too; there is no password
  --call Q0AAA                      your call sign
radio only:
  --settings station.conf           the settings file
  --bands-in my-station.conf        where the page saves changes to the bands; the settings file if not given
listen only:
  --modem 127.0.0.1:8100            the modem's KISS port
  --grid EM12                       your grid square, for distances
  --heard heard.log                 file for everything received";

enum Mode {
    Demo(Mutex<Demo>),
    Listen(Mutex<Listener>),
    Radio(Box<Mutex<Shack<Xara, RigCtl>>>),
}

impl Mode {
    fn view(&self) -> View {
        match self {
            Mode::Demo(d) => d.lock().unwrap().view(),
            Mode::Listen(l) => l.lock().unwrap().view(unix()),
            Mode::Radio(r) => r.lock().unwrap().view(),
        }
    }
    /// For the sharing program: what others may know of this station.
    fn shares(&self) -> J {
        if let Mode::Radio(r) = self { r.lock().unwrap().first.shares() } else { J::Null }
    }
    /// For the page: what the others told.
    fn shared(&self) -> Vec<u8> {
        match self {
            Mode::Radio(r) => r.lock().unwrap().first.shared(),
            Mode::Demo(d) => d.lock().unwrap().shared(),
            Mode::Listen(_) => b"null".to_vec(),
        }
    }
    fn look(&self, who: Call) {
        if let Mode::Radio(r) = self {
            r.lock().unwrap().first.look(who);
        }
    }
    fn act(&self, r: &Request) -> Result<(), String> {
        if let Mode::Radio(s) = self {
            let mut s = s.lock().unwrap();
            let done = operator(&mut s, r);
            if let Err(e) = &done {
                let k = r.form.get("radio").map_or("", |s| s.trim());
                if let Ok(x) = s.named(k) {
                    x.refused(&r.path, e);
                }
            }
            return done;
        }
        let Mode::Demo(d) = self else { return Err("Receive only: this program can't transmit.".into()) };
        let mut d = d.lock().unwrap();
        let g = |k: &str| r.form.get(k).map_or("", |s| s.trim());
        match r.path.as_str() {
            "/api/send" => {
                let to = Call::parse(&g("to").to_uppercase()).ok_or("That isn't a call sign.")?;
                if g("text").is_empty() {
                    return Err("Nothing to send.".into());
                }
                d.send(to, g("text"))
            }
            "/api/post" if g("text").is_empty() => Err("Nothing to post.".into()),
            "/api/post" => d.post(g("text")),
            "/api/cancel" => d.cancel(number(g("id"))?),
            "/api/speed" => {
                d.speed = g("x").parse::<f64>().ok().filter(|x| (0.0..=100.0).contains(x)).ok_or("Speed is 0 to 100.")?;
                Ok(())
            }
            _ => Err("No such thing.".into()),
        }
    }
}

/// The number in a message's CALL/7.
fn number(id: &str) -> Result<u16, String> {
    id.rsplit('/').next().and_then(|n| n.parse().ok()).ok_or("Which one?".into())
}

/// What concerns the station as a whole; the rest is for one radio, named in the request where there are two.
fn operator(s: &mut Shack<Xara, RigCtl>, r: &Request) -> Result<(), String> {
    let g = |k: &str| r.form.get(k).map_or("", |s| s.trim());
    let which = r.query.get("radio").map_or(g("radio"), |s| s).to_string();
    match r.path.as_str() {
        "/api/away" => s.each().for_each(|x| x.leave()),
        _ if s.fm.is_some() => s.touch(),
        _ => {}
    }
    match r.path.as_str() {
        // without a radio named, as from "openqtc stop": both
        "/api/tx" if g("on") == "no" && which.is_empty() => s.each().try_for_each(|x| x.switch(false)),
        "/api/away" => Ok(()),
        "/api/here" => {
            s.touch();
            Ok(())
        }
        "/api/send" => {
            let to = Call::parse(&g("to").to_uppercase()).ok_or("That isn't a call sign.")?;
            if g("text").is_empty() {
                return Err("Nothing to send.".into());
            }
            s.send(to, g("text"))
        }
        "/api/cancel" => s.cancel(number(g("id"))?),
        "/api/limits" => {
            let days = |k| g(k).parse().map_err(|_| "1 to 14 days.");
            s.set_limits(days("own")?, days("relay")?)
        }
        "/api/block" => s.block(Call::parse(&g("call").to_uppercase()).ok_or("That isn't a call sign.")?, g("on") == "yes"),
        "/api/gateway" => s.set_gateway(g("on") == "yes"),
        "/api/second" => {
            let want: Vec<(&str, &str)> = config::SECOND.iter().map(|(k, _)| (*k, g(k))).collect();
            let on = match g("on") {
                "yes" => true,
                "no" => false,
                _ => return Err("on is yes or no".into()),
            };
            s.set_second(on, &want, seed(), rig)
        }
        "/api/sharing" => radio(&mut s.first, r),
        _ => {
            radio(s.named(&which)?, r)?;
            if r.path == "/api/bands" && which != "fm" {
                s.same();
            }
            Ok(())
        }
    }
}

fn radio(s: &mut Radio<Xara, RigCtl>, r: &Request) -> Result<(), String> {
    let g = |k: &str| r.form.get(k).map_or("", |s| s.trim());
    match r.path.as_str() {
        "/api/post" if g("text").is_empty() => Err("Nothing to post.".into()),
        "/api/post" => s.post(g("text")),
        "/api/remove" => s.remove(Call::parse(g("from")).ok_or("Which one?")?, g("id").parse().map_err(|_| "Which one?")?),
        "/api/sharing" => s.set_sharing(|old| old.change(g("mode"), g("server"), g("login"), g("password"), g("schedule") == "yes", g("waiting") == "yes", g("log") == "yes")),
        "/api/tx" => match g("on") {
            "yes" => s.switch(true),
            "no" => s.switch(false),
            _ => Err("on is yes or no".into()),
        },
        "/api/beacon" => s.beacon(),
        "/api/locate" => s.locate(Call::parse(g("call")).ok_or("Which station?")?),
        "/api/band" => s.change_band(g("name")),
        "/api/bands" => {
            let on: Vec<&str> = g("on").split_whitespace().collect();
            let home: Vec<(&str, &str)> = on.iter().filter_map(|n| r.form.get(&format!("{n}.home")).map(|k| (*n, k.trim()))).filter(|h| !h.1.is_empty()).collect();
            // a page from before doesn't say: then it stays
            let extra = match g("class") {
                "extra" => true,
                "general" => false,
                _ => s.extra(),
            };
            s.set_bands(&on, &home, extra)
        }
        "/api/direct" => {
            let to = Call::parse(&g("to").to_uppercase()).ok_or("That isn't a call sign.")?;
            s.call(to, bands::hz(g("khz"))?, g("wide") == "yes")
        }
        "/api/direct/answer" => {
            s.answer(g("yes") == "yes");
            Ok(())
        }
        "/api/direct/end" => {
            s.hang_up();
            Ok(())
        }
        "/api/direct/say" => s.say(g("text")),
        "/api/direct/list" => s.browse(),
        "/api/direct/read" => {
            let (c, n) = g("id").rsplit_once('/').ok_or("Which one?")?;
            s.read(Call::parse(c).ok_or("Which one?")?, n.parse().map_err(|_| "Which one?")?)
        }
        "/api/direct/far" => s.browse_far(),
        "/api/direct/far/read" => s.read_far(g("place").parse().map_err(|_| "Which one?")?),
        "/api/direct/far/post" => s.post_far(g("text")),
        "/api/direct/files" => s.look_files(g("more") == "yes"),
        "/api/direct/fetch" => s.fetch(g("num").parse().map_err(|_| "Which one?")?),
        "/api/files/add" => s.put_file(r.query.get("name").map_or("file", |s| s), &r.body),
        "/api/files/remove" => s.drop_file(g("num").parse().map_err(|_| "Which one?")?),
        "/api/direct/take" => s.take(g("yes") == "yes"),
        "/api/file" => s.offer(r.query.get("name").map_or("file", |s| s), r.body.clone()),
        _ => Err("No such thing.".into()),
    }
}

fn rig(s: &Settings, one_of_two: bool) -> RigCtl {
    let mut r = RigCtl::new(&s.rig, s.bands[0].home, s.bands[0].channels.clone(), &s.mode);
    if one_of_two {
        r.pause = Duration::from_secs(15);
    }
    r
}
fn seed() -> u64 {
    unix() ^ u64::from(std::process::id()) << 32
}

/// Runs the station; the modems may come and go, each for itself.
fn operate(r: &Mutex<Shack<Xara, RigCtl>>) -> ! {
    std::thread::scope(|t| {
        t.spawn(|| connect(r, 0));
        t.spawn(|| connect(r, 1));
        let mut clock = Clock::default();
        loop {
            let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            let (now, gap) = clock.tick(wall);
            r.lock().unwrap_or_else(|_| gone()).step(now, gap);
            std::thread::sleep(Duration::from_millis(50));
        }
    })
}
/// Something here broke: rather end than stand still with the transmitter on. Whoever started the program starts it again.
fn gone() -> ! {
    eprintln!("The program broke and ends.");
    std::process::exit(3)
}
/// Looks after the connection to one radio's modem. Opening it can take a while, so nobody waits for it. The second radio
/// can come and go.
fn connect(r: &Mutex<Shack<Xara, RigCtl>>, i: usize) -> ! {
    loop {
        let (lost, call, modem, ports) = {
            let mut r = r.lock().unwrap_or_else(|_| gone());
            let Some(x) = r.radio(i) else {
                drop(r);
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            let lost = x.connected() && x.run.modem.as_ref().is_some_and(|m| m.lost());
            if lost {
                x.unplug("The modem closed the connection. Trying again.".into());
            }
            let (call, modem, ports) = x.modem_at();
            (if x.connected() { None } else { Some(lost) }, call, modem, ports)
        };
        let wait = match lost {
            None => 50,
            Some(true) => 3000,
            Some(false) => {
                let at = |p: u16| std::net::ToSocketAddrs::to_socket_addrs(&(modem.as_str(), p)).and_then(|mut a| a.next().ok_or(std::io::ErrorKind::NotFound.into()));
                let [a, b, c] = ports;
                let m = at(a).and_then(|a| Ok((a, at(b)?, at(c)?))).and_then(|(a, b, c)| Xara::open(a, b, c, &call.to_string()));
                let mut r = r.lock().unwrap_or_else(|_| gone());
                // another one by now: start over
                let Some(x) = r.radio(i).filter(|x| !x.connected() && x.modem_at() == (call, modem.clone(), ports)) else { continue };
                match m {
                    Ok(m) => x.plug(m),
                    Err(e) => x.unplug(format!("No modem at {} port {a}: {e}. Trying again.", modem)),
                }
                if x.connected() { 50 } else { 5000 }
            }
        };
        std::thread::sleep(Duration::from_millis(wait));
    }
}

fn answer(m: &Mode, r: Request) -> Reply {
    let file = |kind, b: &[u8]| Reply { code: 200, kind, body: b.to_vec() };
    match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/") => file("text/html", include_bytes!("../static/index.html")),
        ("GET", "/leaflet.js") => file("text/javascript", include_bytes!("../static/leaflet.js")),
        ("GET", "/leaflet.css") => file("text/css", include_bytes!("../static/leaflet.css")),
        ("GET", "/api/files") => Reply::json(200, &if let Mode::Radio(s) = &*m { s.lock().unwrap().first.files_view() } else { J::Null }),
        ("GET", "/api/received") => match (&*m, r.query.get("name")) {
            (Mode::Radio(s), Some(n)) => match s.lock().unwrap().first.received(n) {
                // never as a page or a picture: the browser is to save it
                Some(body) => Reply { code: 200, kind: "application/octet-stream", body },
                None => Reply { code: 404, kind: "text/plain", body: b"No such file.".to_vec() },
            },
            _ => Reply { code: 404, kind: "text/plain", body: b"No such file.".to_vec() },
        },
        ("GET", "/api/view") => Reply::json(200, &m.view().json(r.query.get("since").and_then(|s| s.parse().ok()).unwrap_or(0))),
        ("GET", "/api/share") => Reply::json(200, &m.shares()),
        ("GET", "/api/shared") => {
            if let Some(c) = r.query.get("log").and_then(|c| Call::parse(c)) {
                m.look(c);
            }
            file("application/json", &m.shared())
        }
        ("POST", _) => match m.act(&r) {
            Ok(()) => Reply::json(200, &J::O(vec![("ok", true.into())])),
            Err(e) => Reply::json(400, &J::O(vec![("error", e.into())])),
        },
        _ => Reply { code: 404, kind: "text/plain", body: b"Not found".to_vec() },
    }
}

fn fail(s: &str) -> ! {
    eprintln!("{s}");
    std::process::exit(2)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mode = a.first().map_or("", |s| s.as_str());
    if mode == "settings" {
        print!("{}", config::EXAMPLE);
        return;
    }
    if mode == "check" {
        let [_, p] = &a[..] else { fail(HELP) };
        let r = std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|t| Settings::read(&t));
        return r.map_or_else(|e| fail(&format!("{p}: {e}")), |s| {
            let khz = |s: &Settings| f64::from(s.bands[0].home) / 1000.0;
            let fm = s.fm.as_ref().map_or(String::new(), |f| format!(", second radio {} kHz", khz(f)));
            println!("{p} is in order{fm}, home {} kHz", khz(&s))
        });      // start.sh reads the home frequency from this
    }
    if mode == "stop" {
        let port: u16 = match &a[1..] {
            [] => 8470,
            [p, n] if p == "--port" => n.parse().unwrap_or_else(|_| fail("--port needs a number")),
            _ => fail(HELP),
        };
        let r = std::net::TcpStream::connect(("127.0.0.1", port)).and_then(|mut s| {
            use std::io::{Read, Write};
            write!(s, "POST /api/tx HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 5\r\n\r\non=no")?;
            let mut t = String::new();
            s.read_to_string(&mut t)?;
            Ok(t)
        });
        match r {
            Ok(t) if t.starts_with("HTTP/1.1 200") => println!("Transmitting is off. A frame already with the modem may still go out."),
            Ok(t) => fail(&format!("It refused: {}", t.lines().last().unwrap_or(""))),
            Err(e) => fail(&format!("No station on port {port}: {e}. Switch the radio off by hand if it transmits.")),
        }
        return;
    }
    if !["demo", "listen", "radio"].contains(&mode) || (a.len() - 1) % 2 != 0 {
        fail(HELP);
    }
    let known = ["--port", "--listen", "--call", "--modem", "--grid", "--heard", "--settings", "--bands-in"];
    if let Some(p) = a[1..].chunks(2).find(|p| !known.contains(&p[0].as_str())) {
        fail(&format!("{} is unknown.\n\n{HELP}", p[0]));
    }
    let opt = |k: &str| a[1..].chunks(2).rfind(|p| p[0] == k).map(|p| p[1].clone());
    let port = opt("--port").map_or(8470, |p| p.parse().unwrap_or_else(|_| fail("--port needs a number")));
    let at = opt("--listen").map_or(std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port), |l| {
        l.parse().unwrap_or_else(|_| fail("--listen needs an IPv4 address of this computer and a port, such as 0.0.0.0:8470"))
    });
    let me = opt("--call").map(|c| Call::parse(&c.to_uppercase()).unwrap_or_else(|| fail("--call: not a call sign")));
    let grid = opt("--grid").map_or(0, |g| match place::grid_code(&g) {
        0 => fail("--grid: not a grid square"),
        c => c,
    });
    let modem = opt("--modem").unwrap_or("127.0.0.1:8100".into());

    let m = Arc::new(if mode == "radio" {
        let p = opt("--settings").unwrap_or("station.conf".into());
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| fail(&format!("{p}: {e}\nMake one with: openqtc settings > {p}")));
        let s = Settings::read(&text).unwrap_or_else(|e| fail(&format!("{p}: {e}")));
        let (now, _) = Clock::default().tick(unix() * 1000);
        let r = if let Some(f) = &s.fm {
            Shack::two(s.clone(), rig(&s, true), rig(f, true), seed(), now, |_| {})
        } else {
            Radio::new(s.clone(), rig(&s, false), seed(), now, |_| {}).map(Shack::one)
        };
        let mut r = r.unwrap_or_else(|e| fail(&format!("{}: {e}", s.folder)));
        let b = opt("--bands-in").unwrap_or(p.clone());
        r.settings_file(b.clone().into()).unwrap_or_else(|e| fail(&format!("{b}: {e}")));
        r.started_with(p.into());
        Mode::Radio(Box::new(Mutex::new(r)))
    } else if mode == "demo" {
        let me = me.unwrap_or(openqtc::demo::call(0));
        Mode::Demo(Mutex::new(Demo::new(me, unix(), unix())))
    } else {
        let mut l = Listener::new(me, grid);
        let path = std::path::PathBuf::from(opt("--heard").unwrap_or("heard.log".into()));
        match l.record(&path, unix()) {
            Ok(n) => println!("{n} earlier frames read from {}", path.display()),
            Err(e) => fail(&format!("{}: {e}", path.display())),
        }
        Mode::Listen(Mutex::new(l))
    });
    let k = m.clone();
    let port = http::start_on(*at.ip(), at.port(), move |r| answer(&k, r)).unwrap_or_else(|e| fail(&format!("{at}: {e}")));
    println!("Open http://127.0.0.1:{port}");
    if !at.ip().is_loopback() {
        println!("The page is open to your network. Anyone there can transmit with this station.");
    }
    match &*m {
        Mode::Radio(r) => operate(r),
        Mode::Listen(l) => listen::run(l, &modem, &AtomicBool::new(false)),
        Mode::Demo(d) => {
            let mut last = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let ms = last.elapsed().as_secs_f64() * 1000.0;
                last = Instant::now();
                // after the computer slept: don't catch up
                d.lock().unwrap().pass(ms.min(500.0));
            }
        }
    }
}
