//! Event bindings loaded from `EVNT` resources, and the choice of handler
//! script for an incoming event. Mirrors Script.dll's EVNT sub-object
//! (handler 0x10008820).

use std::collections::HashMap;

use wa_script::EventBinding;

/// Bindings per event id; the front entry is the most recently loaded and
/// is the only one consulted.
#[derive(Debug, Default)]
pub struct EventTable {
    by_event: HashMap<u32, Vec<(u32, EventBinding)>>,
}

impl EventTable {
    /// Register `binding` for `event` on behalf of page `owner`.
    /// Bindings without handlers are ignored, as in the original.
    pub fn load(&mut self, event: u32, owner: u32, binding: EventBinding) {
        if !binding.handlers.is_empty() {
            self.by_event.entry(event).or_default().insert(0, (owner, binding));
        }
    }

    /// Remove every binding `owner` registered.
    pub fn unload(&mut self, owner: u32) {
        for list in self.by_event.values_mut() {
            list.retain(|(o, _)| *o != owner);
        }
        self.by_event.retain(|_, l| !l.is_empty());
    }

    pub fn binding(&self, event: u32) -> Option<&EventBinding> {
        self.by_event.get(&event)?.first().map(|(_, b)| b)
    }

    /// The handler script for `event` with these arguments, if any.
    pub fn handler(&self, event: u32, args: &[i32]) -> Option<u32> {
        choose_handler(self.binding(event)?, args)
    }

    /// The binding used for dispatch: the most recently loaded one whose
    /// page is enabled. A disabled page's scripts can't be found (GetRes
    /// skips it), so its binding would only lead to a missing script;
    /// page 34 disables Thrall set 211 for 213, whose own wFWInit handler
    /// must then answer, although 211 was loaded after it.
    pub fn active_binding(&self, event: u32, enabled: impl Fn(u32) -> bool) -> Option<&EventBinding> {
        self.by_event.get(&event)?.iter().find(|(owner, _)| enabled(*owner)).map(|(_, b)| b)
    }

    pub fn len(&self) -> usize {
        self.by_event.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_event.is_empty()
    }
}

/// Handler selection: with no declared arguments, the first handler.
/// Otherwise the first handler whose filter equals Arg1; a filter of 0
/// is the default (the last one seen before a match or the end wins).
pub fn choose_handler(b: &EventBinding, args: &[i32]) -> Option<u32> {
    if b.arg_types.is_empty() {
        return b.handlers.first().map(|h| h.script).filter(|&s| s != 0);
    }
    let first = args.first().copied().unwrap_or(0) as u32;
    let mut default = None;
    for h in &b.handlers {
        if h.filter == 0 {
            default = Some(h.script);
        }
        if h.filter == first {
            return (h.script != 0).then_some(h.script);
        }
    }
    default.filter(|&s| s != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wa_script::Handler;

    fn binding(arg_types: Vec<u32>, handlers: &[(u32, u32)]) -> EventBinding {
        EventBinding {
            source: [0; 16],
            arg_types,
            handlers: handlers.iter().map(|&(script, filter)| Handler { script, filter }).collect(),
        }
    }

    #[test]
    fn filters_and_default() {
        // Warcr001 xKeyDown: Esc → 0x4ea, anything else → 0x428.
        let b = binding(vec![2, 2, 2], &[(0x4ea, 0x1b), (0x428, 0)]);
        assert_eq!(choose_handler(&b, &[0x1b, 0, 0]), Some(0x4ea));
        assert_eq!(choose_handler(&b, &[0x41, 0, 0]), Some(0x428));
        let b = binding(vec![0x80], &[(0x476, 0x7528)]);
        assert_eq!(choose_handler(&b, &[1]), None);
        let b = binding(vec![], &[(0x10, 5)]);
        assert_eq!(choose_handler(&b, &[]), Some(0x10));
    }

    #[test]
    fn newest_binding_wins_and_unload_restores() {
        let mut t = EventTable::default();
        t.load(3, 1, binding(vec![2], &[(0x100, 0)]));
        t.load(3, 99, binding(vec![2], &[(0x200, 0)]));
        assert_eq!(t.handler(3, &[0]), Some(0x200));
        t.unload(99);
        assert_eq!(t.handler(3, &[0]), Some(0x100));
        t.unload(1);
        assert!(t.is_empty());
    }
}
