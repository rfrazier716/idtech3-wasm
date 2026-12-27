//! QVM trap transcript recorder in the raw composition
//! (E5): the `vm_transcript.c` observer over the Rust
//! guest boundaries. Same line shapes, predicted-write
//! ranges from the canonical trap table, debug
//! unpredicted-write verification, reentrancy split, and
//! fault injection, so qvm-traps judges the raw artifact
//! with the same cases and negatives. Off unless
//! `harness_transcript` names a guest.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::transcript_table::{
    EXPORTS_CGAME, EXPORTS_GAME, EXPORTS_UI, TRAPS_CGAME, TRAPS_GAME, TRAPS_UI, TrapSig,
};

const EXC_LOCATE: u16 = 0x0001;
const EXC_UI_CDKEY: u16 = 0x0080;
const EXC_BOT_ALLOC: u16 = 0x0200;
const EXC_BOT_FREE: u16 = 0x0400;
const MAX_CLIENTS: i32 = 64;
/// sharedEntity_t guest size; r.svFlags offset.
const SHARED_ENTITY_SIZE: u32 = 516;
const SVFLAGS_OFFSET: u32 = 424;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VmKind {
    Game,
    Cgame,
    Ui,
}

impl VmKind {
    pub fn name(self) -> &'static str {
        match self {
            VmKind::Game => "qagame",
            VmKind::Cgame => "cgame",
            VmKind::Ui => "ui",
        }
    }
    fn traps(self) -> &'static [TrapSig] {
        match self {
            VmKind::Game => TRAPS_GAME,
            VmKind::Cgame => TRAPS_CGAME,
            VmKind::Ui => TRAPS_UI,
        }
    }
    fn export_arity(self, call: i32) -> usize {
        let arr = match self {
            VmKind::Game => EXPORTS_GAME,
            VmKind::Cgame => EXPORTS_CGAME,
            VmKind::Ui => EXPORTS_UI,
        };
        arr.iter()
            .find(|e| e.id == call)
            .map(|e| e.nargs)
            .unwrap_or(11)
    }
}

#[derive(Default)]
struct TrapFrame {
    trap_num: i32,
    sig: Option<&'static TrapSig>,
    args: Vec<i32>,
    ranges: Vec<(u32, u32)>,
    pre: Vec<u8>,
    debug_snap: Vec<u8>,
    pre_hash: u64,
    flushed_call: bool,
}

#[derive(Default)]
struct Rec {
    kind: Option<VmKind>,
    data_size: usize,
    shadow: Vec<u8>,
    has_shadow: bool,
    trap_stack: Vec<TrapFrame>,
    has_locate: bool,
    locate_ent_base: u32,
    locate_num_ents: u32,
    locate_ent_size: u32,
    locate_cli_base: u32,
    locate_cli_size: u32,
    enters: u64,
    traps: u64,
    trap_writes: u64,
    between_writes: u64,
    reentrant: u64,
    unpredicted: u64,
    last_guest: Vec<u8>,
}

#[derive(Default)]
pub struct Transcript {
    pub target: String,
    pub out_path: String,
    pub debug: bool,
    pub fault_trap: i32,
    pub vclock_step: i32,
    pub out: String,
    pub console: Vec<String>,
    opened: bool,
    closed: bool,
    recs: Vec<Rec>,
}

fn hash_mix(mut h: u64, x: u64) -> u64 {
    h ^= x;
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 31;
    h
}

fn hash_slice(mut h: u64, base: &[u8], start: u32, end: u32) -> u64 {
    h = hash_mix(h, (u64::from(start) << 32) | u64::from(end - start));
    let mut pos = start;
    while pos < end && pos & 7 != 0 {
        h = hash_mix(h, u64::from(base[pos as usize]) | (u64::from(pos) << 8));
        pos += 1;
    }
    while pos + 8 <= end {
        let w = u64::from_le_bytes(base[pos as usize..pos as usize + 8].try_into().unwrap());
        h = hash_mix(h, w);
        pos += 8;
    }
    while pos < end {
        h = hash_mix(h, u64::from(base[pos as usize]) | (u64::from(pos) << 8));
        pos += 1;
    }
    h
}

fn hash_full(base: &[u8]) -> u64 {
    hash_slice(0x9e3779b97f4a7c15, base, 0, base.len() as u32)
}

fn hash_excluding(base: &[u8], ranges: &[(u32, u32)]) -> u64 {
    let mut h = 0x9e3779b97f4a7c15u64;
    let mut cursor = 0u32;
    for &(start, end) in ranges {
        if start > cursor {
            h = hash_slice(h, base, cursor, start);
        }
        if end > cursor {
            cursor = end;
        }
    }
    if (cursor as usize) < base.len() {
        h = hash_slice(h, base, cursor, base.len() as u32);
    }
    h
}

fn hex(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Changed spans in [start,end), C coalescing rule.
fn diff_spans(cur: &[u8], prev: &[u8], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut pos = start;
    while pos < end {
        while pos < end && cur[pos] == prev[pos] {
            pos += 1;
        }
        if pos >= end {
            break;
        }
        let span_start = pos;
        while pos < end && cur[pos] != prev[pos] {
            pos += 1;
        }
        while pos + 2 < end
            && cur[pos] == prev[pos]
            && (cur[pos + 1] != prev[pos + 1] || cur[pos + 2] != prev[pos + 2])
        {
            pos += 1;
            while pos < end && cur[pos] != prev[pos] {
                pos += 1;
            }
        }
        spans.push((span_start, pos));
    }
    spans
}

impl Transcript {
    pub fn configure(&mut self, target: &str, out: &str, debug: bool, fault_trap: i32) {
        if self.opened || self.closed {
            return;
        }
        self.target = String::from(target);
        self.out_path = if out.is_empty() {
            String::from("/transcript.jsonl")
        } else {
            String::from(out)
        };
        self.debug = debug;
        self.fault_trap = fault_trap;
    }

    pub fn active(&self) -> bool {
        !self.target.is_empty() && !self.closed
    }

    fn should_record(&self, kind: VmKind) -> bool {
        match self.target.as_str() {
            "all" => true,
            "game" | "qagame" => kind == VmKind::Game,
            "cgame" => kind == VmKind::Cgame,
            "ui" => kind == VmKind::Ui,
            _ => false,
        }
    }

    fn ensure_open(&mut self) {
        if self.opened || self.closed {
            return;
        }
        self.opened = true;
        self.out.push_str(&format!(
            "{{\"t\":\"meta\",\"vm\":\"{}\",\"debug\":{},\"vclock\":{},\"faultTrap\":{}}}\n",
            self.target,
            i32::from(self.debug),
            self.vclock_step,
            self.fault_trap
        ));
    }

    fn rec_mut(&mut self, kind: VmKind) -> Option<&mut Rec> {
        self.recs.iter_mut().find(|r| r.kind == Some(kind))
    }

    pub fn on_load(
        &mut self,
        kind: VmKind,
        guest: &[u8],
        restart: bool,
        code_len: i32,
        stack: i32,
    ) {
        if !self.should_record(kind) || self.closed {
            return;
        }
        self.ensure_open();
        if self.rec_mut(kind).is_none() {
            self.recs.push(Rec {
                kind: Some(kind),
                ..Rec::default()
            });
        }
        let rec = self.rec_mut(kind).unwrap();
        rec.data_size = guest.len();
        rec.shadow = guest.to_vec();
        rec.has_shadow = true;
        rec.trap_stack.clear();
        rec.has_locate = false;
        rec.last_guest = guest.to_vec();
        self.out.push_str(&format!(
            "{{\"t\":\"load\",\"vm\":\"{}\",\"restart\":{},\"dataSize\":{},\"codeLen\":{code_len},\"stack\":{stack},\"memHash\":\"{:016x}\"}}\n",
            kind.name(),
            i32::from(restart),
            guest.len(),
            hash_full(guest)
        ));
    }

    pub fn on_free(&mut self, kind: VmKind) {
        if self.rec_mut(kind).is_none() {
            return;
        }
        if self.opened && !self.closed {
            self.out
                .push_str(&format!("{{\"t\":\"free\",\"vm\":\"{}\"}}\n", kind.name()));
        }
        self.recs.retain(|r| r.kind != Some(kind));
    }

    fn verify_unpredicted(&mut self, kind: VmKind, guest: &[u8], td: usize) {
        if !self.debug {
            return;
        }
        let (ranges, snap, pre_hash, trap_num, sig_name) = {
            let Some(rec) = self.rec_mut(kind) else {
                return;
            };
            let Some(f) = rec.trap_stack.get(td) else {
                return;
            };
            if f.debug_snap.is_empty() {
                return;
            }
            (
                f.ranges.clone(),
                f.debug_snap.clone(),
                f.pre_hash,
                f.trap_num,
                f.sig.map(|s| s.name).unwrap_or("UNKNOWN"),
            )
        };
        let post_hash = hash_excluding(guest, &ranges);
        if post_hash == pre_hash {
            return;
        }
        let mut cursor = 0usize;
        for i in 0..=ranges.len() {
            let seg_start = cursor;
            let seg_end = if i < ranges.len() {
                ranges[i].0 as usize
            } else {
                guest.len()
            };
            let mut pos = seg_start;
            while pos < seg_end {
                while pos < seg_end && guest[pos] == snap[pos] {
                    pos += 1;
                }
                if pos >= seg_end {
                    break;
                }
                let span_start = pos;
                while pos < seg_end && guest[pos] != snap[pos] {
                    pos += 1;
                }
                if let Some(rec) = self.rec_mut(kind) {
                    rec.unpredicted += 1;
                }
                self.console.push(format!(
                    "HARNESS_TRANSCRIPT_UNPREDICTED vm={} trap={trap_num}({sig_name}) d={td} off=0x{span_start:x} len={} pre={pre_hash:016x} post={post_hash:016x}",
                    kind.name(),
                    pos - span_start
                ));
                self.out.push_str(&format!(
                    "{{\"t\":\"unpredicted\",\"d\":{td},\"id\":{trap_num},\"name\":\"{sig_name}\",\"off\":{span_start},\"len\":{}}}\n",
                    pos - span_start
                ));
            }
            if i < ranges.len() {
                cursor = ranges[i].1 as usize;
            }
        }
    }

    fn predicted_diffs(guest: &[u8], f: &TrapFrame) -> Option<String> {
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut off = 0usize;
        for &(start, end) in &f.ranges {
            let n = (end - start) as usize;
            let cur = &guest[start as usize..end as usize];
            let prev = &f.pre[off..off + n];
            for (s, e) in diff_spans(cur, prev, 0, n) {
                spans.push((start as usize + s, start as usize + e));
            }
            off += n;
        }
        if spans.is_empty() {
            return None;
        }
        let mut s = String::from(",\"w\":[");
        for (i, (start, end)) in spans.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!("[{start},\"{}\"]", hex(&guest[*start..*end])));
        }
        s.push(']');
        Some(s)
    }

    fn span_count(guest: &[u8], f: &TrapFrame) -> u64 {
        let mut count = 0u64;
        let mut off = 0usize;
        for &(start, end) in &f.ranges {
            let n = (end - start) as usize;
            count += diff_spans(
                &guest[start as usize..end as usize],
                &f.pre[off..off + n],
                0,
                n,
            )
            .len() as u64;
            off += n;
        }
        count
    }

    pub fn before_call(
        &mut self,
        kind: VmKind,
        call: i32,
        args: &[i32],
        depth: usize,
        guest: &[u8],
    ) {
        if !self.opened || self.closed || self.rec_mut(kind).is_none() {
            return;
        }
        if depth == 0 {
            if let Some(rec) = self.rec_mut(kind) {
                rec.trap_stack.clear();
            }
        }
        let trap_depth = self.rec_mut(kind).map(|r| r.trap_stack.len()).unwrap_or(0);
        if trap_depth > 0 {
            let td = trap_depth - 1;
            self.verify_unpredicted(kind, guest, td);
            let flushed = self
                .rec_mut(kind)
                .and_then(|r| r.trap_stack.get(td))
                .map(|f| f.flushed_call)
                .unwrap_or(true);
            if !flushed {
                let (trap_num, fargs, diffs, spans) = {
                    let rec = self.rec_mut(kind).unwrap();
                    let f = &rec.trap_stack[td];
                    (
                        f.trap_num,
                        f.args.clone(),
                        Self::predicted_diffs(guest, f),
                        Self::span_count(guest, f),
                    )
                };
                let mut line =
                    format!("{{\"t\":\"trap_call\",\"d\":{td},\"id\":{trap_num},\"args\":[");
                for (i, a) in fargs.iter().enumerate() {
                    if i > 0 {
                        line.push(',');
                    }
                    line.push_str(&format!("{a}"));
                }
                line.push(']');
                if let Some(d) = diffs {
                    line.push_str(&d);
                }
                line.push_str("}\n");
                self.out.push_str(&line);
                let rec = self.rec_mut(kind).unwrap();
                rec.trap_stack[td].flushed_call = true;
                rec.reentrant += 1;
                rec.trap_writes += spans;
            }
        } else {
            let (shadow, has_shadow) = {
                let rec = self.rec_mut(kind).unwrap();
                (rec.shadow.clone(), rec.has_shadow)
            };
            // The top 64 bytes are the vmMain argument frame
            // (header plus 12 words) the activation writes before this
            // hook. C VM_Call writes those args inside the
            // compiled call, after its transcript hook, so
            // they are not between-call host writes.
            let between_end = guest.len().saturating_sub(64);
            if has_shadow
                && shadow.len() == guest.len()
                && guest[..between_end] != shadow[..between_end]
            {
                let spans = diff_spans(guest, &shadow, 0, between_end);
                let mut line = String::from("{\"t\":\"host_write\",\"w\":[");
                for (i, (s, e)) in spans.iter().enumerate() {
                    if i > 0 {
                        line.push(',');
                    }
                    line.push_str(&format!("[{s},\"{}\"]", hex(&guest[*s..*e])));
                }
                line.push_str("]}\n");
                self.out.push_str(&line);
                let rec = self.rec_mut(kind).unwrap();
                rec.between_writes += spans.len() as u64;
                if self.debug {
                    // Between-call writes must lie in locate regions.
                    let mut pos = 0usize;
                    while pos < between_end {
                        while pos < between_end && guest[pos] == shadow[pos] {
                            pos += 1;
                        }
                        if pos >= between_end {
                            break;
                        }
                        let s = pos;
                        while pos < between_end && guest[pos] != shadow[pos] {
                            pos += 1;
                        }
                        let inside = {
                            let rec = self.rec_mut(kind).unwrap();
                            in_locate(rec, s as u32, pos as u32)
                        };
                        if !inside {
                            if let Some(rec) = self.rec_mut(kind) {
                                rec.unpredicted += 1;
                            }
                            self.console.push(format!(
                                "HARNESS_TRANSCRIPT_UNPREDICTED vm={} between_calls off=0x{s:x} len={}",
                                kind.name(),
                                pos - s
                            ));
                            self.out.push_str(&format!(
                                "{{\"t\":\"unpredicted\",\"d\":0,\"id\":-1,\"name\":\"BETWEEN_CALLS\",\"off\":{s},\"len\":{}}}\n",
                                pos - s
                            ));
                        }
                    }
                }
            }
        }
        if let Some(rec) = self.rec_mut(kind) {
            rec.enters += 1;
            rec.last_guest = guest.to_vec();
        }
        let arity = kind.export_arity(call).min(args.len());
        let mut line = format!("{{\"t\":\"enter\",\"d\":{depth},\"call\":{call},\"args\":[");
        for (i, a) in args[..arity].iter().enumerate() {
            if i > 0 {
                line.push(',');
            }
            line.push_str(&format!("{a}"));
        }
        line.push_str("]}\n");
        self.out.push_str(&line);
    }

    pub fn after_call(&mut self, kind: VmKind, value: i32, depth: usize, guest: &[u8]) {
        if !self.opened || self.closed || self.rec_mut(kind).is_none() {
            return;
        }
        self.out.push_str(&format!(
            "{{\"t\":\"ret\",\"d\":{depth},\"val\":{value}}}\n"
        ));
        let debug = self.debug;
        let rec = self.rec_mut(kind).unwrap();
        rec.last_guest = guest.to_vec();
        if let Some(f) = rec.trap_stack.last_mut() {
            save_pre(f, guest);
            if debug {
                f.debug_snap = guest.to_vec();
                f.pre_hash = hash_excluding(guest, &f.ranges);
            }
        } else {
            rec.shadow = guest.to_vec();
            rec.has_shadow = true;
        }
    }

    pub fn before_trap(&mut self, kind: VmKind, trap_num: i32, args: &[i32; 16], guest: &[u8]) {
        if !self.opened || self.closed || self.rec_mut(kind).is_none() {
            return;
        }
        let sig = kind.traps().iter().find(|s| s.id == trap_num);
        let nargs = sig.map(|s| s.nargs).unwrap_or(0);
        let mask = guest.len().saturating_sub(1) as u32;
        let debug = self.debug;
        let fault_trap = self.fault_trap;
        let rec = self.rec_mut(kind).unwrap();
        if let Some(sig) = sig {
            if sig.exc & EXC_LOCATE != 0 {
                rec.has_locate = true;
                rec.locate_ent_base = (args[1] as u32) & mask;
                rec.locate_num_ents = args[2] as u32;
                rec.locate_ent_size = args[3] as u32;
                rec.locate_cli_base = (args[4] as u32) & mask;
                rec.locate_cli_size = args[5] as u32;
            }
        }
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        if let Some(sig) = sig {
            if !(fault_trap >= 0 && trap_num == fault_trap) {
                for &(arg_index, size_kind, size_arg, bytes, _) in sig.writes {
                    let raw = args[arg_index];
                    if raw == 0 {
                        continue;
                    }
                    let mut len = match size_kind {
                        1 | 4 => bytes,
                        2 => args[size_arg],
                        3 => args[size_arg].wrapping_mul(bytes),
                        _ => 0,
                    };
                    if sig.exc & EXC_UI_CDKEY != 0 && len < 17 {
                        len = 17;
                    }
                    add_range(&mut ranges, mask, guest.len(), raw as u32, len);
                }
                if sig.exc & EXC_BOT_FREE != 0
                    && rec.has_locate
                    && rec.locate_ent_size >= SHARED_ENTITY_SIZE
                {
                    let cli = args[1];
                    if (0..MAX_CLIENTS).contains(&cli) {
                        let off =
                            rec.locate_ent_base + cli as u32 * rec.locate_ent_size + SVFLAGS_OFFSET;
                        add_range(&mut ranges, mask, guest.len(), off, 4);
                    }
                }
                if sig.exc & EXC_BOT_ALLOC != 0
                    && rec.has_locate
                    && rec.locate_ent_size >= SHARED_ENTITY_SIZE
                {
                    let span = MAX_CLIENTS as u32 * rec.locate_ent_size;
                    add_range(
                        &mut ranges,
                        mask,
                        guest.len(),
                        rec.locate_ent_base,
                        span as i32,
                    );
                }
            }
        }
        normalize(&mut ranges);
        let mut frame = TrapFrame {
            trap_num,
            sig,
            args: args[1..1 + nargs.min(15)].to_vec(),
            ranges,
            ..TrapFrame::default()
        };
        save_pre(&mut frame, guest);
        if debug {
            frame.debug_snap = guest.to_vec();
            frame.pre_hash = hash_excluding(guest, &frame.ranges);
        }
        rec.trap_stack.push(frame);
    }

    pub fn after_trap(&mut self, kind: VmKind, value: i32, guest: &[u8]) {
        if !self.opened || self.closed {
            return;
        }
        let Some(rec) = self.rec_mut(kind) else {
            return;
        };
        if rec.trap_stack.is_empty() {
            return;
        }
        rec.traps += 1;
        let td = rec.trap_stack.len() - 1;
        // Bot-alloc debug tightening.
        if self.debug {
            let fault_trap = self.fault_trap;
            let tighten = {
                let rec = self.rec_mut(kind).unwrap();
                let f = &rec.trap_stack[td];
                f.sig.map(|s| s.exc & EXC_BOT_ALLOC != 0).unwrap_or(false)
                    && rec.has_locate
                    && !f.debug_snap.is_empty()
                    && !(fault_trap >= 0 && f.trap_num == fault_trap)
            };
            if tighten {
                let (snap, ent_base, ent_size) = {
                    let rec = self.rec_mut(kind).unwrap();
                    (
                        rec.trap_stack[td].debug_snap.clone(),
                        rec.locate_ent_base,
                        rec.locate_ent_size,
                    )
                };
                let mask = guest.len().saturating_sub(1) as u32;
                let mut exact: Vec<(u32, u32)> = Vec::new();
                if (0..MAX_CLIENTS).contains(&value) {
                    let addr = (ent_base + value as u32 * ent_size) & mask;
                    if (addr as usize) + 4 <= guest.len() {
                        exact.push((addr, addr + 4));
                    }
                }
                let rec = self.rec_mut(kind).unwrap();
                let f = &mut rec.trap_stack[td];
                f.pre_hash = hash_excluding(&snap, &exact);
                f.ranges = exact;
                if f.ranges.is_empty() {
                    f.pre.clear();
                } else {
                    save_pre(f, &snap);
                }
            }
        }
        self.verify_unpredicted(kind, guest, td);
        let (trap_num, fargs, flushed, diffs, spans) = {
            let rec = self.rec_mut(kind).unwrap();
            let f = &rec.trap_stack[td];
            (
                f.trap_num,
                f.args.clone(),
                f.flushed_call,
                Self::predicted_diffs(guest, f),
                Self::span_count(guest, f),
            )
        };
        let mut line = if flushed {
            format!("{{\"t\":\"trap_ret\",\"d\":{td},\"id\":{trap_num},\"ret\":{value}")
        } else {
            let mut s = format!("{{\"t\":\"trap\",\"d\":{td},\"id\":{trap_num},\"args\":[");
            for (i, a) in fargs.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&format!("{a}"));
            }
            s.push_str(&format!("],\"ret\":{value}"));
            s
        };
        if let Some(d) = diffs {
            line.push_str(&d);
        }
        line.push_str("}\n");
        self.out.push_str(&line);
        let rec = self.rec_mut(kind).unwrap();
        rec.trap_stack.pop();
        rec.trap_writes += spans;
    }

    pub fn flush(&mut self) {
        let (mut enters, mut traps, mut tw, mut bw, mut reent, mut unpred) =
            (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
        let mut final_hash = 0u64;
        for rec in &self.recs {
            enters += rec.enters;
            traps += rec.traps;
            tw += rec.trap_writes;
            bw += rec.between_writes;
            reent += rec.reentrant;
            unpred += rec.unpredicted;
            if !rec.last_guest.is_empty() {
                final_hash = hash_full(&rec.last_guest);
            }
        }
        if self.opened && !self.closed {
            self.out.push_str(&format!(
                "{{\"t\":\"summary\",\"vm\":\"{}\",\"enters\":{enters},\"traps\":{traps},\"trapWrites\":{tw},\"betweenWrites\":{bw},\"reentrant\":{reent},\"unpredicted\":{unpred},\"memHash\":\"{final_hash:016x}\"}}\n",
                self.target
            ));
            self.closed = true;
        }
        self.console.push(format!(
            "HARNESS_TRANSCRIPT_DONE vm={} enters={enters} traps={traps} trap_writes={tw} between_writes={bw} reentrant={reent} unpredicted={unpred} memHash={final_hash:016x} path={}",
            self.target, self.out_path
        ));
    }
}

fn in_locate(rec: &Rec, start: u32, end: u32) -> bool {
    if !rec.has_locate {
        return false;
    }
    if rec.locate_ent_base != 0 && rec.locate_ent_size > 0 {
        let n = rec.locate_num_ents.max(MAX_CLIENTS as u32);
        let ent_end = rec.locate_ent_base + n * rec.locate_ent_size;
        if start >= rec.locate_ent_base && end <= ent_end {
            return true;
        }
    }
    if rec.locate_cli_base != 0 && rec.locate_cli_size > 0 {
        let cli_end = rec.locate_cli_base + MAX_CLIENTS as u32 * rec.locate_cli_size;
        if start >= rec.locate_cli_base && end <= cli_end {
            return true;
        }
    }
    false
}

fn add_range(ranges: &mut Vec<(u32, u32)>, mask: u32, data_size: usize, raw: u32, len: i32) {
    if raw == 0 || len <= 0 || ranges.len() >= 16 {
        return;
    }
    let addr = raw & mask;
    let end = if len as u32 > data_size as u32 - addr {
        data_size as u32
    } else {
        addr + len as u32
    };
    if end > addr {
        ranges.push((addr, end));
    }
}

fn normalize(ranges: &mut Vec<(u32, u32)>) {
    ranges.sort();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &(start, end) in ranges.iter() {
        if let Some(last) = out.last_mut() {
            if start <= last.1 {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        out.push((start, end));
    }
    *ranges = out;
}

fn save_pre(f: &mut TrapFrame, guest: &[u8]) {
    f.pre.clear();
    for &(start, end) in &f.ranges {
        f.pre
            .extend_from_slice(&guest[start as usize..end as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trap_write_span_and_summary() {
        let mut t = Transcript::default();
        t.configure("ui", "/transcript-ui.jsonl", true, -1);
        let mut guest = alloc::vec![0u8; 4096];
        t.on_load(VmKind::Ui, &guest, false, 10, 100);
        t.before_call(VmKind::Ui, 2, &[0], 0, &guest);
        // UI_GETGLCONFIG is 43 in record.py negative; find
        // a trap with an out_buf write instead: use the
        // table's first ui write trap.
        let sig = TRAPS_UI.iter().find(|s| !s.writes.is_empty()).unwrap();
        let mut args = [0i32; 16];
        args[0] = sig.id;
        args[sig.writes[0].0] = 128;
        if sig.writes[0].2 > 0 {
            args[sig.writes[0].2] = 16;
        }
        t.before_trap(VmKind::Ui, sig.id, &args, &guest);
        guest[128] = 7;
        t.after_trap(VmKind::Ui, 0, &guest);
        t.after_call(VmKind::Ui, 0, 0, &guest);
        t.flush();
        assert!(t.out.contains("\"t\":\"trap\""), "{}", t.out);
        assert!(t.out.contains("[128,\"07\"]"), "{}", t.out);
        assert!(t.out.contains("\"unpredicted\":0"), "{}", t.out);
    }

    #[test]
    fn fault_trap_reports_unpredicted() {
        let sig = TRAPS_UI.iter().find(|s| !s.writes.is_empty()).unwrap();
        let mut t = Transcript::default();
        t.configure("ui", "/t.jsonl", true, sig.id);
        let mut guest = alloc::vec![0u8; 4096];
        t.on_load(VmKind::Ui, &guest, false, 10, 100);
        t.before_call(VmKind::Ui, 2, &[0], 0, &guest);
        let mut args = [0i32; 16];
        args[0] = sig.id;
        args[sig.writes[0].0] = 128;
        if sig.writes[0].2 > 0 {
            args[sig.writes[0].2] = 16;
        }
        t.before_trap(VmKind::Ui, sig.id, &args, &guest);
        guest[128] = 9;
        t.after_trap(VmKind::Ui, 0, &guest);
        assert!(t.out.contains("\"t\":\"unpredicted\""), "{}", t.out);
        assert!(
            t.console.iter().any(|l| l.contains("UNPREDICTED")),
            "{:?}",
            t.console
        );
    }
}
