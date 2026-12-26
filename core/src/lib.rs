//! Station logic for an open HF relay network. No I/O here: the caller feeds in what the radio heard and the time, and
//! carries out the actions that come back. The simulator and the real station program use the same code.
pub mod call;
pub mod node;
pub mod phy;
pub mod place;
pub mod rng;
pub mod rules;
pub mod store;
pub mod text;
pub mod wire;
