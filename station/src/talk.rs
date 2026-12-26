//! A direct connection as the operator sees it: chat, their bulletins, one file at a time each way.
use openqtc_core::store::crc32;
use openqtc_core::wire::{Item, Msg, Rec};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// Bytes. At 500 Hz this already takes hours.
pub const LARGEST: usize = 200_000;
const PIECE: usize = 700;
/// Keep this little waiting in the modem, so that a line of chat needn't wait for a whole file.
const AHEAD: usize = 2800;

pub struct Out {
    pub name: String,
    data: Vec<u8>,
    pub at: usize,
    pub taken: Option<bool>,
    /// They checked it.
    pub done: Option<bool>,
}
pub struct Coming {
    pub name: String,
    pub size: usize,
    sum: u32,
    pub data: Vec<u8>,
    /// Our operator's answer.
    pub taken: Option<bool>,
    pub saved: Option<Result<String, String>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// We asked them.
    Asking,
    /// They ask our operator.
    Asked,
    Up,
    Over,
}

pub struct Talk {
    pub peer: String,
    pub hz: u32,
    pub wide: bool,
    pub stage: Stage,
    /// We asked for it; when it came about, milliseconds.
    pub ours: bool,
    pub since: u64,
    pub why: &'static str,
    /// Milliseconds, whether it's ours, text.
    pub lines: Vec<(u64, bool, String)>,
    pub listing: Option<Vec<Item>>,
    pub page: Option<Msg>,
    pub out: Option<Out>,
    pub coming: Option<Coming>,
}

/// A name that stays inside the folder whatever the other station sent.
pub fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || " ._-()".contains(c) { c } else { '_' }).take(60).collect();
    let s = s.trim_matches(|c| c == '.' || c == ' ').to_string();
    if s.is_empty() { "file".into() } else { s }
}

fn save(dir: &Path, name: &str, data: &[u8]) -> io::Result<String> {
    fs::create_dir_all(dir)?;
    let name = safe(name);
    let (stem, ext) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
    for n in 1..1000 {
        let p = dir.join(if n == 1 { name.clone() } else { format!("{stem} ({n}){ext}") });
        match OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => {
                f.write_all(data)?;
                f.sync_all()?;
                return Ok(p.display().to_string());
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

impl Talk {
    pub fn new(peer: String, hz: u32, wide: bool, stage: Stage) -> Talk {
        Talk { peer, hz, wide, stage, ours: stage == Stage::Asking, since: 0, why: "", lines: vec![], listing: None, page: None, out: None, coming: None }
    }

    /// A record from them; returns the answer, if one is due.
    pub fn got(&mut self, now: u64, r: Rec, dir: &Path) -> Option<Rec> {
        match r {
            Rec::Say(s) => {
                self.lines.push((now, false, crate::view::text(s.as_bytes())));
                if self.lines.len() > 1000 {
                    self.lines.remove(0);
                }
            }
            Rec::Listing(v) => self.listing = Some(v),
            Rec::Page(m) => self.page = Some(m),
            Rec::Offer { name, size, sum } => {
                let busy = self.coming.as_ref().is_some_and(|c| c.taken != Some(false) && c.saved.is_none());
                if busy || size as usize > LARGEST || size == 0 {
                    return Some(Rec::Take(false));
                }
                self.coming = Some(Coming { name: safe(&name), size: size as usize, sum, data: vec![], taken: None, saved: None });
            }
            Rec::Take(ok) => {
                if let Some(o) = self.out.as_mut().filter(|o| o.taken.is_none()) {
                    o.taken = Some(ok);
                }
            }
            Rec::Chunk { at, data } => {
                let c = self.coming.as_mut().filter(|c| c.taken == Some(true) && c.saved.is_none())?;
                if at as usize != c.data.len() || c.data.len() + data.len() > c.size {
                    c.saved = Some(Err("it arrived damaged".into()));
                    return Some(Rec::Done(false));
                }
                c.data.extend(data);
                if c.data.len() == c.size {
                    let r = if crc32(&c.data) == c.sum { save(dir, &c.name, &c.data).map_err(|e| format!("can't save it: {e}")) } else { Err("it arrived damaged".into()) };
                    let ok = r.is_ok();
                    c.saved = Some(r);
                    return Some(Rec::Done(ok));
                }
            }
            Rec::Done(ok) => {
                if let Some(o) = &mut self.out {
                    o.done = Some(ok);
                }
            }
            _ => {}
        }
        None
    }

    pub fn offer(&mut self, name: &str, data: Vec<u8>) -> Result<Rec, String> {
        if data.is_empty() || data.len() > LARGEST {
            return Err(format!("A file may have 1 to {LARGEST} bytes."));
        }
        if self.out.as_ref().is_some_and(|o| o.taken != Some(false) && o.done.is_none()) {
            return Err("One file at a time.".into());
        }
        let name = safe(name);
        let r = Rec::Offer { name: name.clone(), size: data.len() as u32, sum: crc32(&data) };
        self.out = Some(Out { name, data, at: 0, taken: None, done: None });
        Ok(r)
    }

    pub fn take(&mut self, yes: bool) -> Option<Rec> {
        let c = self.coming.as_mut().filter(|c| c.taken.is_none())?;
        c.taken = Some(yes);
        Some(Rec::Take(yes))
    }

    /// The next piece of our file, if the modem has room.
    pub fn piece(&mut self, waiting: usize) -> Option<Rec> {
        let o = self.out.as_mut().filter(|o| o.taken == Some(true) && o.done.is_none() && o.at < o.data.len() && waiting < AHEAD)?;
        let end = (o.at + PIECE).min(o.data.len());
        let r = Rec::Chunk { at: o.at as u32, data: o.data[o.at..end].to_vec() };
        o.at = end;
        Some(r)
    }
    pub fn out_size(&self) -> usize {
        self.out.as_ref().map_or(0, |o| o.data.len())
    }

    pub fn over(&mut self, why: &'static str) {
        (self.stage, self.why) = (Stage::Over, why);
        if let Some(c) = self.coming.as_mut().filter(|c| c.saved.is_none() && c.taken != Some(false)) {
            c.saved = Some(Err("the connection ended before it was complete".into()));
        }
        if let Some(o) = self.out.as_mut().filter(|o| o.done.is_none()) {
            o.done = Some(false);
        }
    }
}
