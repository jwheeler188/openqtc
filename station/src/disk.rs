//! Files that survive a power cut in the middle of writing.
use openqtc_core::node::{restore, Config, Joint, Node};
use openqtc_core::store::crc32;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"RELAYST1";

fn write(p: &Path, b: &[u8]) -> io::Result<()> {
    let mut f = File::create(p)?;
    f.write_all(b)?;
    // on macOS this asks the drive itself to finish (F_FULLFSYNC)
    f.sync_all()
}

/// The station's state. There is always one complete copy on the disk: the new one is written beside the old.
pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: impl Into<PathBuf>) -> Store {
        Store { path: path.into() }
    }
    fn old(&self) -> PathBuf {
        self.path.with_extension("old")
    }

    pub fn save(&self, state: &[u8]) -> io::Result<()> {
        let mut b = MAGIC.to_vec();
        b.extend(crc32(state).to_be_bytes());
        b.extend(state);
        let new = self.path.with_extension("new");
        write(&new, &b)?;
        if sound(&self.path).is_some() {
            fs::rename(&self.path, self.old())?;
        }
        fs::rename(&new, &self.path)?;
        if let Some(d) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            File::open(d)?.sync_all()?;
        }
        Ok(())
    }

    /// Ok(None): a new station. Err: there are files but none can be read; starting empty would lose messages.
    pub fn load(&self) -> io::Result<Option<Vec<u8>>> {
        for p in [self.path.clone(), self.old()] {
            if let Some(s) = sound(&p) {
                return Ok(Some(s));
            }
        }
        if self.path.exists() || self.old().exists() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} is damaged", self.path.display())));
        }
        Ok(None)
    }

    pub fn node(&self, cfg: Config, seed: u64, now: u64) -> io::Result<Node> {
        match self.load()? {
            None => {
                let mut n = Node::new(cfg, seed, now);
                n.fresh_numbers(now);
                Ok(n)
            }
            Some(b) => Node::from_snapshot(cfg, seed, now, &b).ok_or_else(|| self.foreign()),
        }
    }

    /// The same for a station with two radios. A file from the time with one radio, for FM if `was_fm`, is taken over.
    pub fn pair(&self, fm: Config, hf: Config, was_fm: bool, seed: u64, now: u64) -> io::Result<(Joint, Node, Node)> {
        match self.load()? {
            None => {
                let (mut a, mut b) = (Node::new(fm, seed, now), Node::new(hf, seed ^ 0x5A, now));
                a.fresh_numbers(now);
                b.fresh_numbers(now);
                Ok((Joint::default(), a, b))
            }
            Some(b) => restore(fm, hf, was_fm, seed, now, &b).ok_or_else(|| self.foreign()),
        }
    }
    fn foreign(&self) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, format!("{} belongs to another call sign or version", self.path.display()))
    }

    /// For `Runner::save`.
    pub fn saver(self) -> Box<dyn FnMut(&Node) -> bool + Send> {
        Box::new(move |n| self.save(&n.snapshot()).is_ok())
    }
}

fn sound(p: &Path) -> Option<Vec<u8>> {
    let b = fs::read(p).ok()?;
    let r = b.strip_prefix(MAGIC)?;
    let (c, s) = r.split_at_checked(4)?;
    (c == crc32(s).to_be_bytes()).then(|| s.to_vec())
}

/// Everything heard, one line each: seconds since 1970, KISS type, bytes in hex. A torn last line is skipped.
pub struct Log {
    file: File,
}

pub type Line = (u64, u8, Vec<u8>);

impl Log {
    /// Opens the log and returns what was heard since `since`; older lines are dropped once the file is over 5 MB.
    pub fn open(path: &Path, since: u64) -> io::Result<(Log, Vec<Line>)> {
        let text = match fs::read(path) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let v: Vec<Line> = text.split_inclusive('\n').filter_map(line).filter(|l| l.0 >= since).collect();
        if text.len() > 5_000_000 {
            let keep: String = v.iter().map(show).collect();
            let new = path.with_extension("new");
            write(&new, keep.as_bytes())?;
            fs::rename(&new, path)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        if text.len() <= 5_000_000 && !text.is_empty() && !text.ends_with('\n') {
            file.write_all(b"\n")?;
        }
        Ok((Log { file }, v))
    }
    /// Waits until it is really on the disk.
    pub fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }
    pub fn add(&mut self, l: &Line) -> io::Result<()> {
        self.file.write_all(show(l).as_bytes())
    }
}

fn show(l: &Line) -> String {
    format!("{} {} {}\n", l.0, l.1, l.2.iter().map(|b| format!("{b:02x}")).collect::<String>())
}
fn line(s: &str) -> Option<Line> {
    let mut w = s.strip_suffix('\n')?.split(' ');
    let (t, k, h) = (w.next()?.parse().ok()?, w.next()?.parse().ok()?, w.next()?);
    if !h.is_ascii() || h.len() % 2 != 0 || w.next().is_some() {
        return None;
    }
    Some((t, k, (0..h.len() / 2).map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16)).collect::<Result<_, _>>().ok()?))
}
