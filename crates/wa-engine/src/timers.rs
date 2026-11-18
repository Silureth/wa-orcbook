//! The 16 script timers (play44 0x1000C2E0 and friends), in milliseconds.

pub const SLOTS: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timer {
    pub start: i64,
    pub interval: i64,
    /// Remaining firings; −1 = forever, 0 = stopped.
    pub count: i32,
    /// Script to run (Arg1 = timer index), or 0 to send xTimer.
    pub script: u16,
    saved: i32,
}

#[derive(Debug, Clone, Default)]
pub struct Timers {
    pub slots: [Timer; SLOTS],
}

/// What a firing timer asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fire {
    Script { timer: usize, script: u16 },
    /// xTimer event (0x11) with the timer index.
    Event { timer: usize },
}

impl Timers {
    fn slot(&mut self, t: i32) -> Option<&mut Timer> {
        // The original does not bounds-check; we ignore bad indices.
        usize::try_from(t).ok().and_then(|i| self.slots.get_mut(i))
    }

    /// StartTimer / SingleEvent: `interval` in 1/100 s.
    pub fn start(&mut self, t: i32, interval: i32, script: i32, now: i64, once: bool) {
        if let Some(s) = self.slot(t) {
            *s = Timer { start: now, interval: interval as i64 * 10, count: if once { 1 } else { -1 }, script: script as u16, saved: 0 };
        }
    }

    pub fn stop(&mut self, t: i32) {
        if let Some(s) = self.slot(t) {
            s.count = 0;
            s.script = 0;
        }
    }

    /// SuspendTimer: pausing keeps the remaining time.
    pub fn suspend(&mut self, t: i32, on: bool, now: i64) {
        if let Some(s) = self.slot(t) {
            if on && s.count != 0 {
                s.saved = s.count;
                s.start -= now;
                s.count = 0;
            } else if !on && s.count == 0 {
                s.count = s.saved;
                s.start += now;
                s.saved = 0;
            }
        }
    }

    /// The timers due at `now`, in slot order (each restarts at `now`).
    pub fn due(&mut self, now: i64) -> Vec<Fire> {
        let mut out = Vec::new();
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.count != 0 && s.start + s.interval <= now {
                if s.count != -1 {
                    s.count -= 1;
                }
                s.start = now;
                out.push(if s.script != 0 { Fire::Script { timer: i, script: s.script } } else { Fire::Event { timer: i } });
            }
        }
        out
    }

    /// Clear timers whose script no longer exists (after a page is freed).
    pub fn revalidate(&mut self, exists: impl Fn(u16) -> bool) {
        for s in &mut self.slots {
            if s.script != 0 && !exists(s.script) {
                s.count = 0;
                s.script = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeating_single_and_suspended() {
        let mut t = Timers::default();
        t.start(0, 10, 0x500, 1000, false); // every 100 ms
        t.start(1, 25, 0, 1000, true); // once after 250 ms, xTimer
        assert_eq!(t.due(1099), []);
        assert_eq!(t.due(1100), [Fire::Script { timer: 0, script: 0x500 }]);
        assert_eq!(t.due(1250), [Fire::Script { timer: 0, script: 0x500 }, Fire::Event { timer: 1 }]);
        assert_eq!(t.due(2000), [Fire::Script { timer: 0, script: 0x500 }], "single event is done");
        t.suspend(0, true, 2050); // 50 ms elapsed of 100
        assert_eq!(t.due(5000), []);
        t.suspend(0, false, 5000);
        assert_eq!(t.due(5049), []);
        assert_eq!(t.due(5050), [Fire::Script { timer: 0, script: 0x500 }]);
        t.stop(0);
        assert_eq!(t.due(9999), []);
        t.start(99, 1, 1, 0, false); // out of range: ignored
    }
}
