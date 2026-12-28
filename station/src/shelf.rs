//! Files that others can fetch over a direct connection: whatever the operator puts into the folder `shared`, nothing else.
use crate::talk::{safe, LARGEST};
use openqtc_core::store::crc32;
use openqtc_core::wire::File;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How many names are sent at a time.
pub const PAGE: usize = 15;

pub struct Shelf(pub PathBuf);

/// A file here, whether or not it is small enough to be offered.
pub struct Entry {
    pub num: u16,
    pub name: String,
    pub size: u64,
    pub t: u64,
}
impl Entry {
    pub fn fits(&self) -> bool {
        (1..=LARGEST as u64).contains(&self.size)
    }
}

/// Ordinary files directly in the folder: no links, which could lead anywhere, and no hidden ones.
fn plain(dir: &Path) -> Vec<(String, u64, u64)> {
    let mut v: Vec<(String, u64, u64)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let (name, m) = (e.file_name().into_string().ok()?, fs::symlink_metadata(e.path()).ok()?);
            let t = m.modified().ok()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            (m.is_file() && !name.starts_with('.')).then_some((name, m.len(), t))
        })
        .collect();
    v.sort();
    v
}

impl Shelf {
    /// A number belongs to one state of a file: after a change it is another one, so nobody gets something else than was listed.
    pub fn list(&self) -> Vec<Entry> {
        let mut v: Vec<Entry> = vec![];
        for (name, size, t) in plain(&self.0) {
            let mut num = crc32(format!("{name}/{size}/{t}").as_bytes()) as u16;
            while v.iter().any(|e| e.num == num) {
                num = num.wrapping_add(1);
            }
            v.push(Entry { num, name, size, t });
        }
        v
    }
    /// For another station: some of them, and whether there are more.
    pub fn page(&self, n: u16) -> (bool, Vec<File>) {
        let all: Vec<Entry> = self.list().into_iter().filter(Entry::fits).collect();
        let from = usize::from(n) * PAGE;
        let v = all.iter().skip(from).take(PAGE).map(|e| File { num: e.num, size: e.size as u32, name: safe(&e.name) }).collect();
        (all.len() > from + PAGE, v)
    }
    pub fn read(&self, num: u16) -> Option<(String, Vec<u8>)> {
        let e = self.list().into_iter().find(|e| e.num == num && e.fits())?;
        let b = fs::read(self.0.join(&e.name)).ok()?;
        (b.len() as u64 == e.size).then_some((e.name, b))
    }
    /// Never overwrites.
    pub fn add(&self, name: &str, data: &[u8]) -> Result<(), String> {
        let name = safe(name);
        if data.is_empty() || data.len() > LARGEST {
            return Err(format!("A file may have 1 to {LARGEST} bytes."));
        }
        fs::create_dir_all(&self.0).map_err(|e| format!("Can't save it: {e}"))?;
        let tmp = self.0.join(".new");
        let put = || -> io::Result<()> {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
            // fails if there is one of that name
            fs::hard_link(&tmp, self.0.join(&name))
        };
        let r = put();
        let _ = fs::remove_file(&tmp);
        r.map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { "There is a file of that name already. Remove it first.".into() } else { format!("Can't save it: {e}") })
    }
    /// Out of the area, but not deleted: it goes to the folder `unshared` beside it.
    pub fn remove(&self, num: u16) -> Result<(), String> {
        let e = self.list().into_iter().find(|e| e.num == num).ok_or("That file isn't there any more.")?;
        let to = self.0.with_file_name("unshared");
        fs::create_dir_all(&to).map_err(|e| format!("Can't remove it: {e}"))?;
        let at = (1..1000).map(|n| to.join(if n == 1 { e.name.clone() } else { format!("{n} {}", e.name) })).find(|p| !p.exists()).ok_or("Too many files of that name in the folder unshared.")?;
        fs::rename(self.0.join(&e.name), at).map_err(|e| format!("Can't remove it: {e}"))
    }
}

/// What came in, for the page: name, bytes, time; the newest first.
pub fn received(dir: &Path) -> Vec<(String, u64, u64)> {
    let mut v = plain(dir);
    v.sort_by_key(|f| std::cmp::Reverse(f.2));
    v.truncate(50);
    v
}
pub fn open(dir: &Path, name: &str) -> Option<Vec<u8>> {
    plain(dir).iter().any(|f| f.0 == name).then(|| fs::read(dir.join(name)).ok()).flatten()
}

/// The first part of a file whose connection ended too early. The next time only the rest is fetched.
pub struct Part {
    pub sum: u32,
    pub data: Vec<u8>,
}
fn tail(peer: &str, name: &str, size: usize) -> String {
    format!("-{peer}-{size}-{}", safe(name))
}
fn parts(dir: &Path) -> PathBuf {
    dir.join(".parts")
}
pub fn part(dir: &Path, peer: &str, name: &str, size: usize) -> Option<Part> {
    let end = tail(peer, name, size);
    let e = fs::read_dir(parts(dir)).ok()?.flatten().find(|e| e.file_name().to_string_lossy().get(8..) == Some(&end))?;
    let sum = u32::from_str_radix(e.file_name().to_string_lossy().get(..8)?, 16).ok()?;
    let data = fs::read(e.path()).ok()?;
    (!data.is_empty() && data.len() < size).then_some(Part { sum, data })
}
/// Keeps it, or with no data forgets it. Those nobody came back for in 30 days go too.
pub fn keep_part(dir: &Path, peer: &str, name: &str, size: usize, sum: u32, data: &[u8]) {
    let (d, end) = (parts(dir), tail(peer, name, size));
    for e in fs::read_dir(&d).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|a| a > Duration::from_secs(30 * 86_400));
        if old || e.file_name().to_string_lossy().get(8..) == Some(&end) {
            let _ = fs::remove_file(e.path());
        }
    }
    if !data.is_empty() {
        let _ = fs::create_dir_all(&d).and_then(|()| fs::write(d.join(format!("{sum:08x}{end}")), data));
    }
}
