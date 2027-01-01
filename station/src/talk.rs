//! A direct connection as the operator sees it: chat, their bulletins, one file at a time each way.
use openqtc_core::call::Call;
use openqtc_core::store::crc32;
use crate::shelf::{self, Part, Shelf};
use openqtc_core::wire::{File, Item, Msg, Rec};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// Bytes. At 500 Hz this already takes hours.
pub const LARGEST: usize = 200_000;
/// The largest file that can be fetched at 500 Hz: about what gets through before a station with nobody there ends the
/// connection. Larger ones need 2300 Hz, and so an operator at both ends.
pub const SMALL: usize = 10_000;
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
    /// We asked for it: what is missing can be fetched later.
    pub fetched: bool,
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

/// What we asked to read there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Want {
    List,
    Page(Call, u16),
    /// This page of the list of files.
    Files(u16),
    File(u16),
    /// The list of the HF board of a station with two radios, and a bulletin on it by its place there.
    Far,
    FarPage(u16, Call, u16),
}

/// A line of the chat.
pub struct Line {
    /// Milliseconds.
    pub at: u64,
    pub mine: bool,
    pub text: String,
    /// Ours: it is there once the other modem has confirmed this many bytes.
    pub mark: u64,
    /// The transmitter came on after it was written, with little else waiting before it.
    pub sent: bool,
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
    pub lines: Vec<Line>,
    /// Which of the modem's connections this is, and how many bytes the other modem has confirmed in it.
    pub link: u64,
    pub arrived: u64,
    /// Asked for and not here yet, with the same mark as a line, and when we asked.
    pub want: Option<(Want, u64, u64)>,
    pub listing: Option<Vec<Item>>,
    pub page: Option<Msg>,
    /// Their HF board; false: they have none, or an older program.
    pub far: Option<Vec<Item>>,
    pub no_far: bool,
    /// What stood at each place of our own HF board when they last asked.
    pub places: Vec<(Call, u16)>,
    pub out: Option<Out>,
    pub coming: Option<Coming>,
    /// Their files as far as listed, and whether there are more.
    pub files: Option<(bool, Vec<File>)>,
    /// The largest file to fetch over this connection.
    pub most: usize,
    /// They don't know files: an older program.
    pub no_files: bool,
    /// What we have already of the file we ask for.
    pub part: Option<Part>,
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
        Talk { peer, hz, wide, stage, ours: stage == Stage::Asking, since: 0, why: "", lines: vec![], link: 0, arrived: 0, want: None, listing: None, page: None, far: None, no_far: false, places: vec![], out: None, coming: None, files: None, most: if wide { LARGEST } else { SMALL }, no_files: false, part: None }
    }

    /// A record from them; returns the answer, if one is due.
    pub fn got(&mut self, now: u64, r: Rec, dir: &Path) -> Option<Rec> {
        match r {
            Rec::Say(s) => {
                // the answer to a request for something that they don't have
                let no = match self.want {
                    Some((Want::Page(c, n), ..)) => s.starts_with(&format!("Bulletin {c}/{n} ")),
                    Some((Want::FarPage(p, ..), ..)) => s.starts_with(&format!("Bulletin {}/{p} ", Call::board())),
                    Some((Want::Far, ..)) if s.starts_with(&format!("Bulletin {}/0 ", Call::board())) => {
                        (self.no_far, self.want) = (true, None);
                        return None;
                    }
                    Some((Want::File(_), ..)) => s.starts_with("File: "),
                    Some((Want::Files(n), ..)) if s.starts_with(&format!("Bulletin {}/{n} ", Call::files())) => {
                        (self.no_files, self.want) = (true, None);
                        return None;
                    }
                    _ => false,
                };
                if no {
                    self.want = None;
                }
                self.lines.push(Line { at: now, mine: false, text: crate::view::text(s.as_bytes()), mark: 0, sent: false });
                if self.lines.len() > 1000 {
                    self.lines.remove(0);
                }
            }
            Rec::Listing(v) if self.want.is_some_and(|w| w.0 == Want::Far) => (self.want, self.far) = (None, Some(v)),
            Rec::Listing(v) => {
                self.want = self.want.filter(|w| w.0 != Want::List);
                self.listing = Some(v);
            }
            Rec::Page(m) => {
                self.want = self.want.filter(|w| w.0 != Want::Page(m.origin, m.num) && !matches!(w.0, Want::FarPage(_, c, n) if (c, n) == (m.origin, m.num)));
                self.page = Some(m);
            }
            Rec::Files { more, files } => {
                let Some((Want::Files(n), ..)) = self.want else { return None };
                self.want = None;
                let mut v = self.files.take().filter(|_| n > 0).map_or(vec![], |f| f.1);
                v.extend(files.into_iter().map(|f| File { name: safe(&f.name), ..f }));
                self.files = Some((more, v));
            }
            Rec::Fetch { num, at, sum } => {
                if self.out.as_ref().is_some_and(|o| o.taken != Some(false) && o.done.is_none()) {
                    return Some(Rec::Say("File: one at a time, please.".into()));
                }
                let Some((name, data)) = Shelf(dir.with_file_name("shared")).read(num) else {
                    return Some(Rec::Say("File: it isn't here any more. Please read the list again.".into()));
                };
                if data.len() > self.most {
                    return Some(Rec::Say("File: too large for 500 Hz. It needs a connection at 2300 Hz.".into()));
                }
                let (name, ours) = (safe(&name), crc32(&data));
                let at = if sum == ours && (at as usize) < data.len() { at as usize } else { 0 };
                let r = Rec::Offer { name: name.clone(), size: data.len() as u32, sum: ours };
                self.out = Some(Out { name, data, at, taken: Some(true), done: None });
                return Some(r);
            }
            Rec::Offer { name, size, sum } if matches!(self.want, Some((Want::File(_), ..))) && size > 0 && size as usize <= LARGEST => {
                // what we asked for: it comes without another word
                self.want = None;
                let data = self.part.take().filter(|p| p.sum == sum && p.data.len() < size as usize).map_or(vec![], |p| p.data);
                self.coming = Some(Coming { name: safe(&name), size: size as usize, sum, data, taken: Some(true), saved: None, fetched: true });
            }
            Rec::Offer { name, size, sum } => {
                let busy = self.coming.as_ref().is_some_and(|c| c.taken != Some(false) && c.saved.is_none());
                if busy || size as usize > LARGEST || size == 0 {
                    return Some(Rec::Take(false));
                }
                self.coming = Some(Coming { name: safe(&name), size: size as usize, sum, data: vec![], taken: None, saved: None, fetched: false });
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
                    if c.fetched {
                        shelf::keep_part(dir, &self.peer, &c.name, c.size, 0, &[]);
                    }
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

    /// Asks for a file on their list.
    pub fn fetch(&mut self, num: u16, dir: &Path) -> Result<Rec, String> {
        let f = self.files.iter().flat_map(|f| &f.1).find(|f| f.num == num).ok_or("That file isn't on their list.")?;
        if f.size as usize > self.most {
            return Err(format!("At 500 Hz only files up to {} kB can be fetched. This one needs a connection at 2300 Hz, with an operator at both stations.", SMALL / 1000));
        }
        if self.coming.as_ref().is_some_and(|c| c.taken != Some(false) && c.saved.is_none()) {
            return Err("One file at a time.".into());
        }
        self.part = shelf::part(dir, &self.peer, &f.name, f.size as usize);
        let (at, sum) = self.part.as_ref().map_or((0, 0), |p| (p.data.len() as u32, p.sum));
        Ok(Rec::Fetch { num, at, sum })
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

    pub fn over(&mut self, why: &'static str, dir: &Path) {
        (self.stage, self.why, self.want) = (Stage::Over, why, None);
        if let Some(c) = self.coming.as_mut().filter(|c| c.saved.is_none() && c.taken != Some(false)) {
            c.saved = Some(Err(if c.fetched && !c.data.is_empty() {
                shelf::keep_part(dir, &self.peer, &c.name, c.size, c.sum, &c.data);
                format!("the connection ended at {}%. Fetch it again later: it goes on from there", 100 * c.data.len() / c.size)
            } else {
                "the connection ended before it was complete".into()
            }));
        }
        if let Some(o) = self.out.as_mut().filter(|o| o.done.is_none()) {
            o.done = Some(false);
        }
    }
}
