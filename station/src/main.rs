use openqtc_core::{call::Call, place};
use openqtc_modem::{rig::RigCtl, xara::Xara};
use openqtc::{bands, config::{self, Settings}, demo::Demo, http::{self, Reply, Request}, json::J, listen::{self, Listener}, radio::{Clock, Radio}, unix, view::View};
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
    Radio(Box<Mutex<Radio<Xara, RigCtl>>>),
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
        if let Mode::Radio(r) = self { r.lock().unwrap().shares() } else { J::Null }
    }
    /// For the page: what the others told.
    fn shared(&self) -> Vec<u8> {
        match self {
            Mode::Radio(r) => r.lock().unwrap().shared(),
            Mode::Demo(d) => d.lock().unwrap().shared(),
            Mode::Listen(_) => b"null".to_vec(),
        }
    }
    fn look(&self, who: Call) {
        if let Mode::Radio(r) = self {
            r.lock().unwrap().look(who);
        }
    }
    fn act(&self, r: &Request) -> Result<(), String> {
        if let Mode::Radio(s) = self {
            let mut s = s.lock().unwrap();
            let done = radio(&mut s, r);
            if let Err(e) = &done {
                s.refused(&r.path, e);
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

fn radio(s: &mut Radio<Xara, RigCtl>, r: &Request) -> Result<(), String> {
    let g = |k: &str| r.form.get(k).map_or("", |s| s.trim());
    match r.path.as_str() {
        "/api/send" => {
            let to = Call::parse(&g("to").to_uppercase()).ok_or("That isn't a call sign.")?;
            if g("text").is_empty() {
                return Err("Nothing to send.".into());
            }
            s.send(to, g("text"))
        }
        "/api/post" if g("text").is_empty() => Err("Nothing to post.".into()),
        "/api/post" => s.post(g("text")),
        "/api/remove" => s.remove(Call::parse(g("from")).ok_or("Which one?")?, g("id").parse().map_err(|_| "Which one?")?),
        "/api/cancel" => s.cancel(number(g("id"))?),
        "/api/limits" => {
            let days = |k| g(k).parse().map_err(|_| "1 to 14 days.");
            s.set_limits(days("own")?, days("relay")?)
        }
        "/api/block" => s.block(Call::parse(&g("call").to_uppercase()).ok_or("That isn't a call sign.")?, g("on") == "yes"),
        "/api/sharing" => s.set_sharing(|old| old.change(g("mode"), g("server"), g("login"), g("password"), g("schedule") == "yes", g("waiting") == "yes", g("log") == "yes")),
        "/api/tx" => match g("on") {
            "yes" => s.switch(true),
            "no" => s.switch(false),
            _ => Err("on is yes or no".into()),
        },
        "/api/beacon" => s.beacon(),
        "/api/locate" => s.locate(Call::parse(g("call")).ok_or("Which station?")?),
        "/api/here" => {
            s.touch();
            Ok(())
        }
        "/api/away" => {
            s.leave();
            Ok(())
        }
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
        "/api/direct/files" => s.look_files(g("more") == "yes"),
        "/api/direct/fetch" => s.fetch(g("num").parse().map_err(|_| "Which one?")?),
        "/api/files/add" => s.put_file(r.query.get("name").map_or("file", |s| s), &r.body),
        "/api/files/remove" => s.drop_file(g("num").parse().map_err(|_| "Which one?")?),
        "/api/direct/take" => s.take(g("yes") == "yes"),
        "/api/file" => s.offer(r.query.get("name").map_or("file", |s| s), r.body.clone()),
        _ => Err("No such thing.".into()),
    }
}

/// Runs the station; the modem may come and go.
fn operate(r: &Mutex<Radio<Xara, RigCtl>>, set: &Settings) -> ! {
    let mut clock = Clock::default();
    let mut try_at = Instant::now();
    let wall = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    loop {
        let (now, gap) = clock.tick(wall());
        let up = {
            let mut r = r.lock().unwrap();
            r.step(now, gap);
            if r.connected() && r.run.modem.as_ref().is_some_and(|m| m.lost()) {
                r.unplug("The modem closed the connection. Trying again.".into());
                try_at = Instant::now() + Duration::from_secs(3);
            }
            r.connected()
        };
        if !up && Instant::now() >= try_at {
            // without the lock: this can take a while
            let at = |p: u16| std::net::ToSocketAddrs::to_socket_addrs(&(set.modem.as_str(), p)).and_then(|mut a| a.next().ok_or(std::io::ErrorKind::NotFound.into()));
            let [a, b, c] = set.modem_ports;
            let m = at(a).and_then(|a| Ok((a, at(b)?, at(c)?))).and_then(|(a, b, c)| Xara::open(a, b, c, &set.call.to_string()));
            let mut r = r.lock().unwrap();
            match m {
                Ok(m) => r.plug(m),
                Err(e) => r.unplug(format!("No modem at {} port {a}: {e}. Trying again.", set.modem)),
            }
            try_at = Instant::now() + Duration::from_secs(5);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn answer(m: &Mode, r: Request) -> Reply {
    let file = |kind, b: &[u8]| Reply { code: 200, kind, body: b.to_vec() };
    match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/") => file("text/html", include_bytes!("../static/index.html")),
        ("GET", "/leaflet.js") => file("text/javascript", include_bytes!("../static/leaflet.js")),
        ("GET", "/leaflet.css") => file("text/css", include_bytes!("../static/leaflet.css")),
        ("GET", "/api/files") => Reply::json(200, &if let Mode::Radio(s) = &*m { s.lock().unwrap().files_view() } else { J::Null }),
        ("GET", "/api/received") => match (&*m, r.query.get("name")) {
            (Mode::Radio(s), Some(n)) => match s.lock().unwrap().received(n) {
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
        return r.map_or_else(|e| fail(&format!("{p}: {e}")), |s| println!("{p} is in order, home {} kHz", f64::from(s.bands[0].home) / 1000.0));      // start.sh reads the home frequency from this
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

    let mut set = None;
    let m = Arc::new(if mode == "radio" {
        let p = opt("--settings").unwrap_or("station.conf".into());
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| fail(&format!("{p}: {e}\nMake one with: openqtc settings > {p}")));
        let s = Settings::read(&text).unwrap_or_else(|e| fail(&format!("{p}: {e}")));
        let rig = RigCtl::new(&s.rig, s.bands[0].home, s.bands[0].channels.clone(), &s.mode);
        let (now, _) = Clock::default().tick(unix() * 1000);
        let mut r = Radio::new(s.clone(), rig, unix() ^ u64::from(std::process::id()) << 32, now, |_| {}).unwrap_or_else(|e| fail(&format!("{}: {e}", s.folder)));
        let b = opt("--bands-in").unwrap_or(p.clone());
        r.settings_file(b.clone().into()).unwrap_or_else(|e| fail(&format!("{b}: {e}")));
        set = Some(s);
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
        Mode::Radio(r) => operate(r, &set.unwrap()),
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
