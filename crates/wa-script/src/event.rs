//! `EVNT` resources bind an event to the scripts that handle it.
//!
//! ```text
//! [u8; 16]   GUID of the plug-in that raises the event (all zero = core)
//! u32 nargs, nargs × u32   argument types (0x80 appears to be an object
//!                          handle, 2 an int)
//! u32 nhandlers, nhandlers × { u32 script, u32 filter }
//! (zero padding; only in Warcr099)
//! ```
//!
//! A handler runs when the event's first argument equals `filter`
//! (a key code, button id, …), or always when `filter` is 0; e.g.
//! `xKeyDown` in Warcr001 is `(0x4EA, 0x1B /* Esc */), (0x428, 0)`.
//! Which argument the filter tests is inferred from the data, not yet
//! confirmed in the engine code.
//!
//! The resource id is the event code (`xAnimationEnd` = 2 …); the symbol
//! table names both the events and the handlers (`onxAnimationEnd`).

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBinding {
    pub source: [u8; 16],
    pub arg_types: Vec<u32>,
    pub handlers: Vec<Handler>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handler {
    pub script: u32,
    /// 0 = any.
    pub filter: u32,
}

impl EventBinding {
    pub fn parse(bytes: &[u8]) -> Result<EventBinding> {
        let mut at = 16;
        let source: [u8; 16] = bytes.get(..16).ok_or(Error::BadEvent)?.try_into().unwrap();
        let mut next = || -> Result<u32> {
            let v = bytes.get(at..at + 4).ok_or(Error::BadEvent)?;
            at += 4;
            Ok(u32::from_le_bytes(v.try_into().unwrap()))
        };
        let nargs = next()?;
        let arg_types = (0..nargs).map(|_| next()).collect::<Result<_>>()?;
        let nhandlers = next()?;
        let handlers = (0..nhandlers).map(|_| Ok(Handler { script: next()?, filter: next()? })).collect::<Result<_>>()?;
        // 17 bindings in Warcr099 carry 4–16 bytes of zero padding.
        if bytes[at.min(bytes.len())..].iter().any(|&b| b != 0) {
            return Err(Error::BadEvent);
        }
        Ok(EventBinding { source, arg_types, handlers })
    }

    /// The GUID in the usual text form.
    pub fn source_guid(&self) -> String {
        let s = &self.source;
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{}",
            u32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            u16::from_le_bytes([s[4], s[5]]),
            u16::from_le_bytes([s[6], s[7]]),
            s[8],
            s[9],
            s[10..].iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_animation_end_binding() {
        // From Warcr125: xAnimationEnd → script 0x6d79.
        let mut b = vec![0x8a, 0xec, 0x1a, 0xee, 0x16, 0x42, 0xd0, 0x11, 0x9d, 0xbe, 0x9b, 0x06, 0x81, 0x6b, 0x6f, 0x3e];
        for w in [2u32, 0x80, 2, 1, 0x6d79, 0] {
            b.extend(w.to_le_bytes());
        }
        let e = EventBinding::parse(&b).unwrap();
        assert_eq!(e.arg_types, [0x80, 2]);
        assert_eq!(e.handlers, [Handler { script: 0x6d79, filter: 0 }]);
        assert_eq!(e.source_guid(), "ee1aec8a-4216-11d0-9dbe-9b06816b6f3e");
        b.extend([0, 0, 0, 0]);
        assert_eq!(EventBinding::parse(&b).unwrap().handlers.len(), 1, "zero padding is accepted");
        b.push(7);
        assert_eq!(EventBinding::parse(&b), Err(Error::BadEvent));
    }
}
