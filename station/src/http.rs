//! A very small web server for one operator. It answers on 127.0.0.1 only, unless the operator opens it to the local network.
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub form: HashMap<String, String>,
    pub body: Vec<u8>,
}
pub struct Reply {
    pub code: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
}
impl Reply {
    pub fn json(code: u16, j: &crate::json::J) -> Reply {
        Reply { code, kind: "application/json", body: j.text().into_bytes() }
    }
}

pub fn fields(s: &str) -> HashMap<String, String> {
    s.split('&').filter(|x| !x.is_empty()).map(|x| x.split_once('=').unwrap_or((x, ""))).map(|(k, v)| (plain(k), plain(v))).collect()
}
fn plain(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(v)) => {
                o.push(v);
                i += 2;
            }
            (b'+', _) => o.push(b' '),
            (c, _) => o.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Is this request from our own page? Other web sites open in the same browser can reach 127.0.0.1 too.
fn ours(host: Option<&str>, origin: Option<&str>, port: u16) -> bool {
    let names = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    host.is_some_and(|h| names.iter().any(|n| n == h)) && origin.is_none_or(|o| o.strip_prefix("http://").is_some_and(|o| names.iter().any(|n| n == o)))
}

/// The same with the page open to the local network. Other web sites still can't press its buttons: a request must come
/// from the page it goes to, and be sent to an address or to a name that only a local network has. An internet name could
/// be some web site's own, pointed at this computer.
fn ours_on_network(host: Option<&str>, origin: Option<&str>) -> bool {
    let Some(host) = host.map(str::to_ascii_lowercase) else { return false };
    let from_page = origin.is_none_or(|o| {
        let o = o.to_ascii_lowercase();
        o.strip_prefix("http://").or(o.strip_prefix("https://")) == Some(&host)
    });
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    let local = [".local", ".lan", ".home", ".internal", ".home.arpa"];
    from_page && !name.is_empty() && (name.parse::<IpAddr>().is_ok() || !name.contains('.') || local.iter().any(|e| name.ends_with(e)))
}

fn serve(s: TcpStream, port: u16, network: bool, f: &dyn Fn(Request) -> Reply) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut r = BufReader::new((&s).take(300_000));
    let mut l = String::new();
    r.read_line(&mut l)?;
    let mut w = l.split_whitespace();
    let (Some(method), Some(url)) = (w.next(), w.next()) else { return Ok(()) };
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let (mut len, mut host, mut origin) = (0usize, None, None);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse().unwrap_or(usize::MAX),
                "host" => host = Some(v.trim().to_string()),
                "origin" => origin = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    let page = ours(host.as_deref(), origin.as_deref(), port) || network && ours_on_network(host.as_deref(), origin.as_deref());
    // a file as it is, not a form
    let raw = path == "/api/file" || path == "/api/files/add";
    let a = if !page {
        Reply { code: 403, kind: "text/plain", body: b"Open this page by its own address.".to_vec() }
    } else if len > if raw { 250_000 } else { 50_000 } {
        Reply { code: 413, kind: "text/plain", body: b"Too long.".to_vec() }
    } else {
        let mut b = vec![0; len];
        r.read_exact(&mut b)?;
        let form = if raw { HashMap::new() } else { fields(&String::from_utf8_lossy(&b)) };
        f(Request { method: method.into(), path: path.into(), query: fields(query), form, body: b })
    };
    let what = match a.code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let mut s = &s;
    write!(s, "HTTP/1.1 {} {what}\r\nContent-Type: {}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n", a.code, a.kind, a.body.len())?;
    s.write_all(&a.body)
}

/// Port 0 picks a free one. Returns the port; the work goes on in the background.
pub fn start(port: u16, f: impl Fn(Request) -> Reply + Send + Sync + 'static) -> io::Result<u16> {
    start_on(Ipv4Addr::LOCALHOST, port, f)
}

/// The same on another of this computer's addresses, 0.0.0.0 for all. 127.0.0.1 always answers too: `openqtc stop` uses it.
pub fn start_on(at: Ipv4Addr, port: u16, f: impl Fn(Request) -> Reply + Send + Sync + 'static) -> io::Result<u16> {
    let first = TcpListener::bind((if at.is_unspecified() { at } else { Ipv4Addr::LOCALHOST }, port))?;
    let port = first.local_addr()?.port();
    let second = if at.is_unspecified() || at.is_loopback() { None } else { Some(TcpListener::bind((at, port))?) };
    let (f, busy) = (Arc::new(f), Arc::new(AtomicUsize::new(0)));
    for l in [Some(first), second].into_iter().flatten() {
        listen(l, port, !at.is_loopback(), f.clone(), busy.clone());
    }
    Ok(port)
}

fn listen(l: TcpListener, port: u16, network: bool, f: Arc<impl Fn(Request) -> Reply + Send + Sync + 'static>, busy: Arc<AtomicUsize>) {
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(s) = s else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if busy.load(Ordering::SeqCst) >= 64 {
                continue;
            }
            busy.fetch_add(1, Ordering::SeqCst);
            let (f, busy) = (f.clone(), busy.clone());
            std::thread::spawn(move || {
                let _ = serve(s, port, network, &*f);
                busy.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
}

#[test]
fn only_our_own_page_gets_an_answer() {
    let host = |h| ours_on_network(Some(h), None);
    for h in ["10.0.0.20:8470", "[fe80::1]:8470", "aprs", "aprs:8470", "Aprs.local:8470", "aprs.lan", "pi.home.arpa", "localhost:8470"] {
        assert!(host(h), "{h}");
        assert!(ours_on_network(Some(h), Some(&format!("http://{h}"))), "{h}");
    }
    // an internet name pointed at this computer, and names that only look local
    for h in ["evil.example:8470", "evil.example", "10.0.0.20.evil.example", "aprs.local.evil.example", "local.evil.com", "", ":8470", "[]"] {
        assert!(!host(h), "{h}");
    }
    // a page from somewhere else, open in the same browser
    for o in ["http://evil.example", "https://evil.example", "http://10.0.0.21:8470", "http://10.0.0.20", "null", ""] {
        assert!(!ours_on_network(Some("10.0.0.20:8470"), Some(o)), "{o}");
    }
    assert!(!ours_on_network(None, None));
    // not opened to the network: this computer only
    assert!(ours(Some("127.0.0.1:8470"), None, 8470) && !ours(Some("10.0.0.20:8470"), None, 8470) && !ours(Some("aprs"), None, 8470));
}
