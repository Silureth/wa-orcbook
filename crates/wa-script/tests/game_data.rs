//! Parses every script and event binding in the real game data when
//! available (`WA_DATA` or `../W4` next to the engine checkout).

use std::path::PathBuf;

use wa_rsc::{Archive, Tag};
use wa_script::disasm::{self, decode_all};
use wa_script::{DebugInfo, EventBinding, Script};

fn data_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("WA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../W4"));
    dir.is_dir().then_some(dir)
}

#[test]
fn every_script_and_event_parses() {
    let Some(dir) = data_dir() else {
        eprintln!("game data not found; skipping");
        return;
    };
    let (mut scripts, mut events, mut lines) = (0, 0, 0);
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            for (p, e) in a.walk() {
                match p.last().tag {
                    Tag::SCRP => {
                        let s = Script::parse(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                        check_code(&s, &format!("{} {p}", path.display()));
                        lines += s.source.lines().count();
                        scripts += 1;
                    }
                    Tag::EVNT => {
                        EventBinding::parse(a.bytes(e)).unwrap_or_else(|err| panic!("{} {p}: {err}", path.display()));
                        events += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    eprintln!("{scripts} scripts ({lines} source lines), {events} event bindings");
    assert_eq!(scripts, 5_695);
    assert_eq!(events, 3_260);
}

/// Structural checks that would catch a wrong instruction encoding.
fn check_code(s: &Script, at: &str) {
    let instrs = decode_all(&s.code).unwrap_or_else(|e| panic!("{at}: {e}"));
    let starts: std::collections::HashSet<usize> = instrs.iter().map(|i| i.offset).collect();
    assert_eq!(instrs.last().map(|i| i.opcode), Some(0x20), "{at}: does not end with ret");
    for (n, i) in instrs.iter().enumerate() {
        if let Some(t) = i.jump_target() {
            assert!(starts.contains(&t), "{at}: jump at {:#x} lands mid-instruction ({t:#x})", i.offset);
        }
        if i.opcode == 0x63 && i.ty == 8 {
            let len = i.operands[1].value as usize;
            let (bytes, used) = disasm::string_literal(&instrs, n).unwrap();
            assert_eq!((bytes.len(), used), (len, len.div_ceil(60)), "{at}: string literal at {:#x}", i.offset);
        }
    }
    let dbg = DebugInfo::parse(&s.debug).unwrap_or_else(|e| panic!("{at}: {e}"));
    for r in &dbg.lines {
        assert!(starts.contains(&(r.code_offset as usize)) || r.code_offset as usize == s.code.len(), "{at}: line record off boundary");
    }
    // The source starts with the parameter list, optionally after a
    // return type: "(int anim)" or "int(int anim)".
    // ("int*(int menu, int mode)" too), so skip to the first '('.
    let params = s.source.split_once('(').and_then(|(_, r)| r.split_once(')')).map(|(p, _)| p.trim());
    let declared = match params {
        Some("") | None => 0,
        Some(p) => p.split(',').count() as u32,
    };
    assert_eq!(s.args_size, 4 * declared, "{at}: argument size vs source {params:?}");
    assert!(s.frame_size >= s.args_size, "{at}: frame smaller than arguments");
}

/// Run every script once with a stub engine (all system functions return
/// 0, scripts resolve within their own container). Nothing may panic; the
/// warning mix is printed for inspection.
#[test]
fn every_script_runs_with_a_stub_engine() {
    use std::collections::HashMap;
    use std::sync::Arc;
    use wa_script::{Host, Vm, Warning};

    struct Stub {
        scripts: HashMap<u32, Arc<Script>>,
        warnings: HashMap<&'static str, usize>,
        calls: usize,
        looping: Vec<u32>,
    }
    impl Host for Stub {
        fn script(&mut self, id: u32) -> Option<Arc<Script>> {
            self.scripts.get(&id).cloned()
        }
        fn call(&mut self, _vm: &mut Vm, _id: u32, _args: &[i32]) -> i32 {
            self.calls += 1;
            0
        }
        fn warn(&mut self, w: Warning) {
            let k = match w {
                Warning::BadAddress { .. } => "bad address",
                Warning::StackOverflow { .. } => "stack overflow",
                Warning::ArgumentCount { .. } => "argument count",
                Warning::Aborted { .. } => "aborted",
                Warning::MissingScript { .. } => "missing script",
                Warning::BudgetExhausted { script } => {
                    self.looping.push(script);
                    "budget exhausted"
                }
            };
            *self.warnings.entry(k).or_default() += 1;
        }
    }

    let Some(dir) = data_dir() else { return };
    let mut total = Stub { scripts: HashMap::new(), warnings: HashMap::new(), calls: 0, looping: Vec::new() };
    let mut runs = 0;
    for sub in std::fs::read_dir(&dir).unwrap().flatten().filter(|d| d.path().is_dir()) {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let path = f.path();
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsc")) {
                continue;
            }
            let a = Archive::open(&path).unwrap();
            let Some(section) = a.root().section(Tag::SCRP) else { continue };
            let mut stub = Stub { scripts: HashMap::new(), warnings: HashMap::new(), calls: 0, looping: Vec::new() };
            for e in &section.entries {
                stub.scripts.insert(e.id as u32, Arc::new(Script::parse(a.bytes(e)).unwrap()));
            }
            let ids: Vec<(u32, u32)> = stub.scripts.iter().map(|(&id, s)| (id, s.args_size / 4)).collect();
            for (id, nargs) in ids {
                let mut vm = Vm::new(65536, 4000);
                vm.budget = Some(200_000);
                vm.call_event(&mut stub, id, &vec![0; nargs as usize]);
                runs += 1;
            }
            for (k, v) in stub.warnings {
                *total.warnings.entry(k).or_default() += v;
            }
            total.calls += stub.calls;
            if let Some(&first) = stub.looping.first() {
                let name = a.symbols().and_then(|t| t.name_of(Tag::SCRP, first)).unwrap_or("?");
                eprintln!("  loops: {} {first:#06x} {name}", path.file_name().unwrap().to_string_lossy());
            }
        }
    }
    eprintln!("{runs} script runs, {} system calls, warnings: {:?}", total.calls, total.warnings);
    assert_eq!(runs, 5_695);
}
