//! A very small web server for one operator on this computer. It answers on 127.0.0.1 only.
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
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

fn serve(s: TcpStream, port: u16, f: &dyn Fn(Request) -> Reply) -> io::Result<()> {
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
    let a = if !ours(host.as_deref(), origin.as_deref(), port) {
        Reply { code: 403, kind: "text/plain", body: b"Open this page by its own address.".to_vec() }
    } else if len > if path == "/api/file" { 250_000 } else { 50_000 } {
        Reply { code: 413, kind: "text/plain", body: b"Too long.".to_vec() }
    } else {
        let mut b = vec![0; len];
        r.read_exact(&mut b)?;
        let form = if path == "/api/file" { HashMap::new() } else { fields(&String::from_utf8_lossy(&b)) };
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
    let l = TcpListener::bind(("127.0.0.1", port))?;
    let port = l.local_addr()?.port();
    let (f, busy) = (Arc::new(f), Arc::new(AtomicUsize::new(0)));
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
                let _ = serve(s, port, &*f);
                busy.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(port)
}
