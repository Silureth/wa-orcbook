//! The script virtual machine, after `Script.dll` (interpreter
//! 0x10001BA0, RunScript 0x10007B90, event entry 0x100081C0). The full
//! description, including the original's quirks we keep on purpose, is in
//! `docs/script-vm.md`.

use std::sync::Arc;

use crate::Script;

/// Native pointers handed to system functions (`pushaddr`, i.e. `&var`)
/// are script addresses plus this base, so hosts can tell them apart and
/// convert back with [`Vm::address_of_native`].
pub const NATIVE_BASE: u32 = 0x4000_0000;

/// Registers are addresses 0..=0x60, one dword each (r0 is the condition register).
const REGISTERS: usize = 0x61;
const MAX_STRINGS: usize = 2000;

/// Something the original engine reports as a warning (message box or
/// debugger message) but keeps running through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// Address outside memory; the access went to address 0 instead.
    BadAddress { script: u32, pc: usize, address: i32 },
    /// The stack grew past its reserved size.
    StackOverflow { script: u32, pc: usize },
    /// RunScript got a different argument count than the script declares.
    ArgumentCount { script: u32, expected: u32, got: u32 },
    /// The script aborted (code 0 = bad address in pushaddr, 2 = division
    /// by zero) and returned 0.
    Aborted { script: u32, pc: usize, code: u32 },
    /// The script referred to a script id the host does not have.
    MissingScript { script: u32 },
    /// More instructions than the VM's budget (a guard we add for tests
    /// and tools; the original would hang).
    BudgetExhausted { script: u32 },
}

/// The engine side: supplies scripts and executes system functions.
pub trait Host {
    fn script(&mut self, id: u32) -> Option<Arc<Script>>;
    /// System function `id` (opcode 0x13) with its arguments in call order.
    fn call(&mut self, vm: &mut Vm, id: u32, args: &[i32]) -> i32;
    fn warn(&mut self, _warning: Warning) {}
    /// A native stand-in for script `id`, called with `argc` arguments
    /// (read them with [`Vm::arg`]): Some(result) replaces running the
    /// script. For scripts whose compiled code was lost but whose job is
    /// known from their source.
    fn native_script(&mut self, _vm: &mut Vm, _id: u32, _argc: i32) -> Option<i32> {
        None
    }
}

#[derive(Debug, Clone, Default)]
struct StrRec {
    data: Vec<u16>,
    refs: i32,
}

/// Reference-counted strings, ids 1..2000 (0 = none).
#[derive(Debug, Clone)]
pub struct StringPool {
    slots: Vec<Option<StrRec>>,
    hint: usize,
}

impl Default for StringPool {
    fn default() -> Self {
        StringPool { slots: vec![None; MAX_STRINGS], hint: 1 }
    }
}

impl StringPool {
    fn valid(id: i32) -> Option<usize> {
        (1..MAX_STRINGS as i32).contains(&id).then_some(id as usize)
    }

    /// A new empty string with one reference; 0 if the pool is full.
    pub fn alloc(&mut self) -> i32 {
        for i in self.hint.max(1)..MAX_STRINGS {
            if self.slots[i].is_none() {
                self.slots[i] = Some(StrRec { data: Vec::new(), refs: 1 });
                self.hint = i + 1;
                return i as i32;
            }
        }
        0
    }

    /// Add a reference; creates an empty string if the slot is empty.
    pub fn add_ref(&mut self, id: i32) {
        if let Some(i) = Self::valid(id) {
            self.slots[i].get_or_insert_with(StrRec::default).refs += 1;
        }
    }

    /// Drop a reference; frees the string and zeroes `id` at refcount 0.
    pub fn release(&mut self, id: &mut i32) {
        let Some(i) = Self::valid(*id) else { return };
        let Some(rec) = self.slots[i].as_mut() else { return };
        rec.refs -= 1;
        if rec.refs < 1 {
            self.slots[i] = None;
            self.hint = self.hint.min(i);
            *id = 0;
        }
    }

    /// Make `id` safe to modify: clone it if shared, allocate if empty.
    pub fn make_unique(&mut self, id: &mut i32) {
        match Self::valid(*id).and_then(|i| self.slots[i].as_ref()) {
            Some(rec) if rec.refs >= 2 => {
                let data = rec.data.clone();
                let new = self.alloc();
                if new != 0 {
                    self.slots[new as usize].as_mut().unwrap().data = data;
                }
                self.release(id);
                *id = new;
            }
            Some(_) => {}
            None => *id = self.alloc(),
        }
    }

    pub fn get(&self, id: i32) -> Option<&[u16]> {
        Self::valid(id).and_then(|i| self.slots[i].as_ref()).map(|r| r.data.as_slice())
    }

    fn get_mut(&mut self, id: i32) -> Option<&mut Vec<u16>> {
        Self::valid(id).and_then(|i| self.slots[i].as_mut()).map(|r| &mut r.data)
    }

    /// Store `data` in `id` (made unique first).
    pub fn set(&mut self, id: &mut i32, data: Vec<u16>) {
        self.make_unique(id);
        if let Some(d) = self.get_mut(*id) {
            *d = data;
        }
    }

    pub fn text(&self, id: i32) -> Option<String> {
        self.get(id).map(String::from_utf16_lossy)
    }

    pub fn live(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }
}

/// Where an operand points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Reg(usize),
    Mem(usize),
    /// The instruction's own immediate slot.
    Imm(usize),
    /// The address-of scratch slot.
    Scratch,
    /// UTF-16 unit `unit` of string `id`, accessed as raw bytes.
    Str { id: i32, byte: usize },
}

struct Frame {
    script: Arc<Script>,
    id: u32,
    pc: usize,
    regs: [u32; REGISTERS],
    kinds: [u8; 5],
    values: [u32; 5],
    n: usize,
    scratch: u32,
}

enum Abort {
    Code(u32),
}

/// The script machine: shared memory, stack and strings.
pub struct Vm {
    mem: Vec<u8>,
    stack_size: usize,
    fp: i32,
    sp: i32,
    current: u32,
    depth: u32,
    pub strings: StringPool,
    rng: u32,
    /// Maximum instructions per outermost call (None = unlimited, like the original).
    pub budget: Option<u64>,
    executed: u64,
}

fn type_width(ty: u8) -> usize {
    match ty {
        1 => 1,
        5 => 2,
        _ => 4,
    }
}

impl Vm {
    /// `memory` and `stack` are `ScriptMem` and `ScriptStack` from book.ini
    /// (65536 and 4000 in the game).
    pub fn new(memory: usize, stack: usize) -> Vm {
        let size = memory + stack;
        Vm {
            mem: vec![0; size],
            stack_size: stack,
            fp: size as i32,
            sp: size as i32,
            current: 0,
            depth: 0,
            strings: StringPool::default(),
            rng: 1,
            budget: None,
            executed: 0,
        }
    }

    pub fn memory(&self) -> &[u8] {
        &self.mem
    }

    pub fn read_i32(&self, address: i32) -> Option<i32> {
        let a = usize::try_from(address).ok()?;
        self.mem.get(a..a + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()))
    }

    pub fn write_i32(&mut self, address: i32, value: i32) -> bool {
        let Ok(a) = usize::try_from(address) else { return false };
        match self.mem.get_mut(a..a + 4) {
            Some(b) => {
                b.copy_from_slice(&value.to_le_bytes());
                true
            }
            None => false,
        }
    }

    /// Convert a native pointer from `pushaddr` back to a script address.
    pub fn address_of_native(pointer: i32) -> Option<i32> {
        (pointer as u32).checked_sub(NATIVE_BASE).map(|a| a as i32)
    }

    /// Nesting depth of event-style script runs (0 = no script running).
    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// Argument `i` (0 = first) of a script call with `argc` arguments, as
    /// seen on entry to [`Vm::run_script`]: the caller pushed them in order,
    /// so the first is deepest.
    pub fn arg(&self, argc: i32, i: i32) -> i32 {
        self.read_i32(self.sp + 4 * (argc - 1 - i)).unwrap_or(0)
    }

    pub fn sp(&self) -> i32 {
        self.sp
    }

    pub fn fp(&self) -> i32 {
        self.fp
    }

    /// The MSVC `rand()` the original uses (seed 1, never reseeded).
    fn rand(&mut self) -> i32 {
        self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
        ((self.rng >> 16) & 0x7FFF) as i32
    }

    fn check_stack(&mut self, host: &mut dyn Host, pc: usize) {
        if (self.sp as i64) < (self.mem.len() - self.stack_size) as i64 {
            host.warn(Warning::StackOverflow { script: self.current, pc });
        }
    }

    /// Run a script as an event handler: push `args` (Arg1 first, so it
    /// ends up at fp−4), run, pop. Returns the script's result.
    pub fn call_event(&mut self, host: &mut dyn Host, script: u32, args: &[i32]) -> i32 {
        self.depth += 1;
        if self.depth == 1 {
            self.executed = 0;
        }
        for &a in args {
            self.sp -= 4;
            let sp = self.sp;
            self.write_i32(sp, a);
        }
        self.run_script(host, script, args.len() as i32);
        let result = self.read_i32(self.sp - 4).unwrap_or(0);
        self.sp += 4 * args.len() as i32;
        self.depth -= 1;
        result
    }

    /// RunScript: set up the frame, interpret, store the result at the
    /// caller's sp − 4. `argc` = −1 means "trust the script's declaration".
    pub fn run_script(&mut self, host: &mut dyn Host, id: u32, argc: i32) {
        if let Some(result) = host.native_script(self, id, argc) {
            if !self.write_i32(self.sp - 4, result) {
                host.warn(Warning::BadAddress { script: id, pc: 0, address: self.sp - 4 });
            }
            return;
        }
        let Some(script) = host.script(id) else {
            host.warn(Warning::MissingScript { script: id });
            return;
        };
        let (saved_fp, saved_sp, saved_id) = (self.fp, self.sp, self.current);
        self.current = id;
        let a = script.args_size as i32;
        let f = script.frame_size as i32;
        if argc != -1 {
            if argc != a / 4 {
                host.warn(Warning::ArgumentCount { script: id, expected: (a / 4) as u32, got: argc as u32 });
            }
            self.sp += 4 * argc - a;
        }
        self.fp = self.sp + a;
        self.sp = self.fp - f;
        self.check_stack(host, 0);
        for addr in (self.fp - f).max(0)..(self.fp - a).max(0) {
            if let Some(b) = self.mem.get_mut(addr as usize) {
                *b = 0;
            }
        }
        let result = self.interpret(host, id, script);
        self.sp = saved_sp;
        self.fp = saved_fp;
        self.current = saved_id;
        if !self.write_i32(saved_sp - 4, result) {
            host.warn(Warning::BadAddress { script: id, pc: 0, address: saved_sp - 4 });
        }
    }

    fn interpret(&mut self, host: &mut dyn Host, id: u32, script: Arc<Script>) -> i32 {
        let mut f = Frame { script, id, pc: 0, regs: [0; REGISTERS], kinds: [0; 5], values: [0; 5], n: 0, scratch: 0 };
        loop {
            let code_len = f.script.code.len();
            if f.pc >= code_len {
                return 0;
            }
            if let Some(b) = self.budget {
                self.executed += 1;
                if self.executed > b {
                    host.warn(Warning::BudgetExhausted { script: id });
                    return 0;
                }
            }
            let pc = f.pc;
            let code = &f.script.code;
            let Some(head) = code.get(pc..pc + 2) else { return 0 };
            let opcode = head[0] & 0x7F;
            let ty = head[1] >> 4;
            let n = (head[1] & 0x0F) as usize;
            if pc + 2 + 5 * n > code_len {
                return 0;
            }
            for i in 0..n.min(5) {
                let o = pc + 2 + 5 * i;
                let kind = code[o];
                let raw = u32::from_le_bytes(code[o + 1..o + 5].try_into().unwrap());
                f.kinds[i] = kind;
                // Immediates load only for types 1, 2, 3, 8 (u16 for type 5);
                // otherwise the slot keeps its previous value.
                if kind != 1 || matches!(ty, 1 | 2 | 3 | 8) {
                    f.values[i] = raw;
                } else if ty == 5 {
                    f.values[i] = (f.values[i] & 0xFFFF_0000) | (raw & 0xFFFF);
                }
            }
            f.n = n.min(5);
            let next = pc + 2 + 5 * n;
            match self.execute(host, &mut f, opcode, ty, next) {
                Ok(Flow::Next) => f.pc = next,
                Ok(Flow::Jump(offset)) => f.pc = (next as i64 + offset as i64) as usize,
                Ok(Flow::Goto(to)) => f.pc = to,
                Ok(Flow::Return(v)) => return v,
                Err(Abort::Code(code)) => {
                    host.warn(Warning::Aborted { script: id, pc, code });
                    return 0;
                }
            }
        }
    }

    // ---- addressing -------------------------------------------------------

    /// FUN_10003140: registers, globals (> 0x60) and frame-relative (< 0).
    fn address(&self, host: &mut dyn Host, f: &Frame, a: i32) -> Place {
        if (0..=0x60).contains(&a) {
            return Place::Reg(a as usize);
        }
        let abs = if a < 0 { self.fp as i64 + a as i64 } else { a as i64 };
        if abs >= 0 && (abs as usize) < self.mem.len() {
            Place::Mem(abs as usize)
        } else {
            host.warn(Warning::BadAddress { script: f.id, pc: f.pc, address: a });
            Place::Mem(0)
        }
    }

    /// FUN_100037F0: resolve operand `i`.
    fn operand(&mut self, host: &mut dyn Host, f: &mut Frame, i: usize) -> Place {
        let v = f.values[i] as i32;
        match f.kinds[i] {
            1 => Place::Imm(i),
            2 => self.address(host, f, v),
            3 => {
                let p = self.address(host, f, v);
                let inner = self.read(f, p, 4) as i32;
                self.address(host, f, inner)
            }
            4 => {
                f.scratch = if v < 0 { (self.fp + v) as u32 } else { v as u32 };
                Place::Scratch
            }
            5 => {
                let p = self.address(host, f, v);
                let e = self.read(f, p, 4) as i32;
                let (id, index) = (e >> 16, (e & 0xFFFF) as usize);
                match self.strings.get(id) {
                    Some(d) if index < d.len() => Place::Str { id, byte: index * 2 },
                    _ => Place::Mem(0),
                }
            }
            _ => Place::Mem(0),
        }
    }

    fn read(&self, f: &Frame, p: Place, width: usize) -> u32 {
        let mut b = [0u8; 4];
        match p {
            Place::Reg(r) => b = f.regs[r].to_le_bytes(),
            Place::Imm(i) => b = f.values[i].to_le_bytes(),
            Place::Scratch => b = f.scratch.to_le_bytes(),
            Place::Mem(o) => {
                for (k, x) in b.iter_mut().enumerate().take(width) {
                    *x = self.mem.get(o + k).copied().unwrap_or(0);
                }
            }
            Place::Str { id, byte } => {
                if let Some(d) = self.strings.get(id) {
                    for (k, x) in b.iter_mut().enumerate().take(width) {
                        let at = byte + k;
                        *x = d.get(at / 2).map_or(0, |u| u.to_le_bytes()[at % 2]);
                    }
                }
            }
        }
        let mut v = u32::from_le_bytes(b);
        if width < 4 {
            v &= (1 << (8 * width)) - 1;
        }
        v
    }

    fn write(&mut self, f: &mut Frame, p: Place, width: usize, value: u32) {
        let bytes = value.to_le_bytes();
        let patch = |old: u32| {
            let mut o = old.to_le_bytes();
            o[..width].copy_from_slice(&bytes[..width]);
            u32::from_le_bytes(o)
        };
        match p {
            Place::Reg(r) => f.regs[r] = patch(f.regs[r]),
            Place::Imm(i) => f.values[i] = patch(f.values[i]),
            Place::Scratch => f.scratch = patch(f.scratch),
            Place::Mem(o) => {
                for (k, &x) in bytes.iter().enumerate().take(width) {
                    if let Some(m) = self.mem.get_mut(o + k) {
                        *m = x;
                    }
                }
            }
            Place::Str { id, byte } => {
                if let Some(d) = self.strings.get_mut(id) {
                    for (k, &x) in bytes.iter().enumerate().take(width) {
                        let at = byte + k;
                        if let Some(u) = d.get_mut(at / 2) {
                            let mut ub = u.to_le_bytes();
                            ub[at % 2] = x;
                            *u = u16::from_le_bytes(ub);
                        }
                    }
                }
            }
        }
    }

    fn offset(p: Place, bytes: usize) -> Place {
        match p {
            Place::Mem(o) => Place::Mem(o + bytes),
            Place::Reg(r) if r + bytes / 4 < REGISTERS => Place::Reg(r + bytes / 4),
            other => other,
        }
    }

    fn get32(&mut self, host: &mut dyn Host, f: &mut Frame, i: usize) -> i32 {
        let p = self.operand(host, f, i);
        self.read(f, p, 4) as i32
    }

    fn put32(&mut self, host: &mut dyn Host, f: &mut Frame, i: usize, v: i32) {
        let p = self.operand(host, f, i);
        self.write(f, p, 4, v as u32);
    }

    fn push32(&mut self, host: &mut dyn Host, pc: usize, v: u32) {
        self.sp -= 4;
        self.check_stack(host, pc);
        let sp = self.sp;
        self.write_i32(sp, v as i32);
    }

    // ---- execution --------------------------------------------------------

    fn execute(&mut self, host: &mut dyn Host, f: &mut Frame, op: u8, ty: u8, next: usize) -> Result<Flow, Abort> {
        let n = f.n;
        match op {
            0x00 => {}
            0x0C..=0x0E => {
                let a = self.get32(host, f, 0) != 0;
                let r = match op {
                    0x0C => a && self.get32(host, f, 1) != 0,
                    0x0D => a || self.get32(host, f, 1) != 0,
                    _ => a ^ (self.get32(host, f, 1) != 0),
                };
                self.put32(host, f, 0, r as i32);
            }
            0x0F => {
                let a = self.get32(host, f, 0);
                self.put32(host, f, 0, (a == 0) as i32);
            }
            0x11 => {
                let lo = self.get32(host, f, 0);
                let hi = self.get32(host, f, 1);
                let v = if lo < hi { (self.rand() as i64 % (hi as i64 - lo as i64 + 1) + lo as i64) as i32 } else { lo };
                self.put32(host, f, 0, v);
            }
            0x12 => {
                let id = self.get32(host, f, 0) as u32;
                let argc = if n >= 3 { self.get32(host, f, 1) } else { -1 };
                self.run_script(host, id, argc);
                if n > 1 {
                    let r = self.read_i32(self.sp - 4).unwrap_or(0);
                    self.put32(host, f, n - 1, r);
                }
            }
            0x13 => {
                let id = self.get32(host, f, 0) as u32;
                let count = self.get32(host, f, 1).max(0) as usize;
                let args: Vec<i32> =
                    (0..count).map(|j| self.read_i32(self.sp + 4 * (count - 1 - j) as i32).unwrap_or(0)).collect();
                let r = host.call(self, id, &args);
                if n > 2 {
                    self.put32(host, f, 2, r);
                }
            }
            0x20 => {
                let v = if n > 0 { self.get32(host, f, 0) } else { 0 };
                return Ok(Flow::Return(v));
            }
            0x42 => {
                let k = self.get32(host, f, 0);
                self.sp += k * 4;
            }
            0x43 => {
                let v = self.get32(host, f, 0);
                self.sp -= 4;
                self.check_stack(host, f.pc);
                let native = if v == 0 {
                    0
                } else if (1..=0x60).contains(&(v as u32)) {
                    if v as usize >= self.mem.len() {
                        return Err(Abort::Code(0));
                    }
                    NATIVE_BASE + v as u32
                } else {
                    match self.address(host, f, v) {
                        Place::Mem(o) => NATIVE_BASE + o as u32,
                        _ => NATIVE_BASE,
                    }
                };
                let sp = self.sp;
                self.write_i32(sp, native as i32);
            }
            0x50 => return Ok(Flow::Jump(self.get32(host, f, 0))),
            0x51 | 0x52 => {
                let cond = f.regs[0] != 0;
                if cond == (op == 0x52) {
                    return Ok(Flow::Jump(self.get32(host, f, 0)));
                }
            }
            0x70..=0x74 => self.string_function(host, f, op)?,
            0x75..=0x7A => {
                let p = self.operand(host, f, 0);
                let x = f32::from_bits(self.read(f, p, 4));
                let y = match op {
                    0x75 => x.sin(),
                    0x76 => x.cos(),
                    0x77 => x.tan(),
                    0x78 => x.asin(),
                    0x79 => x.acos(),
                    _ => x.atan(),
                };
                self.write(f, p, 4, y.to_bits());
            }
            _ => match ty {
                1 | 2 | 5 => self.integer_op(host, f, op, ty)?,
                3 => self.float_op(host, f, op)?,
                8 => return self.string_op(host, f, op, next),
                _ => {}
            },
        }
        Ok(Flow::Next)
    }

    fn integer_op(&mut self, host: &mut dyn Host, f: &mut Frame, op: u8, ty: u8) -> Result<(), Abort> {
        let w = type_width(ty);
        let bits = 8 * w as u32;
        let signed = ty != 1;
        let a = self.operand(host, f, 0);
        let raw = |vm: &Vm, f: &Frame, p: Place| vm.read(f, p, w);
        // Value as i64 with the type's signedness.
        let val = |x: u32| -> i64 {
            if signed {
                ((x << (32 - bits)) as i32 >> (32 - bits)) as i64
            } else {
                x as i64
            }
        };
        let av = val(raw(self, f, a));
        let bv = if f.n > 1 {
            let p = self.operand(host, f, 1);
            val(raw(self, f, p))
        } else {
            0
        };
        let store = |vm: &mut Vm, f: &mut Frame, v: i64| vm.write(f, a, w, v as u32);
        let store32 = |vm: &mut Vm, f: &mut Frame, v: i64| vm.write(f, a, 4, v as u32);
        match op {
            0x01 => store(self, f, av + 1),
            0x02 => store(self, f, av - 1),
            0x03 => store(self, f, bv),
            0x04 => store(self, f, av.wrapping_add(bv)),
            0x05 => store(self, f, av.wrapping_sub(bv)),
            0x06 => store(self, f, av.wrapping_mul(bv)),
            0x07 | 0x08 => {
                if bv == 0 {
                    return Err(Abort::Code(2));
                }
                let r = if op == 0x07 {
                    av.wrapping_div(bv)
                } else if ty == 2 {
                    (av.wrapping_rem(bv) as i32).wrapping_abs() as i64 // the original's missing break
                } else {
                    av.wrapping_rem(bv)
                };
                store(self, f, r);
            }
            0x09 => store(self, f, if signed { av.abs() } else { av }),
            0x0A => store32(self, f, if signed { av.signum() } else { (av != 0) as i64 }),
            0x0B => store(self, f, -av),
            0x10 => {
                let r = if signed && av < 0 { -1 } else { (av as f64).sqrt() as i64 };
                store(self, f, r);
            }
            0x14..=0x19 => {
                let r = match op {
                    0x14 => av > bv,
                    0x15 => av >= bv,
                    0x16 => av < bv,
                    0x17 => av <= bv,
                    0x18 => av == bv,
                    _ => av != bv,
                };
                store32(self, f, r as i64);
            }
            0x21 => {
                // Element reference: (string id << 16) | index into operand 2.
                let mut id = av as i32;
                self.strings.make_unique(&mut id);
                self.write(f, a, 4, id as u32);
                let r = (id << 16) | (bv as i32 & 0xFFFF);
                self.put32(host, f, 2, r);
            }
            0x22 => store(self, f, !av),
            0x23 => store(self, f, av & bv),
            0x24 => store(self, f, av | bv),
            0x25 => store(self, f, av ^ bv),
            0x26 => store(self, f, av << (bv & 31)),
            0x27 => {
                let s = bv & 31;
                store(self, f, if signed { av >> s } else { (av as u64 >> s) as i64 })
            }
            0x30 => store32(self, f, av),
            0x31 => self.write(f, a, 4, (av as f32).to_bits()),
            0x32 => self.write(f, a, 1, av as u32),
            0x33 => self.write(f, a, 2, av as u32),
            0x40 => {
                self.sp -= 4;
                self.check_stack(host, f.pc);
                let sp = self.sp as usize;
                let v = raw(self, f, a);
                self.write(f, Place::Mem(sp), w, v);
            }
            0x41 => {
                if f.n > 0 {
                    let v = self.read(f, Place::Mem(self.sp as usize), w);
                    self.write(f, a, w, v);
                }
                self.sp += 4;
            }
            _ => {}
        }
        Ok(())
    }

    fn float_op(&mut self, host: &mut dyn Host, f: &mut Frame, op: u8) -> Result<(), Abort> {
        let a = self.operand(host, f, 0);
        let av = f32::from_bits(self.read(f, a, 4));
        let bv = if f.n > 1 {
            let p = self.operand(host, f, 1);
            f32::from_bits(self.read(f, p, 4))
        } else {
            0.0
        };
        let store = |vm: &mut Vm, f: &mut Frame, v: f32| vm.write(f, a, 4, v.to_bits());
        match op {
            0x01 => store(self, f, av + 1.0),
            0x02 => store(self, f, av - 1.0),
            0x03 => store(self, f, bv),
            0x04 => store(self, f, av + bv),
            0x05 => store(self, f, av - bv),
            0x06 => store(self, f, av * bv),
            0x07 => {
                if bv == 0.0 {
                    return Err(Abort::Code(2));
                }
                store(self, f, av / bv)
            }
            0x08 => store(self, f, 0.0),
            0x09 => store(self, f, av.abs()),
            0x0A => store(self, f, if av > 0.0 { 1.0 } else if av < 0.0 { -1.0 } else { 0.0 }),
            0x0B => store(self, f, -av),
            0x10 => store(self, f, if av < 0.0 { -1.0 } else { av.sqrt() }),
            0x14..=0x19 => {
                let r = match op {
                    0x14 => av > bv,
                    0x15 => av >= bv,
                    0x16 => av < bv,
                    0x17 => av <= bv,
                    0x18 => av == bv,
                    _ => av != bv,
                };
                self.write(f, a, 4, r as u32);
            }
            0x30 => self.write(f, a, 4, av as i32 as u32),
            0x32 => self.write(f, a, 1, av as i32 as u32),
            0x33 => self.write(f, a, 2, av as i32 as u32),
            0x40 => {
                self.sp -= 4;
                self.check_stack(host, f.pc);
                let sp = self.sp as usize;
                self.write(f, Place::Mem(sp), 4, av.to_bits());
            }
            0x41 => {
                if f.n > 0 {
                    let v = self.read(f, Place::Mem(self.sp as usize), 4);
                    self.write(f, a, 4, v);
                }
                self.sp += 4;
            }
            _ => {}
        }
        Ok(())
    }

    fn string_op(&mut self, host: &mut dyn Host, f: &mut Frame, op: u8, next: usize) -> Result<Flow, Abort> {
        let a = self.operand(host, f, 0);
        let mut aid = self.read(f, a, 4) as i32;
        match op {
            0x03 | 0x04 => {
                if op == 0x03 && f.kinds[1] == 1 {
                    return Ok(Flow::Next);
                }
                let bp = self.operand(host, f, 1);
                let bid = self.read(f, bp, 4) as i32;
                let src = self.strings.get(bid).map(<[u16]>::to_vec).unwrap_or_default();
                let data = if op == 0x03 {
                    src
                } else {
                    let mut d = self.strings.get(aid).map(<[u16]>::to_vec).unwrap_or_default();
                    d.extend(src);
                    d
                };
                self.strings.set(&mut aid, data);
                self.write(f, a, 4, aid as u32);
            }
            0x18 | 0x19 => {
                let bp = self.operand(host, f, 1);
                let bid = self.read(f, bp, 4) as i32;
                let eq = matches!((self.strings.get(aid), self.strings.get(bid)), (Some(x), Some(y)) if x == y);
                self.write(f, a, 4, (eq == (op == 0x18)) as u32);
            }
            0x21 => {
                let bp = self.operand(host, f, 1);
                let index = self.read(f, bp, 4) as i32;
                self.strings.make_unique(&mut aid);
                self.write(f, a, 4, ((aid << 16) | (index & 0xFFFF)) as u32);
            }
            0x40 => {
                self.push32(host, f.pc, aid as u32);
                self.strings.add_ref(aid);
            }
            0x41 => {
                let mut top = self.read_i32(self.sp).unwrap_or(0);
                self.strings.release(&mut top);
                let sp = self.sp;
                self.write_i32(sp, top);
                if f.n > 0 {
                    self.write(f, a, 4, top as u32);
                }
                self.sp += 4;
            }
            0x60 | 0x61 => {
                let count = if f.n >= 2 { self.get32(host, f, 1).max(0) as usize } else { 1 };
                for k in 0..count {
                    let p = Self::offset(a, 4 * k);
                    let mut id = self.read(f, p, 4) as i32;
                    if op == 0x60 {
                        if id == 0 {
                            id = self.strings.alloc();
                        } else {
                            self.strings.add_ref(id);
                        }
                    } else {
                        self.strings.release(&mut id);
                    }
                    self.write(f, p, 4, id as u32);
                }
            }
            0x63 => {
                let len = self.get32(host, f, 1).max(0) as usize;
                let mut bytes = Vec::with_capacity(len);
                let mut pc = next;
                let code = f.script.code.clone();
                for _ in 0..len.div_ceil(60) {
                    match crate::disasm::Instruction::decode(&code, pc) {
                        Ok(i) if i.opcode == 0x62 => {
                            for o in &i.operands {
                                bytes.extend(o.value.to_le_bytes());
                            }
                            pc = i.next();
                        }
                        _ => break,
                    }
                }
                bytes.truncate(len);
                self.strings.set(&mut aid, ansi_to_utf16(&bytes));
                self.write(f, a, 4, aid as u32);
                return Ok(Flow::Goto(pc));
            }
            _ => {}
        }
        Ok(Flow::Next)
    }

    fn string_function(&mut self, host: &mut dyn Host, f: &mut Frame, op: u8) -> Result<(), Abort> {
        let n = f.n;
        match op {
            0x70 => {
                let id = self.get32(host, f, 0);
                let len = self.strings.get(id).map_or(0, <[u16]>::len) as i32;
                if n > 1 {
                    self.put32(host, f, 1, len);
                }
            }
            0x74 => {
                let a = self.operand(host, f, 0);
                let mut id = self.read(f, a, 4) as i32;
                let len = self.get32(host, f, 1).max(0) as usize;
                let mut d = self.strings.get(id).map(<[u16]>::to_vec).unwrap_or_default();
                d.resize(len, 0);
                self.strings.set(&mut id, d);
                self.write(f, a, 4, id as u32);
                if n > 2 {
                    self.put32(host, f, 2, len as i32);
                }
            }
            0x71..=0x73 => {
                // substr / insert / delete: never used by the game data;
                // implemented from the decompiled code's description.
                let src_id = self.get32(host, f, 0);
                let src = self.strings.get(src_id).map(<[u16]>::to_vec).unwrap_or_default();
                match op {
                    0x71 => {
                        let dp = self.operand(host, f, 1);
                        let mut did = self.read(f, dp, 4) as i32;
                        let start = self.get32(host, f, 2).max(0) as usize;
                        let end = (self.get32(host, f, 3) as i64).min(src.len() as i64 - 1);
                        let part = if end >= start as i64 { src[start..=end as usize].to_vec() } else { Vec::new() };
                        let l = part.len() as i32;
                        self.strings.set(&mut did, part);
                        self.write(f, dp, 4, did as u32);
                        if n > 4 {
                            self.put32(host, f, 4, l);
                        }
                    }
                    0x72 => {
                        let dp = self.operand(host, f, 1);
                        let mut did = self.read(f, dp, 4) as i32;
                        let mut d = self.strings.get(did).map(<[u16]>::to_vec).unwrap_or_default();
                        let pos = (self.get32(host, f, 2).max(0) as usize).min(d.len());
                        d.splice(pos..pos, src.iter().copied());
                        self.strings.set(&mut did, d);
                        self.write(f, dp, 4, did as u32);
                        if n > 3 {
                            self.put32(host, f, 3, src.len() as i32);
                        }
                    }
                    _ => {
                        let ap = self.operand(host, f, 0);
                        let mut aid = src_id;
                        let start = (self.get32(host, f, 1).max(0) as usize).min(src.len());
                        let end = ((self.get32(host, f, 2) as i64 + 1).max(start as i64) as usize).min(src.len());
                        let mut d = src.clone();
                        d.drain(start..end);
                        self.strings.set(&mut aid, d);
                        self.write(f, ap, 4, aid as u32);
                        if n > 3 {
                            self.put32(host, f, 3, (end - start) as i32);
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

enum Flow {
    Next,
    Jump(i32),
    Goto(usize),
    Return(i32),
}

/// String literals are 8-bit ANSI text converted to UTF-16 by Windows
/// (code page 1252 on the English Windows the game targeted).
fn ansi_to_utf16(bytes: &[u8]) -> Vec<u16> {
    let s: String = cp1252_to_string(bytes);
    s.encode_utf16().collect()
}

fn cp1252_to_string(bytes: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    bytes.iter().map(|&b| if (0x80..0xA0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as char }).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn ins(op: u8, ty: u8, ops: &[(u8, i32)]) -> Vec<u8> {
        let mut v = vec![op, ty << 4 | ops.len() as u8];
        for &(k, val) in ops {
            v.push(k);
            v.extend(val.to_le_bytes());
        }
        v
    }

    fn script(parts: &[Vec<u8>], args: u32, frame: u32) -> Arc<Script> {
        Arc::new(Script { frame_size: frame, args_size: args, code: parts.concat(), debug: Vec::new(), source: String::new() })
    }

    #[derive(Default)]
    struct TestHost {
        scripts: HashMap<u32, Arc<Script>>,
        calls: Vec<(u32, Vec<i32>)>,
        warnings: Vec<Warning>,
        call_result: i32,
    }

    impl Host for TestHost {
        fn script(&mut self, id: u32) -> Option<Arc<Script>> {
            self.scripts.get(&id).cloned()
        }
        fn call(&mut self, _vm: &mut Vm, id: u32, args: &[i32]) -> i32 {
            self.calls.push((id, args.to_vec()));
            self.call_result
        }
        fn warn(&mut self, w: Warning) {
            self.warnings.push(w);
        }
    }

    const IMM: u8 = 1;
    const VAR: u8 = 2;
    const ADDR: u8 = 4;
    const ELEM: u8 = 5;

    /// The real Warcr125 onxAnimationStart:
    /// `if (anim!=_AnimID) return; wMusicFade(_AnimID);`
    fn on_animation_start() -> Arc<Script> {
        script(
            &[
                ins(0x03, 2, &[(VAR, 0), (VAR, 0x88)]),
                ins(0x19, 2, &[(VAR, 0), (VAR, -4)]),
                ins(0x51, 2, &[(IMM, 2)]),
                ins(0x20, 0, &[]),
                ins(0x40, 2, &[(VAR, 0x88)]),
                ins(0x13, 2, &[(IMM, 0xe3), (IMM, 1)]),
                ins(0x41, 2, &[]),
                ins(0x20, 0, &[]),
            ],
            4,
            4,
        )
    }

    #[test]
    fn real_event_handler_calls_engine_only_for_its_animation() {
        let mut host = TestHost::default();
        host.scripts.insert(0x6d78, on_animation_start());
        let mut vm = Vm::new(65536, 4000);
        vm.write_i32(0x88, 77); // _AnimID
        let sp = vm.sp();

        vm.call_event(&mut host, 0x6d78, &[5]);
        assert!(host.calls.is_empty());
        vm.call_event(&mut host, 0x6d78, &[77]);
        assert_eq!(host.calls, [(0xe3, vec![77])]);
        assert_eq!(vm.sp(), sp, "stack balanced");
        assert!(host.warnings.is_empty(), "{:?}", host.warnings);
    }

    #[test]
    fn nested_run_with_arguments_and_result() {
        let mut host = TestHost::default();
        // 0x10: return arg1 * arg2
        host.scripts.insert(
            0x10,
            script(&[ins(0x03, 2, &[(VAR, 0), (VAR, -4)]), ins(0x06, 2, &[(VAR, 0), (VAR, -8)]), ins(0x20, 2, &[(VAR, 0)])], 8, 8),
        );
        // 0x11: local = 0x10(6, 7) + 1; return local
        host.scripts.insert(
            0x11,
            script(
                &[
                    ins(0x40, 2, &[(IMM, 6)]),
                    ins(0x40, 2, &[(IMM, 7)]),
                    ins(0x12, 2, &[(IMM, 0x10), (IMM, 2), (VAR, -4)]),
                    ins(0x42, 2, &[(IMM, 2)]),
                    ins(0x01, 2, &[(VAR, -4)]),
                    ins(0x20, 2, &[(VAR, -4)]),
                ],
                0,
                4,
            ),
        );
        let mut vm = Vm::new(1000, 200);
        assert_eq!(vm.call_event(&mut host, 0x11, &[]), 43);
        assert!(host.warnings.is_empty(), "{:?}", host.warnings);
    }

    fn run(parts: &[Vec<u8>]) -> (i32, Vm, TestHost) {
        let mut host = TestHost::default();
        host.scripts.insert(1, script(parts, 0, 16));
        let mut vm = Vm::new(1000, 200);
        let r = vm.call_event(&mut host, 1, &[]);
        (r, vm, host)
    }

    #[test]
    fn typed_arithmetic_quirks() {
        // i32 mod is abs(a % b): -7 % 3 = -1 → 1.
        let (r, ..) = run(&[ins(0x03, 2, &[(VAR, 0), (IMM, -7)]), ins(0x08, 2, &[(VAR, 0), (IMM, 3)]), ins(0x20, 2, &[(VAR, 0)])]);
        assert_eq!(r, 1);
        // u8 wraps: 250 + 10 = 4 (only the low byte is stored).
        let (r, ..) = run(&[ins(0x03, 2, &[(VAR, 0), (IMM, 250)]), ins(0x04, 1, &[(VAR, 0), (IMM, 10)]), ins(0x20, 2, &[(VAR, 0)])]);
        assert_eq!(r, 4);
        // i16 immediates load 16 bits; -2 * 3 = -6 in the low half.
        let (r, ..) = run(&[ins(0x03, 5, &[(VAR, 0), (IMM, 0xFFFE)]), ins(0x06, 5, &[(VAR, 0), (IMM, 3)]), ins(0x30, 5, &[(VAR, 0)]), ins(0x20, 2, &[(VAR, 0)])]);
        assert_eq!(r, -6);
        // f32: 1.5 * 4.0 → to_i32 = 6.
        let (r, ..) = run(&[
            ins(0x03, 3, &[(VAR, 0), (IMM, 1.5f32.to_bits() as i32)]),
            ins(0x06, 3, &[(VAR, 0), (IMM, 4.0f32.to_bits() as i32)]),
            ins(0x30, 3, &[(VAR, 0)]),
            ins(0x20, 2, &[(VAR, 0)]),
        ]);
        assert_eq!(r, 6);
        // Comparisons overwrite operand 0 with 0/1 (here a float compare).
        let (r, ..) = run(&[ins(0x03, 3, &[(VAR, 0), (IMM, 2.0f32.to_bits() as i32)]), ins(0x14, 3, &[(VAR, 0), (IMM, 1.0f32.to_bits() as i32)]), ins(0x20, 2, &[(VAR, 0)])]);
        assert_eq!(r, 1);
    }

    #[test]
    fn division_by_zero_aborts_with_zero() {
        let (r, _, host) = run(&[ins(0x03, 2, &[(VAR, 0), (IMM, 5)]), ins(0x07, 2, &[(VAR, 0), (IMM, 0)]), ins(0x20, 2, &[(VAR, 0)])]);
        assert_eq!(r, 0);
        assert!(matches!(host.warnings[..], [Warning::Aborted { code: 2, .. }]));
    }

    #[test]
    fn jumps_loop_until_condition() {
        // r4 = 0; do { r4 += 3; r0 = (r4 < 10) } while (r0); return r4
        let (r, ..) = run(&[
            ins(0x03, 2, &[(VAR, 4), (IMM, 0)]),
            ins(0x04, 2, &[(VAR, 4), (IMM, 3)]),
            ins(0x03, 2, &[(VAR, 0), (VAR, 4)]),
            ins(0x16, 2, &[(VAR, 0), (IMM, 10)]),
            ins(0x52, 2, &[(IMM, -(12 + 12 + 12 + 7))]),
            ins(0x20, 2, &[(VAR, 4)]),
        ]);
        assert_eq!(r, 12);
    }

    #[test]
    fn string_literal_append_length_and_elements() {
        let lit = |text: &[u8]| {
            let mut v = ins(0x63, 8, &[(VAR, -4), (IMM, text.len() as i32)]);
            let mut padded = text.to_vec();
            padded.resize(text.len().div_ceil(4) * 4, 0);
            let ops: Vec<(u8, i32)> = padded.chunks(4).map(|c| (IMM, i32::from_le_bytes(c.try_into().unwrap()))).collect();
            v.extend(ins(0x62, 1, &ops));
            v
        };
        let (r, vm, host) = run(&[
            ins(0x60, 8, &[(VAR, -4)]),
            ins(0x60, 8, &[(VAR, -8)]),
            lit(b"Thr"),
            ins(0x63, 8, &[(VAR, -8), (IMM, 3)]),
            ins(0x62, 1, &[(IMM, i32::from_le_bytes(*b"all\0"))]),
            ins(0x04, 8, &[(VAR, -4), (VAR, -8)]), // "Thr" + "all"
            ins(0x70, 2, &[(VAR, -4), (VAR, -12)]),
            // element ref to index 1, then read it as i16 into -16
            ins(0x21, 2, &[(VAR, -4), (IMM, 1), (VAR, 4)]),
            ins(0x03, 5, &[(VAR, -16), (ELEM, 4)]),
            ins(0x03, 2, &[(VAR, 0), (VAR, -12)]),
            ins(0x06, 2, &[(VAR, 0), (IMM, 1000)]),
            ins(0x04, 2, &[(VAR, 0), (VAR, -16)]),
            ins(0x20, 2, &[(VAR, 0)]),
        ]);
        assert!(host.warnings.is_empty(), "{:?}", host.warnings);
        assert_eq!(r, 6 * 1000 + 'h' as i32);
        assert_eq!(vm.strings.live(), 2);
    }

    #[test]
    fn address_of_gives_native_pointer() {
        let mut host = TestHost::default();
        host.scripts.insert(1, script(&[ins(0x43, 2, &[(ADDR, 0x100)]), ins(0x13, 2, &[(IMM, 0x88cc), (IMM, 1)]), ins(0x41, 2, &[]), ins(0x20, 0, &[])], 0, 0));
        let mut vm = Vm::new(1000, 200);
        vm.call_event(&mut host, 1, &[]);
        let ptr = host.calls[0].1[0];
        assert_eq!(Vm::address_of_native(ptr), Some(0x100));
    }

    #[test]
    fn random_matches_msvc() {
        let mut vm = Vm::new(10, 10);
        // MSVC rand() with seed 1 starts 41, 18467, 6334.
        assert_eq!([vm.rand(), vm.rand(), vm.rand()], [41, 18467, 6334]);
    }
}
