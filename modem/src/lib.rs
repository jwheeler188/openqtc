pub mod pair;
pub mod rig;
pub mod runner;
pub mod xara;

/// What a modem must offer. Everything above this line of the program works with any modem that does.
pub trait Modem {
    /// The lock: until this is called with true, nothing below may make the modem transmit. False also ends or gives up a
    /// connection. A broadcast the modem already holds can't be called back.
    fn arm(&mut self, on: bool);
    /// Answer calls to our call sign. Only while armed.
    fn answer(&mut self, on: bool);
    /// Send one broadcast as soon as the channel is clear. `Event::Sent` follows when it has been on the air.
    fn broadcast(&mut self, frame: &[u8]);
    fn connect(&mut self, me: &str, peer: &str);
    /// Use a 2300 Hz signal instead of 500 Hz. Only while not connected.
    fn wide(&mut self, _on: bool) {}
    fn write(&mut self, data: &[u8]);
    /// End the connection once everything written has arrived.
    fn disconnect(&mut self);
    /// End it now, or stop calling.
    fn abort(&mut self);
    fn events(&mut self) -> Vec<Event>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// `mended`: damaged copies that the modem put together to read it. 0: read normally.
    Heard { frame: Vec<u8>, snr: f64, mended: u8 },
    /// A broadcast of another kind (0 = AX.25).
    Other { kind: u8, frame: Vec<u8> },
    Sent,
    Busy(bool),
    Ptt(bool),
    /// The caller comes first.
    Connected { caller: String, answerer: String },
    /// The modem couldn't start the call just now.
    CallRefused,
    Data(Vec<u8>),
    /// Bytes given to the modem that haven't arrived yet.
    Buffer(usize),
    /// Bits per second of what just went out or came in over a connection.
    Speed(u32),
    Disconnected,
    /// The program on the other end of the ports is gone.
    Lost,
}

/// No modem connected: nothing happens.
impl<M: Modem> Modem for Option<M> {
    fn arm(&mut self, on: bool) {
        self.iter_mut().for_each(|m| m.arm(on));
    }
    fn answer(&mut self, on: bool) {
        self.iter_mut().for_each(|m| m.answer(on));
    }
    fn broadcast(&mut self, f: &[u8]) {
        self.iter_mut().for_each(|m| m.broadcast(f));
    }
    fn connect(&mut self, a: &str, b: &str) {
        self.iter_mut().for_each(|m| m.connect(a, b));
    }
    fn wide(&mut self, on: bool) {
        self.iter_mut().for_each(|m| m.wide(on));
    }
    fn write(&mut self, d: &[u8]) {
        self.iter_mut().for_each(|m| m.write(d));
    }
    fn disconnect(&mut self) {
        self.iter_mut().for_each(|m| m.disconnect());
    }
    fn abort(&mut self) {
        self.iter_mut().for_each(|m| m.abort());
    }
    fn events(&mut self) -> Vec<Event> {
        self.as_mut().map_or(vec![], |m| m.events())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ready {
    Yes,
    /// Not now: the radio doesn't answer, or refuses.
    No(String),
    /// Someone turned the dial or changed the mode: the radio is theirs.
    Taken(String),
}

pub trait Rig {
    /// Some(channel number) or None = the home frequency. Does nothing while the radio isn't ours.
    fn tune(&mut self, channel: Option<u8>);
    /// Asks the radio itself whether it is where `tune` put it. Called before every transmission.
    fn ready(&mut self) -> Ready {
        Ready::Yes
    }
    /// What the radio shows while it isn't ours. Only asks, changes nothing. None = no answer.
    fn shows(&mut self) -> Option<String> {
        None
    }
    /// What channel number `DIRECT` means from now on, in Hz.
    fn direct(&mut self, _hz: u32) {}
    /// Another band. Only while the radio isn't held.
    fn plan(&mut self, _home: u32, _channels: Vec<u32>) {}
    /// Take the radio, or leave it alone.
    fn hold(&mut self, _on: bool) {}
}
