pub mod aprs;
pub mod bands;
pub mod config;
pub mod demo;
pub mod desk;
pub mod disk;
pub mod http;
pub mod json;
pub mod listen;
pub mod radio;
pub mod share;
pub mod shack;
pub mod shelf;
pub mod talk;
pub mod view;

/// Seconds since 1970.
pub fn unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
