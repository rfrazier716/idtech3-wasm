//! Mixed-lib trap dispatch (M3): per-slot C/Rust routing over one
//! [`BotLibInstance`] beside the C botlib singleton.
//!
//! The guest cannot tell which implementation serves a bot: it
//! holds small integer handles and passes them back. Dispatch
//! therefore owns the handle space. Every handle the guest sees
//! (character, chat, goal, move, weapon) is a dispatch-issued id
//! mapped to `(owner, implementation handle)`; a trap carrying a
//! handle routes to its owner, a trap carrying a client number
//! (the EA range) routes by the slot assignment, and world-global
//! traps (setup, shutdown, libvars, start frame, load map, update
//! entity, level items, AAS world queries) fan out to both
//! implementations so each maintains a complete world projection.
//!
//! Slot attribution during bot setup: `BotAISetupClient`
//! (`ai_main.c:1179`) loads the character before allocating the
//! goal state with the client number, so character loads fan out
//! to both implementations and the pending character handle binds
//! to the slot when `BOTLIB_AI_ALLOC_GOAL_STATE` names the
//! client. The remaining setup allocations (weapon, chat, move)
//! happen inside the same synchronous setup sequence, so the
//! current setup client attributes them. Characteristic reads
//! before binding answer from the Rust copy (both copies parse
//! the same file); after binding they route to the owner.
//!
//! Coverage is explicit, never a silent fallback: a trap this
//! layer does not implement for a Rust slot returns
//! [`DispatchError::Uncovered`] with the trap number, and the
//! caller fails the match/build loudly. [`trap_coverage`]
//! classifies every `BOTLIB_*` trap; the only uncovered family
//! is the `PC_*` script parser, which is shared infrastructure
//! with its own flip (`IDT3_RUST_PC`) and routes to C in both
//! modes. Per-trap served counts are kept in [`DispatchStats`]
//! so a mixed match proves Rust slots were actually served by
//! Rust, trap by trap.

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::Vec3;
use crate::goal::Goal;
use crate::instance::{AltRouteGoal, BotHost, BotLibInstance, EntityInfo, EntityState};
use crate::move_ai::InitMove;
use crate::movement::PredictParams;

/// What one trap answered: the trap value plus client commands
/// the host must run as nested game calls, in order (the C
/// adapter's capture shape).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DispatchAnswer {
    pub value: i32,
    pub client_commands: Vec<(i32, String)>,
}

/// A trap dispatch could not serve. Never a fallback: the caller
/// surfaces this as a match/build failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchError {
    /// Trap number outside the botlib range or unimplemented.
    Uncovered { trap: i32 },
    /// Handle the guest passed was never issued (or was freed).
    BadHandle { trap: i32, handle: i32 },
}

/// How a trap is routed. See [`trap_coverage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// World-global: fanned out to both implementations.
    World,
    /// Per-slot: routed by handle owner or client assignment.
    PerSlot,
    /// Character load: fanned out, bound at goal allocation.
    Character,
    /// PC script parser: shared infrastructure, C in both modes
    /// (its own `IDT3_RUST_PC` flip).
    PcParser,
    /// Not a botlib trap dispatch serves.
    Uncovered,
}

/// Classify a `BOTLIB_*` trap number (`vm_trap_table.h`).
pub fn trap_coverage(trap: i32) -> Coverage {
    match trap {
        // Setup/shutdown/libvars/start frame/load map/update
        // entity/test, AAS world queries, level items, alt
        // routes, goal-name/camp/map-location/level-item lookups
        // over shared level state.
        200..=203
        | 205..=208
        | 300..=318
        | 517..=521
        | 532
        | 537
        | 539
        | 541
        | 542
        | 564
        | 567
        | 568
        | 572
        | 575..=577 => Coverage::World,
        204 | 578..=581 => Coverage::PcParser,
        500 => Coverage::Character,
        400..=423
        | 501..=516
        | 522..=531
        | 533..=536
        | 538
        | 540
        | 543..=563
        | 565
        | 566
        | 569..=571
        | 573
        | 574 => Coverage::PerSlot,
        _ => Coverage::Uncovered,
    }
}

/// Served-trap counts, for mixed-match evidence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DispatchStats {
    /// Traps served by the Rust instance for Rust slots.
    pub rust_served: u64,
    /// Traps served by C for C slots.
    pub c_served: u64,
    /// World-global traps fanned out to both.
    pub world_fanout: u64,
    /// PC parser traps routed to C.
    pub pc_served: u64,
    /// Character loads fanned out.
    pub character_loads: u64,
}

/// The C side of dispatch: one trap call into the C adapter,
/// with guest memory already shared. Implemented by the binder
/// and the match runner over `idt3_c_bot_trap`.
pub trait CBackend {
    /// Serve one trap in C. `args[0]` is the trap number,
    /// `args[1..]` its words, exactly as the guest issued them
    /// (dispatch rewrites handle words before calling).
    fn trap(&mut self, args: &[i32; 16], guest: &mut [u8]) -> DispatchAnswer;
    /// `idt3_c_bot_setup`.
    fn setup(&mut self) -> DispatchAnswer;
    /// `idt3_c_bot_shutdown`.
    fn shutdown(&mut self) -> DispatchAnswer;
    /// `idt3_c_bot_load_map`.
    fn load_map(&mut self, name: &str) -> DispatchAnswer;
    /// `idt3_c_bot_spoil_goal` with a C goal handle.
    fn spoil_goal(&mut self, handle: i32);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    C,
    Rust,
}

#[derive(Clone, Copy)]
struct HandleEntry {
    owner: Owner,
    /// Implementation handle (C or Rust, per owner). For an
    /// unbound character, the Rust handle; `c_handle` holds C's.
    handle: i32,
    c_handle: i32,
    bound: bool,
}

/// One handle table (character/chat/goal/move/weapon). Guest
/// handles are `index + 1`; 0 is failure, as in C.
#[derive(Default)]
struct HandleTable {
    entries: Vec<Option<HandleEntry>>,
}

impl HandleTable {
    fn issue(&mut self, entry: HandleEntry) -> i32 {
        for (index, slot) in self.entries.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(entry);
                return index as i32 + 1;
            }
        }
        self.entries.push(Some(entry));
        self.entries.len() as i32
    }

    fn get(&self, guest_handle: i32) -> Option<HandleEntry> {
        if guest_handle <= 0 {
            return None;
        }
        self.entries
            .get(guest_handle as usize - 1)
            .copied()
            .flatten()
    }

    fn bind(&mut self, guest_handle: i32, owner: Owner) {
        if guest_handle <= 0 {
            return;
        }
        if let Some(Some(entry)) = self.entries.get_mut(guest_handle as usize - 1) {
            entry.owner = owner;
            entry.bound = true;
            if owner == Owner::C {
                entry.handle = entry.c_handle;
            }
        }
    }

    fn free(&mut self, guest_handle: i32) -> Option<HandleEntry> {
        if guest_handle <= 0 {
            return None;
        }
        self.entries
            .get_mut(guest_handle as usize - 1)
            .and_then(|slot| slot.take())
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Guest memory access with QVM masking: word `x` addresses
/// `guest[x & mask]`, and 0 is null (`VMA` in `sv_bot_rust.c`).
struct Guest<'a> {
    data: &'a mut [u8],
    mask: usize,
}

impl Guest<'_> {
    fn offset(&self, word: i32) -> Option<usize> {
        if word == 0 {
            None
        } else {
            Some(word as u32 as usize & self.mask)
        }
    }

    fn read_i32(&self, at: usize) -> i32 {
        let mut bytes = [0u8; 4];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = self.data.get(at + i).copied().unwrap_or(0);
        }
        i32::from_le_bytes(bytes)
    }

    fn read_f32(&self, at: usize) -> f32 {
        f32::from_bits(self.read_i32(at) as u32)
    }

    fn write_i32(&mut self, at: usize, value: i32) {
        for (i, byte) in value.to_le_bytes().iter().enumerate() {
            if let Some(slot) = self.data.get_mut(at + i) {
                *slot = *byte;
            }
        }
    }

    fn write_f32(&mut self, at: usize, value: f32) {
        self.write_i32(at, value.to_bits() as i32);
    }

    fn write_u16(&mut self, at: usize, value: u16) {
        for (i, byte) in value.to_le_bytes().iter().enumerate() {
            if let Some(slot) = self.data.get_mut(at + i) {
                *slot = *byte;
            }
        }
    }

    fn vec3(&self, word: i32) -> Vec3 {
        match self.offset(word) {
            Some(at) => [
                self.read_f32(at),
                self.read_f32(at + 4),
                self.read_f32(at + 8),
            ],
            None => [0.0; 3],
        }
    }

    fn write_vec3(&mut self, word: i32, value: Vec3) {
        if let Some(at) = self.offset(word) {
            for (axis, component) in value.iter().enumerate() {
                self.write_f32(at + axis * 4, *component);
            }
        }
    }

    fn string(&self, word: i32) -> Option<String> {
        let at = self.offset(word)?;
        let mut bytes = Vec::new();
        let mut i = at;
        loop {
            let byte = self.data.get(i).copied().unwrap_or(0);
            if byte == 0 || bytes.len() >= 8192 {
                break;
            }
            bytes.push(byte);
            i += 1;
            if i > self.mask && self.mask > 0 {
                i = 0;
            }
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// `Q_strncpyz`: at most `size - 1` bytes plus terminator.
    fn write_string(&mut self, word: i32, text: &str, size: i32) {
        if size <= 0 {
            return;
        }
        let Some(at) = self.offset(word) else {
            return;
        };
        let bytes = text.as_bytes();
        let count = bytes.len().min(size as usize - 1);
        for (i, &byte) in bytes.iter().take(count).enumerate() {
            if let Some(slot) = self.data.get_mut(at + i) {
                *slot = byte;
            }
        }
        if let Some(slot) = self.data.get_mut(at + count) {
            *slot = 0;
        }
    }

    fn zero(&mut self, word: i32, size: usize) {
        let Some(at) = self.offset(word) else {
            return;
        };
        for i in 0..size {
            if let Some(slot) = self.data.get_mut(at + i) {
                *slot = 0;
            }
        }
    }

    fn goal(&self, word: i32) -> Option<Goal> {
        let at = self.offset(word)?;
        Some(Goal {
            origin: self.vec3_at(at),
            areanum: self.read_i32(at + 12),
            mins: self.vec3_at(at + 16),
            maxs: self.vec3_at(at + 28),
            entitynum: self.read_i32(at + 40),
            number: self.read_i32(at + 44),
            flags: self.read_i32(at + 48),
            iteminfo: self.read_i32(at + 52),
        })
    }

    fn vec3_at(&self, at: usize) -> Vec3 {
        [
            self.read_f32(at),
            self.read_f32(at + 4),
            self.read_f32(at + 8),
        ]
    }

    fn write_goal(&mut self, word: i32, goal: &Goal) {
        let Some(at) = self.offset(word) else {
            return;
        };
        self.write_vec3_at(at, goal.origin);
        self.write_i32(at + 12, goal.areanum);
        self.write_vec3_at(at + 16, goal.mins);
        self.write_vec3_at(at + 28, goal.maxs);
        self.write_i32(at + 40, goal.entitynum);
        self.write_i32(at + 44, goal.number);
        self.write_i32(at + 48, goal.flags);
        self.write_i32(at + 52, goal.iteminfo);
    }

    fn write_vec3_at(&mut self, at: usize, value: Vec3) {
        for (axis, component) in value.iter().enumerate() {
            self.write_f32(at + axis * 4, *component);
        }
    }

    fn inventory(&self, word: i32) -> Vec<i32> {
        let Some(at) = self.offset(word) else {
            return vec![0; 256];
        };
        (0..256).map(|i| self.read_i32(at + i * 4)).collect()
    }
}

fn f32_word(word: i32) -> f32 {
    f32::from_bits(word as u32)
}

fn word_f32(value: f32) -> i32 {
    value.to_bits() as i32
}

/// Mixed-lib dispatch state: the Rust instance, the slot
/// assignment, and the handle tables. The C backend and host
/// are supplied per call.
pub struct BotDispatch {
    rust: BotLibInstance,
    /// Per client seat: true = Rust slot. Seats past the end
    /// are C slots.
    assignment: Vec<bool>,
    characters: HandleTable,
    chats: HandleTable,
    goals: HandleTable,
    moves: HandleTable,
    weapons: HandleTable,
    /// Client whose synchronous setup sequence is in flight.
    setup_client: Option<i32>,
    /// Character handle loaded in the current setup sequence,
    /// awaiting binding at goal allocation.
    pending_character: Option<i32>,
    /// Last goal seen by `spoil_goal` (the harness fault).
    spoil_last: Option<Goal>,
    stats: DispatchStats,
}

impl BotDispatch {
    pub fn new(rust: BotLibInstance, assignment: Vec<bool>) -> BotDispatch {
        BotDispatch {
            rust,
            assignment,
            characters: HandleTable::default(),
            chats: HandleTable::default(),
            goals: HandleTable::default(),
            moves: HandleTable::default(),
            weapons: HandleTable::default(),
            setup_client: None,
            pending_character: None,
            spoil_last: None,
            stats: DispatchStats::default(),
        }
    }

    pub fn stats(&self) -> DispatchStats {
        self.stats
    }

    pub fn rust_instance(&self) -> &BotLibInstance {
        &self.rust
    }

    pub fn assignment(&self) -> &[bool] {
        &self.assignment
    }

    fn is_rust_client(&self, client: i32) -> bool {
        client >= 0
            && self
                .assignment
                .get(client as usize)
                .copied()
                .unwrap_or(false)
    }

    fn setup_owner(&self) -> Owner {
        match self.setup_client {
            Some(client) if self.is_rust_client(client) => Owner::Rust,
            _ => Owner::C,
        }
    }

    /// World-global setup: both implementations.
    /// Reseed the Rust stream. Dispatch may be created by a
    /// libvar trap before bot setup names the seed, so setup
    /// reseeds rather than relying on construction order.
    pub fn reseed(&mut self, seed: u64) {
        *self.rust.rng_mut() = crate::rng::BotRng::new(seed);
    }

    pub fn setup(&mut self, host: &mut dyn BotHost, c: &mut dyn CBackend) -> DispatchAnswer {
        if self.all_rust() {
            let mut capture = CommandCapture {
                inner: host,
                commands: Vec::new(),
            };
            let value = self.rust.setup(&mut capture);
            self.stats.world_fanout += 1;
            return DispatchAnswer {
                value,
                client_commands: capture.commands,
            };
        }
        let c_answer = c.setup();
        let rust_value = self.rust.setup(host);
        self.stats.world_fanout += 1;
        // C's answer is authoritative for the guest. With a
        // rust slot live, a Rust setup failure under C success
        // is a defect and the error is preferred so it cannot
        // pass silently; all-C runs keep pure C behavior and
        // the Rust side is state only.
        if self.any_rust() && c_answer.value == 0 && rust_value != 0 {
            return DispatchAnswer {
                value: rust_value,
                client_commands: c_answer.client_commands,
            };
        }
        c_answer
    }

    pub fn shutdown(&mut self, c: &mut dyn CBackend) -> DispatchAnswer {
        let answer = if self.all_rust() {
            DispatchAnswer::default()
        } else {
            c.shutdown()
        };
        self.rust.shutdown();
        self.characters.clear();
        self.chats.clear();
        self.goals.clear();
        self.moves.clear();
        self.weapons.clear();
        self.setup_client = None;
        self.pending_character = None;
        self.stats.world_fanout += 1;
        answer
    }

    pub fn load_map(
        &mut self,
        host: &mut dyn BotHost,
        c: &mut dyn CBackend,
        name: &str,
    ) -> DispatchAnswer {
        if self.all_rust() {
            let mut capture = CommandCapture {
                inner: host,
                commands: Vec::new(),
            };
            let value = self.rust.load_map(&mut capture, Some(name));
            self.stats.world_fanout += 1;
            return DispatchAnswer {
                value,
                client_commands: capture.commands,
            };
        }
        let c_answer = c.load_map(name);
        let rust_value = self.rust.load_map(host, Some(name));
        self.stats.world_fanout += 1;
        if self.any_rust() && c_answer.value == 0 && rust_value != 0 {
            return DispatchAnswer {
                value: rust_value,
                client_commands: c_answer.client_commands,
            };
        }
        c_answer
    }

    /// Top goal for a Rust-owned guest handle, for harness
    /// observation. C-owned handles answer None: the C harness
    /// reads those itself, never through dispatch ids.
    pub fn top_goal(&self, guest_handle: i32) -> Option<Goal> {
        let entry = self.goals.get(guest_handle)?;
        (entry.owner == Owner::Rust)
            .then(|| self.rust.get_top_goal(entry.handle))
            .flatten()
    }

    /// Whether spoiling this handle would change its goal:
    /// a previous chosen goal in a different area exists.
    pub fn spoil_candidate(&self, guest_handle: i32) -> bool {
        match (self.spoil_last, self.top_goal(guest_handle)) {
            (Some(last), Some(goal)) => last.areanum != 0 && last.areanum != goal.areanum,
            _ => false,
        }
    }

    /// Track the chosen goal; pop/push only when the harness
    /// fault gate fired (`taken`).
    pub fn spoil_goal_gated(&mut self, guest_handle: i32, taken: bool) {
        let Some(entry) = self.goals.get(guest_handle) else {
            return;
        };
        if entry.owner != Owner::Rust {
            return;
        }
        let Some(goal) = self.rust.get_top_goal(entry.handle) else {
            return;
        };
        if taken
            && let Some(last) = self.spoil_last
            && last.areanum != 0
            && last.areanum != goal.areanum
        {
            self.rust.pop_goal(entry.handle);
            self.rust.push_goal(entry.handle, last);
        }
        self.spoil_last = Some(goal);
    }

    /// Harness goal fault: route by goal handle owner.
    pub fn spoil_goal(&mut self, guest_handle: i32, c: &mut dyn CBackend) {
        let Some(entry) = self.goals.get(guest_handle) else {
            return;
        };
        match entry.owner {
            Owner::C => c.spoil_goal(entry.handle),
            Owner::Rust => {
                // sv_bot_rust.c idt3_c_bot_spoil_goal, in Rust.
                let Some(goal) = self.rust.get_top_goal(entry.handle) else {
                    return;
                };
                if let Some(last) = self.spoil_last
                    && last.areanum != 0
                    && last.areanum != goal.areanum
                {
                    self.rust.pop_goal(entry.handle);
                    self.rust.push_goal(entry.handle, last);
                }
                self.spoil_last = Some(goal);
            }
        }
    }
}

/// Host plus guest-memory access for one botlib trap, so world
/// queries (`BotHost`) and guest struct marshaling share the
/// same backing guest slice without aliasing `&mut [u8]` borrows.
pub trait BotTrapMemory: BotHost {
    fn guest_data(&mut self) -> &mut [u8];
}

struct SplitTrapMemory<'a> {
    host: &'a mut dyn BotHost,
    guest: &'a mut [u8],
}

impl script::FileLoader for SplitTrapMemory<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.host.load(filename)
    }
}

impl BotHost for SplitTrapMemory<'_> {
    fn trace(
        &mut self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> crate::instance::HostTrace {
        self.host
            .trace(start, mins, maxs, end, pass_entity, content_mask)
    }
    fn entity_trace(
        &mut self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        entity: i32,
        content_mask: i32,
    ) -> crate::instance::HostTrace {
        self.host
            .entity_trace(start, mins, maxs, end, entity, content_mask)
    }
    fn point_contents(&mut self, point: Vec3) -> i32 {
        self.host.point_contents(point)
    }
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        self.host.in_pvs(p1, p2)
    }
    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.host.bsp_entity_data()
    }
    fn model_bounds(&mut self, model: i32, angles: Vec3) -> (Vec3, Vec3, Vec3) {
        self.host.model_bounds(model, angles)
    }
    fn client_command(&mut self, client: i32, command: &str) {
        self.host.client_command(client, command)
    }
}

impl BotTrapMemory for SplitTrapMemory<'_> {
    fn guest_data(&mut self) -> &mut [u8] {
        self.guest
    }
}

fn guest_view(data: &mut [u8]) -> Guest<'_> {
    Guest {
        mask: data.len().saturating_sub(1),
        data,
    }
}

/// Host wrapper capturing client commands the Rust instance
/// emits during one trap, in order.
struct CommandCapture<'h, H: ?Sized> {
    inner: &'h mut H,
    commands: Vec<(i32, String)>,
}

impl<H: script::FileLoader + ?Sized> script::FileLoader for CommandCapture<'_, H> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        self.inner.load(filename)
    }
}

impl<H: BotHost + ?Sized> BotHost for CommandCapture<'_, H> {
    fn trace(
        &mut self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> crate::instance::HostTrace {
        self.inner
            .trace(start, mins, maxs, end, pass_entity, content_mask)
    }
    fn entity_trace(
        &mut self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        entity: i32,
        content_mask: i32,
    ) -> crate::instance::HostTrace {
        self.inner
            .entity_trace(start, mins, maxs, end, entity, content_mask)
    }
    fn point_contents(&mut self, point: Vec3) -> i32 {
        self.inner.point_contents(point)
    }
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        self.inner.in_pvs(p1, p2)
    }
    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.inner.bsp_entity_data()
    }
    fn model_bounds(&mut self, model: i32, angles: Vec3) -> (Vec3, Vec3, Vec3) {
        self.inner.model_bounds(model, angles)
    }
    fn client_command(&mut self, client: i32, command: &str) {
        self.commands.push((client, command.to_string()));
    }
}

impl<H: BotTrapMemory + ?Sized> BotTrapMemory for CommandCapture<'_, H> {
    fn guest_data(&mut self) -> &mut [u8] {
        self.inner.guest_data()
    }
}

impl BotDispatch {
    fn any_rust(&self) -> bool {
        self.assignment.iter().any(|&rust| rust)
    }

    /// Product assignment after C botlib deletion (Ryan,
    /// 2026-12-26): every seat Rust, so lifecycle and
    /// world fan-out answer from Rust alone and the C
    /// backend is never called except PC parser traps,
    /// which settle on rust/script. Mixed assignment
    /// remains a harness instrument with fan-out intact.
    fn all_rust(&self) -> bool {
        self.assignment.len() >= 64 && self.assignment.iter().all(|&rust| rust)
    }

    /// Serve one botlib trap with disjoint host and guest memory.
    /// `args[0]` is the trap number.
    pub fn trap(
        &mut self,
        host: &mut dyn BotHost,
        c: &mut dyn CBackend,
        args: &[i32; 16],
        guest_data: &mut [u8],
    ) -> Result<DispatchAnswer, DispatchError> {
        let mut memory = SplitTrapMemory {
            host,
            guest: guest_data,
        };
        self.trap_with_memory(&mut memory, c, args)
    }

    /// Serve one botlib trap where the host itself owns the
    /// guest memory slice (so world traces and struct marshaling
    /// borrow guest memory sequentially without aliasing).
    pub fn trap_with_memory(
        &mut self,
        host: &mut dyn BotTrapMemory,
        c: &mut dyn CBackend,
        args: &[i32; 16],
    ) -> Result<DispatchAnswer, DispatchError> {
        let trap = args[0];
        // All-C assignment: pure C passthrough, lifecycle fan-out
        // only, so flag-on/all-C behavior is C behavior.
        if !self.any_rust() {
            return Ok(match trap {
                200 => self.setup(host, c),
                201 => self.shutdown(c),
                206 => {
                    let name = guest_view(host.guest_data())
                        .string(args[1])
                        .unwrap_or_default();
                    self.load_map(host, c, &name)
                }
                _ => {
                    self.stats.c_served += 1;
                    c.trap(args, host.guest_data())
                }
            });
        }
        match trap_coverage(trap) {
            Coverage::Uncovered => Err(DispatchError::Uncovered { trap }),
            Coverage::PcParser => {
                self.stats.pc_served += 1;
                Ok(c.trap(args, host.guest_data()))
            }
            Coverage::Character => self.load_character_trap(host, c, args),
            Coverage::World => self.world_trap(host, c, args),
            Coverage::PerSlot => self.per_slot_trap(host, c, args),
        }
    }

    fn load_character_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        c: &mut dyn CBackend,
        args: &[i32; 16],
    ) -> Result<DispatchAnswer, DispatchError> {
        let (filename, skill) = {
            let guest = guest_view(host.guest_data());
            (guest.string(args[1]).unwrap_or_default(), f32_word(args[2]))
        };
        // Fan out: owner is not known until goal allocation.
        // All-Rust product assignment has no C copy.
        let c_answer = if self.all_rust() {
            DispatchAnswer::default()
        } else {
            c.trap(args, host.guest_data())
        };
        let rust_handle = self.rust.load_character(host, &filename, skill);
        self.stats.character_loads += 1;
        if !self.all_rust() && c_answer.value == 0 && rust_handle == 0 {
            return Ok(DispatchAnswer {
                value: 0,
                client_commands: c_answer.client_commands,
            });
        }
        let guest_handle = self.characters.issue(HandleEntry {
            owner: Owner::Rust,
            handle: rust_handle,
            c_handle: c_answer.value,
            bound: false,
        });
        self.pending_character = Some(guest_handle);
        self.setup_client = None;
        Ok(DispatchAnswer {
            value: guest_handle,
            client_commands: c_answer.client_commands,
        })
    }

    /// World-global trap: C first (state), then Rust, whose
    /// answer and guest writes stand when Rust slots exist.
    fn world_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        c: &mut dyn CBackend,
        args: &[i32; 16],
    ) -> Result<DispatchAnswer, DispatchError> {
        let trap = args[0];
        // Lifecycle traps have dedicated entry points.
        match trap {
            200 => return Ok(self.setup(host, c)),
            201 => return Ok(self.shutdown(c)),
            206 => {
                let name = guest_view(host.guest_data()).string(args[1]);
                return Ok(match name {
                    Some(name) => self.load_map(host, c, &name),
                    None => {
                        // Null map name: C no-op; Rust likewise.
                        let answer = if self.all_rust() {
                            DispatchAnswer::default()
                        } else {
                            c.trap(args, host.guest_data())
                        };
                        self.rust.load_map(host, None);
                        answer
                    }
                });
            }
            _ => {}
        }
        let c_answer = if self.all_rust() {
            DispatchAnswer::default()
        } else {
            c.trap(args, host.guest_data())
        };
        let mut capture = CommandCapture {
            inner: host,
            commands: Vec::new(),
        };
        let value = self.rust_world_trap(&mut capture, args)?;
        self.stats.world_fanout += 1;
        let mut commands = c_answer.client_commands;
        commands.extend(capture.commands);
        Ok(DispatchAnswer {
            value,
            client_commands: commands,
        })
    }

    fn rust_world_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        args: &[i32; 16],
    ) -> Result<i32, DispatchError> {
        let trap = args[0];
        // Arms that query `host` read inputs before the host call
        // and write outputs after, so guest memory is never
        // borrowed across a host world query.
        match trap {
            207 => {
                let state = {
                    let guest = guest_view(host.guest_data());
                    guest.offset(args[2]).map(|at| EntityState {
                        ty: guest.read_i32(at),
                        flags: guest.read_i32(at + 4),
                        origin: guest.vec3_at(at + 8),
                        angles: guest.vec3_at(at + 20),
                        old_origin: guest.vec3_at(at + 32),
                        mins: guest.vec3_at(at + 44),
                        maxs: guest.vec3_at(at + 56),
                        groundent: guest.read_i32(at + 68),
                        solid: guest.read_i32(at + 72),
                        modelindex: guest.read_i32(at + 76),
                        modelindex2: guest.read_i32(at + 80),
                        frame: guest.read_i32(at + 84),
                        event: guest.read_i32(at + 88),
                        event_parm: guest.read_i32(at + 92),
                        powerups: guest.read_i32(at + 96),
                        weapon: guest.read_i32(at + 100),
                        legs_anim: guest.read_i32(at + 104),
                        torso_anim: guest.read_i32(at + 108),
                    })
                };
                return Ok(self.rust.update_entity(host, args[1], state.as_ref()));
            }
            309 => {
                let point = guest_view(host.guest_data()).vec3(args[1]);
                return Ok(self.rust.aas_point_contents(host, point));
            }
            317 => {
                let origin = guest_view(host.guest_data()).vec3(args[1]);
                return Ok(i32::from(self.rust.aas_swimming(host, origin)));
            }
            318 => {
                let params = {
                    let guest = guest_view(host.guest_data());
                    PredictParams {
                        entnum: args[2],
                        origin: guest.vec3(args[3]),
                        presencetype: args[4],
                        onground: args[5] != 0,
                        velocity: guest.vec3(args[6]),
                        cmdmove: guest.vec3(args[7]),
                        cmdframes: args[8],
                        maxframes: args[9],
                        frametime: f32_word(args[10]),
                        stopevent: args[11],
                        stopareanum: args[12],
                        // args[13] is visualize (debug lines only).
                    }
                };
                return Ok(match self.rust.aas_predict_client_movement(host, &params) {
                    Some(movement) => {
                        let mut guest = guest_view(host.guest_data());
                        if let Some(at) = guest.offset(args[1]) {
                            guest.write_vec3_at(at, movement.endpos);
                            guest.write_i32(at + 12, movement.endarea);
                            guest.write_vec3_at(at + 16, movement.velocity);
                            // aas_trace_t at +28.
                            guest.write_i32(at + 28, i32::from(movement.trace.startsolid));
                            guest.write_f32(at + 32, movement.trace.fraction);
                            guest.write_vec3_at(at + 36, movement.trace.endpos);
                            guest.write_i32(at + 48, movement.trace.ent);
                            guest.write_i32(at + 52, movement.trace.lastarea);
                            guest.write_i32(at + 56, movement.trace.area);
                            guest.write_i32(at + 60, movement.trace.planenum);
                            guest.write_i32(at + 64, movement.presencetype);
                            guest.write_i32(at + 68, movement.stopevent);
                            guest.write_i32(at + 72, movement.endcontents);
                            guest.write_f32(at + 76, movement.time);
                            guest.write_i32(at + 80, movement.frames);
                        }
                        1
                    }
                    None => 0,
                });
            }
            541 => {
                self.rust.init_level_items(host);
                return Ok(0);
            }
            542 => {
                self.rust.update_entity_items(host);
                return Ok(0);
            }
            572 => {
                let (origin, goal) = {
                    let guest = guest_view(host.guest_data());
                    (guest.vec3(args[1]), guest.goal(args[3]))
                };
                return Ok(
                    match self.rust.predict_visible_position(
                        host,
                        origin,
                        args[2],
                        goal.as_ref(),
                        args[4],
                    ) {
                        Some(target) => {
                            guest_view(host.guest_data()).write_vec3(args[5], target);
                            1
                        }
                        None => 0,
                    },
                );
            }
            _ => {}
        }
        let mut guest = guest_view(host.guest_data());
        let value = match trap {
            202 => {
                let name = guest.string(args[1]).unwrap_or_default();
                let value = guest.string(args[2]).unwrap_or_default();
                self.rust.libvar_set(&name, &value)
            }
            203 => {
                let name = guest.string(args[1]).unwrap_or_default();
                let value = self.rust.libvar_get(&name).to_string();
                guest.write_string(args[2], &value, args[3]);
                0
            }
            205 => self.rust.start_frame(f32_word(args[1])),
            208 => self.rust.test(),
            300 => i32::from(self.rust.aas_enable_routing_area(args[1], args[2] != 0)),
            301 => {
                let mins = guest.vec3(args[1]);
                let maxs = guest.vec3(args[2]);
                let areas = self.rust.aas_bbox_areas(mins, maxs, args[4]);
                if let Some(at) = guest.offset(args[3]) {
                    for (i, area) in areas.iter().enumerate() {
                        guest.write_i32(at + i * 4, *area);
                    }
                }
                areas.len() as i32
            }
            302 => match self.rust.aas_area_info(args[1]) {
                Some(info) => {
                    if let Some(at) = guest.offset(args[2]) {
                        guest.write_i32(at, info.contents);
                        guest.write_i32(at + 4, info.flags);
                        guest.write_i32(at + 8, info.presencetype);
                        guest.write_i32(at + 12, info.cluster);
                        guest.write_vec3_at(at + 16, info.mins);
                        guest.write_vec3_at(at + 28, info.maxs);
                        guest.write_vec3_at(at + 40, info.center);
                    }
                    1
                }
                None => 0,
            },
            303 => {
                let info = self.rust.aas_entity_info(args[1]);
                write_entity_info(&mut guest, args[2], &info);
                0
            }
            304 => i32::from(self.rust.aas_initialized()),
            305 => {
                let (mins, maxs) = self.rust.aas_presence_type_bounding_box(args[1]);
                guest.write_vec3(args[2], mins);
                guest.write_vec3(args[3], maxs);
                0
            }
            306 => word_f32(self.rust.aas_time()),
            307 => self.rust.aas_point_area_num(guest.vec3(args[1])),
            308 => {
                let start = guest.vec3(args[1]);
                let end = guest.vec3(args[2]);
                let areas = self.rust.aas_trace_areas(start, end, args[5]);
                if let Some(at) = guest.offset(args[3]) {
                    for (i, (area, _)) in areas.iter().enumerate() {
                        guest.write_i32(at + i * 4, *area);
                    }
                }
                if let Some(at) = guest.offset(args[4]) {
                    for (i, (_, point)) in areas.iter().enumerate() {
                        guest.write_vec3_at(at + i * 12, *point);
                    }
                }
                areas.len() as i32
            }
            310 => self.rust.aas_next_bsp_entity(args[1]),
            311 => {
                let key = guest.string(args[2]).unwrap_or_default();
                match self.rust.aas_value_for_bsp_epair_key(args[1], &key) {
                    Some(value) => {
                        let value = value.to_string();
                        guest.write_string(args[3], &value, args[4]);
                        1
                    }
                    None => {
                        guest.write_string(args[3], "", args[4]);
                        0
                    }
                }
            }
            312 => {
                let key = guest.string(args[2]).unwrap_or_default();
                match self.rust.aas_vector_for_bsp_epair_key(args[1], &key) {
                    Some(vector) => {
                        guest.write_vec3(args[3], vector);
                        1
                    }
                    None => {
                        guest.write_vec3(args[3], [0.0; 3]);
                        0
                    }
                }
            }
            313 => {
                let key = guest.string(args[2]).unwrap_or_default();
                match self.rust.aas_float_for_bsp_epair_key(args[1], &key) {
                    Some(value) => {
                        if let Some(at) = guest.offset(args[3]) {
                            guest.write_f32(at, value);
                        }
                        1
                    }
                    None => {
                        if let Some(at) = guest.offset(args[3]) {
                            guest.write_f32(at, 0.0);
                        }
                        0
                    }
                }
            }
            314 => {
                let key = guest.string(args[2]).unwrap_or_default();
                match self.rust.aas_int_for_bsp_epair_key(args[1], &key) {
                    Some(value) => {
                        if let Some(at) = guest.offset(args[3]) {
                            guest.write_i32(at, value);
                        }
                        1
                    }
                    None => {
                        if let Some(at) = guest.offset(args[3]) {
                            guest.write_i32(at, 0);
                        }
                        0
                    }
                }
            }
            315 => i32::from(self.rust.aas_area_reachability(args[1])),
            316 => {
                let origin = guest.offset(args[2]).map(|_| guest.vec3(args[2]));
                self.rust
                    .aas_area_travel_time_to_goal_area(args[1], origin, args[3], args[4])
            }
            517 => {
                let haystack = guest.string(args[1]).unwrap_or_default();
                let needle = guest.string(args[2]).unwrap_or_default();
                self.rust.string_contains(&haystack, &needle, args[3] != 0)
            }
            518 => {
                let string = guest.string(args[1]).unwrap_or_default();
                match self.rust.find_match(&string, args[3]) {
                    Some(match_) => {
                        write_match(&mut guest, args[2], &match_);
                        1
                    }
                    None => 0,
                }
            }
            519 => {
                // bot_match_t in, variable out.
                let variable = args[2];
                let text = guest.offset(args[1]).and_then(|at| {
                    if !(0..8).contains(&variable) {
                        return None;
                    }
                    let var_at = at + 264 + variable as usize * 8;
                    let offset = guest.data.get(var_at).copied().unwrap_or(0) as i8;
                    let length = guest.read_i32(var_at + 4);
                    if offset < 0 {
                        return Some(String::new());
                    }
                    let start = at + offset as usize;
                    let mut bytes = Vec::new();
                    for i in 0..length.max(0) as usize {
                        let byte = guest.data.get(start + i).copied().unwrap_or(0);
                        if byte == 0 {
                            break;
                        }
                        bytes.push(byte);
                    }
                    Some(String::from_utf8_lossy(&bytes).into_owned())
                });
                guest.write_string(args[3], text.as_deref().unwrap_or(""), args[4]);
                0
            }
            520 => {
                let string = guest.string(args[1]).unwrap_or_default();
                let out = self.rust.unify_white_spaces(&string);
                guest.write_string(args[1], &out, 256);
                0
            }
            521 => {
                let string = guest.string(args[1]).unwrap_or_default();
                let out = self.rust.replace_synonyms(&string, args[2]);
                guest.write_string(args[1], &out, 256);
                0
            }
            532 => {
                let name = self.rust.goal_name(args[1]);
                guest.write_string(args[2], &name, args[3]);
                0
            }
            537 => {
                let origin = guest.vec3(args[1]);
                match guest.goal(args[2]) {
                    Some(goal) => i32::from(self.rust.touching_goal(origin, &goal)),
                    None => 0,
                }
            }
            539 => {
                let name = guest.string(args[2]).unwrap_or_default();
                match self.rust.get_level_item_goal(args[1], &name) {
                    Some((index, goal)) => {
                        guest.write_goal(args[3], &goal);
                        index
                    }
                    None => -1,
                }
            }
            564 => {
                let ranks: Vec<f32> = guest
                    .offset(args[2])
                    .map(|at| {
                        (0..args[1].clamp(0, 256) as usize)
                            .map(|i| guest.read_f32(at + i * 4))
                            .collect()
                    })
                    .unwrap_or_default();
                match self
                    .rust
                    .genetic_parents_and_child_selection(args[1], &ranks)
                {
                    Some((parent1, parent2, child)) => {
                        for (word, value) in
                            [(args[3], parent1), (args[4], parent2), (args[5], child)]
                        {
                            if let Some(at) = guest.offset(word) {
                                guest.write_i32(at, value);
                            }
                        }
                        1
                    }
                    None => 0,
                }
            }
            // BotGetNextCampSpotGoal returns num + 1, or 0 past
            // the end; the guest iterates while nonzero, so -1
            // here spins it forever.
            567 => match self.rust.get_next_camp_spot_goal(args[1]) {
                Some((index, goal)) => {
                    guest.write_goal(args[2], &goal);
                    index
                }
                None => 0,
            },
            568 => {
                let name = guest.string(args[1]).unwrap_or_default();
                match self.rust.get_map_location_goal(&name) {
                    Some(goal) => {
                        guest.write_goal(args[2], &goal);
                        1
                    }
                    None => 0,
                }
            }
            575 => {
                let start = guest.vec3(args[1]);
                let goal_origin = guest.vec3(args[3]);
                let goals = self.rust.aas_alternative_route_goals(
                    start,
                    args[2],
                    goal_origin,
                    args[4],
                    args[5],
                    args[7],
                    args[8],
                );
                if let Some(at) = guest.offset(args[6]) {
                    for (i, goal) in goals.iter().enumerate() {
                        write_alt_route_goal(&mut guest, at + i * 24, goal);
                    }
                }
                goals.len() as i32
            }
            576 => {
                let origin = guest.vec3(args[3]);
                match self.rust.aas_predict_route(
                    args[2], origin, args[4], args[5], args[6], args[7], args[8], args[9],
                    args[10], args[11],
                ) {
                    Some((route, reached)) => {
                        if let Some(at) = guest.offset(args[1]) {
                            guest.write_vec3_at(at, route.endpos);
                            guest.write_i32(at + 12, route.endarea);
                            guest.write_i32(at + 16, route.stopevent);
                            guest.write_i32(at + 20, route.endcontents);
                            guest.write_i32(at + 24, route.endtravelflags);
                            guest.write_i32(at + 28, route.numareas);
                            guest.write_i32(at + 32, route.time);
                        }
                        i32::from(reached)
                    }
                    None => 0,
                }
            }
            577 => self
                .rust
                .aas_point_reachability_area_index(guest.vec3(args[1])),
            _ => return Err(DispatchError::Uncovered { trap }),
        };
        Ok(value)
    }
}

fn write_entity_info(guest: &mut Guest, word: i32, info: &EntityInfo) {
    let Some(at) = guest.offset(word) else {
        return;
    };
    guest.zero(word, 140);
    guest.write_i32(at, i32::from(info.valid));
    guest.write_i32(at + 4, info.ty);
    guest.write_i32(at + 8, info.flags);
    guest.write_f32(at + 12, info.ltime);
    guest.write_f32(at + 16, info.update_time);
    guest.write_i32(at + 20, info.number);
    guest.write_vec3_at(at + 24, info.origin);
    guest.write_vec3_at(at + 36, info.angles);
    guest.write_vec3_at(at + 48, info.old_origin);
    guest.write_vec3_at(at + 60, info.lastvisorigin);
    guest.write_vec3_at(at + 72, info.mins);
    guest.write_vec3_at(at + 84, info.maxs);
    guest.write_i32(at + 96, info.groundent);
    guest.write_i32(at + 100, info.solid);
    guest.write_i32(at + 104, info.modelindex);
    guest.write_i32(at + 108, info.modelindex2);
    guest.write_i32(at + 112, info.frame);
    guest.write_i32(at + 116, info.event);
    guest.write_i32(at + 120, info.event_parm);
    guest.write_i32(at + 124, info.powerups);
    guest.write_i32(at + 128, info.weapon);
    guest.write_i32(at + 132, info.legs_anim);
    guest.write_i32(at + 136, info.torso_anim);
}

fn write_match(guest: &mut Guest, word: i32, match_: &crate::chat::BotMatch) {
    let Some(at) = guest.offset(word) else {
        return;
    };
    guest.zero(word, 328);
    guest.write_string(word, &match_.string, 256);
    guest.write_i32(at + 256, match_.ty);
    guest.write_i32(at + 260, match_.subtype);
    for (i, variable) in match_.variables.iter().enumerate() {
        let var_at = at + 264 + i * 8;
        if let Some(slot) = guest.data.get_mut(var_at) {
            *slot = variable.offset as u8;
        }
        guest.write_i32(var_at + 4, variable.length);
    }
}

fn write_alt_route_goal(guest: &mut Guest, at: usize, goal: &AltRouteGoal) {
    guest.write_vec3_at(at, goal.origin);
    guest.write_i32(at + 12, goal.areanum);
    guest.write_u16(at + 16, goal.starttraveltime);
    guest.write_u16(at + 18, goal.goaltraveltime);
    guest.write_u16(at + 20, goal.extratraveltime);
}

impl BotDispatch {
    /// Call C with handle words rewritten to C handles.
    fn c_with_handles(
        &mut self,
        c: &mut dyn CBackend,
        args: &[i32; 16],
        guest_data: &mut [u8],
        rewrites: &[(usize, i32)],
    ) -> DispatchAnswer {
        let mut rewritten = *args;
        for &(index, handle) in rewrites {
            rewritten[index] = handle;
        }
        self.stats.c_served += 1;
        c.trap(&rewritten, guest_data)
    }

    fn per_slot_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        c: &mut dyn CBackend,
        args: &[i32; 16],
    ) -> Result<DispatchAnswer, DispatchError> {
        let trap = args[0];
        match trap {
            // EA range: client number routes.
            400..=423 => {
                if self.is_rust_client(args[1]) {
                    self.stats.rust_served += 1;
                    let mut capture = CommandCapture {
                        inner: host,
                        commands: Vec::new(),
                    };
                    let value = self.rust_ea_trap(&mut capture, args);
                    Ok(DispatchAnswer {
                        value,
                        client_commands: capture.commands,
                    })
                } else {
                    self.stats.c_served += 1;
                    Ok(c.trap(args, host.guest_data()))
                }
            }
            // Character handle traps.
            501..=506 => self.character_trap(host, c, args),
            // Chat handle traps + alloc.
            507 => Ok(self.alloc_trap(c, args, host.guest_data(), HandleKind::Chat)),
            508..=516 | 522..=524 => self.handle_trap(host, c, args, HandleKind::Chat),
            // Goal handle traps + alloc.
            525..=531 | 533..=536 | 540 | 543..=547 | 565 | 566 | 571 | 573 => {
                if trap == 546 {
                    // Alloc goal state names the setup client and
                    // binds the pending character.
                    self.setup_client = Some(args[1]);
                    if let Some(character) = self.pending_character.take() {
                        let owner = self.setup_owner();
                        self.characters.bind(character, owner);
                    }
                    return Ok(self.alloc_trap(c, args, host.guest_data(), HandleKind::Goal));
                }
                self.handle_trap(host, c, args, HandleKind::Goal)
            }
            538 => {
                // Item goal in vis: viewer client routes.
                if self.is_rust_client(args[1]) {
                    self.stats.rust_served += 1;
                    let mut capture = CommandCapture {
                        inner: host,
                        commands: Vec::new(),
                    };
                    let value = self.rust_handle_trap(&mut capture, args, 0)?;
                    Ok(DispatchAnswer {
                        value,
                        client_commands: capture.commands,
                    })
                } else {
                    self.stats.c_served += 1;
                    Ok(c.trap(args, host.guest_data()))
                }
            }
            // Move handle traps + alloc.
            548..=552 | 554..=557 | 574 => {
                if trap == 555 {
                    return Ok(self.alloc_trap(c, args, host.guest_data(), HandleKind::Move));
                }
                self.handle_trap(host, c, args, HandleKind::Move)
            }
            553 => {
                // Reachability area: client routes.
                if self.is_rust_client(args[2]) {
                    self.stats.rust_served += 1;
                    let mut capture = CommandCapture {
                        inner: host,
                        commands: Vec::new(),
                    };
                    let value = self.rust_handle_trap(&mut capture, args, 0)?;
                    Ok(DispatchAnswer {
                        value,
                        client_commands: capture.commands,
                    })
                } else {
                    self.stats.c_served += 1;
                    Ok(c.trap(args, host.guest_data()))
                }
            }
            // Weapon handle traps + alloc.
            558..=563 => {
                if trap == 561 {
                    return Ok(self.alloc_trap(c, args, host.guest_data(), HandleKind::Weapon));
                }
                self.handle_trap(host, c, args, HandleKind::Weapon)
            }
            569 | 570 => self.handle_trap(host, c, args, HandleKind::Chat),
            _ => Err(DispatchError::Uncovered { trap }),
        }
    }

    fn alloc_trap(
        &mut self,
        c: &mut dyn CBackend,
        args: &[i32; 16],
        guest_data: &mut [u8],
        kind: HandleKind,
    ) -> DispatchAnswer {
        let owner = self.setup_owner();
        let handle = match owner {
            Owner::Rust => {
                self.stats.rust_served += 1;
                match kind {
                    HandleKind::Chat => self.rust.alloc_chat_state(),
                    HandleKind::Goal => self.rust.alloc_goal_state(args[1]),
                    HandleKind::Move => self.rust.alloc_move_state(),
                    HandleKind::Weapon => self.rust.alloc_weapon_state(),
                }
            }
            Owner::C => {
                self.stats.c_served += 1;
                c.trap(args, guest_data).value
            }
        };
        if handle == 0 {
            return DispatchAnswer {
                value: 0,
                client_commands: Vec::new(),
            };
        }
        let guest_handle = self.table_mut(kind).issue(HandleEntry {
            owner,
            handle,
            c_handle: handle,
            bound: true,
        });
        DispatchAnswer {
            value: guest_handle,
            client_commands: Vec::new(),
        }
    }

    fn table_mut(&mut self, kind: HandleKind) -> &mut HandleTable {
        match kind {
            HandleKind::Chat => &mut self.chats,
            HandleKind::Goal => &mut self.goals,
            HandleKind::Move => &mut self.moves,
            HandleKind::Weapon => &mut self.weapons,
        }
    }

    fn table(&self, kind: HandleKind) -> &HandleTable {
        match kind {
            HandleKind::Chat => &self.chats,
            HandleKind::Goal => &self.goals,
            HandleKind::Move => &self.moves,
            HandleKind::Weapon => &self.weapons,
        }
    }

    fn handle_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        c: &mut dyn CBackend,
        args: &[i32; 16],
        kind: HandleKind,
    ) -> Result<DispatchAnswer, DispatchError> {
        let trap = args[0];
        // Interbreed carries three goal handles.
        if trap == 565 {
            let entries: Vec<HandleEntry> = [args[1], args[2], args[3]]
                .iter()
                .map(|&handle| self.goals.get(handle))
                .collect::<Option<Vec<_>>>()
                .ok_or(DispatchError::BadHandle {
                    trap,
                    handle: args[1],
                })?;
            if entries.iter().all(|entry| entry.owner == Owner::Rust) {
                self.stats.rust_served += 1;
                self.rust.interbreed_goal_fuzzy_logic(
                    entries[0].handle,
                    entries[1].handle,
                    entries[2].handle,
                );
                return Ok(DispatchAnswer::default());
            }
            if entries.iter().all(|entry| entry.owner == Owner::C) {
                return Ok(self.c_with_handles(
                    c,
                    args,
                    host.guest_data(),
                    &[
                        (1, entries[0].handle),
                        (2, entries[1].handle),
                        (3, entries[2].handle),
                    ],
                ));
            }
            // Cross-lib interbreeding has no meaning; fail loudly.
            return Err(DispatchError::Uncovered { trap });
        }
        // Move-to-goal / movement-view-target carry the move
        // handle at args[2] / args[1] respectively.
        let handle_index = if trap == 549 { 2 } else { 1 };
        let guest_handle = args[handle_index];
        let entry = self
            .table(kind)
            .get(guest_handle)
            .ok_or(DispatchError::BadHandle {
                trap,
                handle: guest_handle,
            })?;
        match entry.owner {
            Owner::C => Ok(self.c_with_handles(
                c,
                args,
                host.guest_data(),
                &[(handle_index, entry.handle)],
            )),
            Owner::Rust => {
                self.stats.rust_served += 1;
                let mut capture = CommandCapture {
                    inner: host,
                    commands: Vec::new(),
                };
                let value = self.rust_handle_trap(&mut capture, args, entry.handle)?;
                // Free traps retire the guest handle.
                if matches!(trap, 508 | 547 | 556 | 562) {
                    self.table_mut(kind).free(guest_handle);
                }
                Ok(DispatchAnswer {
                    value,
                    client_commands: capture.commands,
                })
            }
        }
    }

    fn character_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        c: &mut dyn CBackend,
        args: &[i32; 16],
    ) -> Result<DispatchAnswer, DispatchError> {
        let trap = args[0];
        let guest_handle = args[1];
        let entry = self
            .characters
            .get(guest_handle)
            .ok_or(DispatchError::BadHandle {
                trap,
                handle: guest_handle,
            })?;
        if trap == 501 {
            // Free both copies; caches stay in sync.
            self.rust.free_character(entry.handle);
            let answer = if self.all_rust() {
                DispatchAnswer::default()
            } else {
                self.c_with_handles(c, args, host.guest_data(), &[(1, entry.c_handle)])
            };
            self.characters.free(guest_handle);
            return Ok(answer);
        }
        if entry.bound && entry.owner == Owner::C {
            return Ok(self.c_with_handles(c, args, host.guest_data(), &[(1, entry.handle)]));
        }
        // Rust-owned, or unbound (both copies identical; answer
        // from Rust and count as fan-out until binding).
        if entry.bound {
            self.stats.rust_served += 1;
        } else {
            self.stats.world_fanout += 1;
        }
        let mut guest = guest_view(host.guest_data());
        let handle = entry.handle;
        let value = match trap {
            502 => word_f32(self.rust.characteristic_float(handle, args[2])),
            503 => word_f32(self.rust.characteristic_bfloat(
                handle,
                args[2],
                f32_word(args[3]),
                f32_word(args[4]),
            )),
            504 => self.rust.characteristic_integer(handle, args[2]),
            505 => self
                .rust
                .characteristic_binteger(handle, args[2], args[3], args[4]),
            506 => {
                let text = self
                    .rust
                    .characteristic_string(handle, args[2])
                    .unwrap_or("")
                    .to_string();
                guest.write_string(args[3], &text, args[4]);
                0
            }
            _ => return Err(DispatchError::Uncovered { trap }),
        };
        Ok(DispatchAnswer {
            value,
            client_commands: Vec::new(),
        })
    }

    fn rust_ea_trap(&mut self, host: &mut dyn BotTrapMemory, args: &[i32; 16]) -> i32 {
        let client = args[1];
        match args[0] {
            400 => {
                let text = guest_view(host.guest_data())
                    .string(args[2])
                    .unwrap_or_default();
                self.rust.ea_say(host, client, &text);
            }
            401 => {
                let text = guest_view(host.guest_data())
                    .string(args[2])
                    .unwrap_or_default();
                self.rust.ea_say_team(host, client, &text);
            }
            402 => {
                let text = guest_view(host.guest_data())
                    .string(args[2])
                    .unwrap_or_default();
                self.rust.ea_command(host, client, &text);
            }
            403 => self.rust.ea_action(client, args[2]),
            404 => self.rust.ea_gesture(client),
            405 => self.rust.ea_talk(client),
            406 => self.rust.ea_attack(client),
            407 => self.rust.ea_use(client),
            408 => self.rust.ea_respawn(client),
            409 => self.rust.ea_crouch(client),
            410 => self.rust.ea_move_up(client),
            411 => self.rust.ea_move_down(client),
            412 => self.rust.ea_move_forward(client),
            413 => self.rust.ea_move_back(client),
            414 => self.rust.ea_move_left(client),
            415 => self.rust.ea_move_right(client),
            416 => self.rust.ea_select_weapon(client, args[2]),
            417 => self.rust.ea_jump(client),
            418 => self.rust.ea_delayed_jump(client),
            419 => {
                let dir = guest_view(host.guest_data()).vec3(args[2]);
                self.rust.ea_move(client, dir, f32_word(args[3]));
            }
            420 => {
                let angles = guest_view(host.guest_data()).vec3(args[2]);
                self.rust.ea_view(client, angles);
            }
            421 => self.rust.ea_end_regular(client, f32_word(args[2])),
            422 => {
                let input = self.rust.ea_get_input(client, f32_word(args[2]));
                let mut guest = guest_view(host.guest_data());
                if let Some(at) = guest.offset(args[3]) {
                    guest.write_f32(at, input.thinktime);
                    guest.write_vec3_at(at + 4, input.dir);
                    guest.write_f32(at + 16, input.speed);
                    guest.write_vec3_at(at + 20, input.viewangles);
                    guest.write_i32(at + 32, input.actionflags);
                    guest.write_i32(at + 36, input.weapon);
                }
            }
            423 => self.rust.ea_reset_input(client),
            _ => {}
        }
        0
    }

    /// Serve a per-slot trap in Rust. `handle` is the Rust
    /// implementation handle (0 for client-routed traps).
    fn rust_handle_trap(
        &mut self,
        host: &mut dyn BotTrapMemory,
        args: &[i32; 16],
        handle: i32,
    ) -> Result<i32, DispatchError> {
        let trap = args[0];
        // Arms that query `host` read guest inputs before the
        // host call and write guest outputs after, avoiding any
        // simultaneous borrow of `host` and `guest_data`.
        match trap {
            516 => {
                self.rust.enter_chat(host, handle, args[2], args[3]);
                return Ok(0);
            }
            522 => {
                let (chatfile, chatname) = {
                    let guest = guest_view(host.guest_data());
                    (
                        guest.string(args[2]).unwrap_or_default(),
                        guest.string(args[3]).unwrap_or_default(),
                    )
                };
                return Ok(self.rust.load_chat_file(host, handle, &chatfile, &chatname));
            }
            535 => {
                let (origin, inventory) = {
                    let guest = guest_view(host.guest_data());
                    (guest.vec3(args[2]), guest.inventory(args[3]))
                };
                return Ok(i32::from(
                    self.rust
                        .choose_ltg_item(host, handle, origin, &inventory, args[4]),
                ));
            }
            536 => {
                let (origin, inventory, ltg) = {
                    let guest = guest_view(host.guest_data());
                    (
                        guest.vec3(args[2]),
                        guest.inventory(args[3]),
                        guest.goal(args[5]),
                    )
                };
                return Ok(i32::from(self.rust.choose_nbg_item(
                    host,
                    handle,
                    origin,
                    &inventory,
                    args[4],
                    ltg,
                    f32_word(args[6]),
                )));
            }
            538 => {
                let (eye, goal) = {
                    let guest = guest_view(host.guest_data());
                    (guest.vec3(args[2]), guest.goal(args[4]))
                };
                return Ok(match goal {
                    Some(goal) => i32::from(
                        self.rust
                            .item_goal_in_vis_but_not_visible(host, args[1], eye, &goal),
                    ),
                    None => 0,
                });
            }
            543 => {
                let filename = guest_view(host.guest_data())
                    .string(args[2])
                    .unwrap_or_default();
                return Ok(self.rust.load_item_weights(host, handle, &filename));
            }
            549 => {
                let goal = guest_view(host.guest_data()).goal(args[3]);
                let result = self.rust.move_to_goal(host, handle, goal.as_ref(), args[4]);
                let mut guest = guest_view(host.guest_data());
                if let Some(at) = guest.offset(args[1]) {
                    guest.write_i32(at, i32::from(result.failure));
                    guest.write_i32(at + 4, result.result_type);
                    guest.write_i32(at + 8, i32::from(result.blocked));
                    guest.write_i32(at + 12, result.blockentity);
                    guest.write_i32(at + 16, result.traveltype);
                    guest.write_i32(at + 20, result.flags);
                    guest.write_i32(at + 24, result.weapon);
                    guest.write_vec3_at(at + 28, result.movedir);
                    guest.write_vec3_at(at + 40, result.ideal_viewangles);
                }
                return Ok(0);
            }
            550 => {
                let dir = guest_view(host.guest_data()).vec3(args[2]);
                return Ok(i32::from(self.rust.move_in_direction(
                    host,
                    handle,
                    dir,
                    f32_word(args[3]),
                    args[4],
                )));
            }
            553 => {
                let origin = guest_view(host.guest_data()).vec3(args[1]);
                return Ok(self.rust.reachability_area(host, origin, args[2]));
            }
            554 => {
                let goal = guest_view(host.guest_data()).goal(args[2]);
                return Ok(
                    match self.rust.movement_view_target(
                        host,
                        handle,
                        goal.as_ref(),
                        args[3],
                        f32_word(args[4]),
                    ) {
                        Some(target) => {
                            guest_view(host.guest_data()).write_vec3(args[5], target);
                            1
                        }
                        None => 0,
                    },
                );
            }
            560 => {
                let filename = guest_view(host.guest_data())
                    .string(args[2])
                    .unwrap_or_default();
                return Ok(self.rust.load_weapon_weights(host, handle, &filename));
            }
            _ => {}
        }
        let mut guest = guest_view(host.guest_data());
        let vars = |guest: &Guest, first: usize| -> [Option<String>; 8] {
            core::array::from_fn(|i| guest.string(args[first + i]))
        };
        let value = match trap {
            // Chat.
            508 => {
                self.rust.free_chat_state(handle);
                0
            }
            509 => {
                let message = guest.string(args[3]).unwrap_or_default();
                self.rust.queue_console_message(handle, args[2], &message);
                0
            }
            510 => {
                self.rust.remove_console_message(handle, args[2]);
                0
            }
            // BotNextConsoleMessage returns the message handle
            // itself (0 when the queue is empty); the guest
            // loops on it and removes by it, so answering a
            // boolean spins the guest forever on any handle
            // other than 1.
            511 => match self.rust.next_console_message(handle) {
                Some(message) => {
                    if let Some(at) = guest.offset(args[2]) {
                        guest.zero(args[2], 276);
                        guest.write_i32(at, message.handle);
                        guest.write_f32(at + 4, message.time);
                        guest.write_i32(at + 8, message.ty);
                        guest.write_string((at + 12) as i32, &message.message, 256);
                    }
                    message.handle
                }
                None => 0,
            },
            512 => self.rust.num_console_messages(handle),
            513 => {
                let ty = guest.string(args[2]).unwrap_or_default();
                let owned = vars(&guest, 4);
                let refs: [Option<&str>; 8] = core::array::from_fn(|i| owned[i].as_deref());
                self.rust.initial_chat(handle, &ty, args[3], &refs);
                0
            }
            514 => {
                let message = guest.string(args[2]).unwrap_or_default();
                let owned = vars(&guest, 5);
                let refs: [Option<&str>; 8] = core::array::from_fn(|i| owned[i].as_deref());
                i32::from(
                    self.rust
                        .reply_chat(handle, &message, args[3], args[4], &refs),
                )
            }
            515 => self.rust.chat_length(handle),
            523 => {
                self.rust.set_chat_gender(handle, args[2]);
                0
            }
            524 => {
                let name = guest.string(args[2]).unwrap_or_default();
                self.rust.set_chat_name(handle, &name, args[3]);
                0
            }
            569 => {
                let ty = guest.string(args[2]).unwrap_or_default();
                self.rust.num_initial_chats(handle, &ty)
            }
            570 => {
                let message = self.rust.get_chat_message(handle, args[3]);
                guest.write_string(args[2], &message, args[3]);
                0
            }
            // Goal.
            525 => {
                self.rust.reset_goal_state(handle);
                0
            }
            526 => {
                self.rust.reset_avoid_goals(handle);
                0
            }
            527 => {
                if let Some(goal) = guest.goal(args[2]) {
                    self.rust.push_goal(handle, goal);
                }
                0
            }
            528 => {
                self.rust.pop_goal(handle);
                0
            }
            529 => {
                self.rust.empty_goal_stack(handle);
                0
            }
            530 => {
                let _ = self.rust.dump_avoid_goals(handle);
                0
            }
            531 => {
                let _ = self.rust.dump_goal_stack(handle);
                0
            }
            533 => match self.rust.get_top_goal(handle) {
                Some(goal) => {
                    guest.write_goal(args[2], &goal);
                    1
                }
                None => 0,
            },
            534 => match self.rust.get_second_goal(handle) {
                Some(goal) => {
                    guest.write_goal(args[2], &goal);
                    1
                }
                None => 0,
            },
            540 => word_f32(self.rust.avoid_goal_time(handle, args[2])),
            544 => {
                self.rust.free_item_weights(handle);
                0
            }
            545 => {
                let filename = guest.string(args[2]).unwrap_or_default();
                self.rust.save_goal_fuzzy_logic(handle, &filename);
                0
            }
            547 => {
                self.rust.free_goal_state(handle);
                0
            }
            566 => {
                self.rust.mutate_goal_fuzzy_logic(handle, f32_word(args[2]));
                0
            }
            571 => {
                self.rust.remove_from_avoid_goals(handle, args[2]);
                0
            }
            573 => {
                self.rust
                    .set_avoid_goal_time(handle, args[2], f32_word(args[3]));
                0
            }
            // Move.
            548 => {
                self.rust.reset_move_state(handle);
                0
            }
            551 => {
                self.rust.reset_avoid_reach(handle);
                0
            }
            552 => {
                self.rust.reset_last_avoid_reach(handle);
                0
            }
            556 => {
                self.rust.free_move_state(handle);
                0
            }
            557 => {
                if let Some(at) = guest.offset(args[2]) {
                    let initmove = InitMove {
                        origin: guest.vec3_at(at),
                        velocity: guest.vec3_at(at + 12),
                        viewoffset: guest.vec3_at(at + 24),
                        entitynum: guest.read_i32(at + 36),
                        client: guest.read_i32(at + 40),
                        thinktime: guest.read_f32(at + 44),
                        presencetype: guest.read_i32(at + 48),
                        viewangles: guest.vec3_at(at + 52),
                        or_moveflags: guest.read_i32(at + 64),
                    };
                    self.rust.init_move_state(handle, &initmove);
                }
                0
            }
            574 => {
                let origin = guest.vec3(args[2]);
                self.rust
                    .add_avoid_spot(handle, origin, f32_word(args[3]), args[4]);
                0
            }
            // Weapon.
            558 => {
                let inventory = guest.inventory(args[2]);
                self.rust.choose_best_fight_weapon(handle, &inventory)
            }
            559 => {
                if let Some(info) = self.rust.get_weapon_info(handle, args[2]) {
                    write_weapon_info(&mut guest, args[3], &info);
                } else {
                    guest.zero(args[3], 552);
                }
                0
            }
            562 => {
                self.rust.free_weapon_state(handle);
                0
            }
            563 => {
                self.rust.reset_weapon_state(handle);
                0
            }
            _ => return Err(DispatchError::Uncovered { trap }),
        };
        Ok(value)
    }
}

#[derive(Clone, Copy)]
enum HandleKind {
    Chat,
    Goal,
    Move,
    Weapon,
}

fn write_weapon_info(guest: &mut Guest, word: i32, info: &crate::weapon::WeaponInfo) {
    let Some(at) = guest.offset(word) else {
        return;
    };
    guest.zero(word, 552);
    guest.write_i32(at, i32::from(info.valid));
    guest.write_i32(at + 4, info.number);
    guest.write_string((at + 8) as i32, &info.name, 80);
    guest.write_string((at + 88) as i32, &info.model, 80);
    guest.write_i32(at + 168, info.level);
    guest.write_i32(at + 172, info.weaponindex);
    guest.write_i32(at + 176, info.flags);
    guest.write_string((at + 180) as i32, &info.projectile, 80);
    guest.write_i32(at + 260, info.numprojectiles);
    guest.write_f32(at + 264, info.hspread);
    guest.write_f32(at + 268, info.vspread);
    guest.write_f32(at + 272, info.speed);
    guest.write_f32(at + 276, info.acceleration);
    guest.write_vec3_at(at + 280, info.recoil);
    guest.write_vec3_at(at + 292, info.offset);
    guest.write_vec3_at(at + 304, info.angleoffset);
    guest.write_f32(at + 316, info.extrazvelocity);
    guest.write_i32(at + 320, info.ammoamount);
    guest.write_i32(at + 324, info.ammoindex);
    guest.write_f32(at + 328, info.activate);
    guest.write_f32(at + 332, info.reload);
    guest.write_f32(at + 336, info.spinup);
    guest.write_f32(at + 340, info.spindown);
    let proj = at + 344;
    guest.write_string(proj as i32, &info.proj.name, 80);
    guest.write_string((proj + 80) as i32, &info.proj.model, 80);
    guest.write_i32(proj + 160, info.proj.flags);
    guest.write_f32(proj + 164, info.proj.gravity);
    guest.write_i32(proj + 168, info.proj.damage);
    guest.write_f32(proj + 172, info.proj.radius);
    guest.write_i32(proj + 176, info.proj.visdamage);
    guest.write_i32(proj + 180, info.proj.damagetype);
    guest.write_i32(proj + 184, info.proj.healthinc);
    guest.write_f32(proj + 188, info.proj.push);
    guest.write_f32(proj + 192, info.proj.detonation);
    guest.write_f32(proj + 196, info.proj.bounce);
    guest.write_f32(proj + 200, info.proj.bouncefric);
    guest.write_f32(proj + 204, info.proj.bouncestop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::HostTrace;
    use alloc::collections::BTreeMap;

    #[derive(Default)]
    struct FakeHost {
        files: BTreeMap<String, Vec<u8>>,
    }

    impl script::FileLoader for FakeHost {
        fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
            self.files.get(filename).cloned()
        }
    }

    impl BotHost for FakeHost {
        fn trace(
            &mut self,
            _start: Vec3,
            _mins: Option<Vec3>,
            _maxs: Option<Vec3>,
            end: Vec3,
            _pass: i32,
            _mask: i32,
        ) -> HostTrace {
            HostTrace {
                fraction: 1.0,
                end_pos: end,
                ..HostTrace::default()
            }
        }
        fn entity_trace(
            &mut self,
            start: Vec3,
            mins: Option<Vec3>,
            maxs: Option<Vec3>,
            end: Vec3,
            pass: i32,
            mask: i32,
        ) -> HostTrace {
            self.trace(start, mins, maxs, end, pass, mask)
        }
        fn point_contents(&mut self, _point: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _p1: Vec3, _p2: Vec3) -> bool {
            true
        }
        fn bsp_entity_data(&mut self) -> Vec<u8> {
            Vec::new()
        }
        fn model_bounds(&mut self, _model: i32, _angles: Vec3) -> (Vec3, Vec3, Vec3) {
            ([0.0; 3], [0.0; 3], [0.0; 3])
        }
        fn client_command(&mut self, _client: i32, _command: &str) {}
    }

    #[derive(Default)]
    struct FakeC {
        traps: Vec<i32>,
        next_handle: i32,
        lifecycle: usize,
    }

    impl CBackend for FakeC {
        fn trap(&mut self, args: &[i32; 16], _guest: &mut [u8]) -> DispatchAnswer {
            self.traps.push(args[0]);
            // Alloc traps answer a fresh C handle.
            let value = if matches!(args[0], 500 | 507 | 546 | 555 | 561) {
                self.next_handle += 1;
                self.next_handle
            } else {
                0
            };
            DispatchAnswer {
                value,
                client_commands: Vec::new(),
            }
        }
        fn setup(&mut self) -> DispatchAnswer {
            self.lifecycle += 1;
            DispatchAnswer::default()
        }
        fn shutdown(&mut self) -> DispatchAnswer {
            self.lifecycle += 1;
            DispatchAnswer::default()
        }
        fn load_map(&mut self, _name: &str) -> DispatchAnswer {
            self.lifecycle += 1;
            DispatchAnswer::default()
        }
        fn spoil_goal(&mut self, _handle: i32) {}
    }

    fn args(trap: i32, rest: &[i32]) -> [i32; 16] {
        let mut args = [0; 16];
        args[0] = trap;
        args[1..1 + rest.len()].copy_from_slice(rest);
        args
    }

    #[test]
    fn coverage_counts_every_botlib_trap() {
        // 137 BOTLIB traps in the table: 200-211, 300-318,
        // 400-423, 500-581.
        let mut counts = [0; 5];
        for trap in (200..=211)
            .chain(300..=318)
            .chain(400..=423)
            .chain(500..=581)
        {
            counts[match trap_coverage(trap) {
                Coverage::World => 0,
                Coverage::PerSlot => 1,
                Coverage::Character => 2,
                Coverage::PcParser => 3,
                Coverage::Uncovered => 4,
            }] += 1;
        }
        // 209-211 are host-answered, never dispatched here.
        assert_eq!(counts[4], 3);
        assert_eq!(counts.iter().sum::<i32>(), 137);
        assert_eq!(counts[3], 5, "PC parser family");
    }

    #[test]
    fn all_rust_assignment_never_calls_c_backend() {
        // C botlib deletion negative test: product
        // assignment answers lifecycle, world, and
        // character traps from Rust alone. Only PC
        // parser traps may reach the backend, where
        // rust/script settles them.
        let mut dispatch = BotDispatch::new(BotLibInstance::default(), vec![true; 64]);
        let mut host = FakeHost::default();
        let mut c = FakeC::default();
        let mut guest = vec![0u8; 65536];
        dispatch.setup(&mut host, &mut c);
        dispatch.load_map(&mut host, &mut c, "maps/x.bsp");
        guest[1024..1024 + 12].copy_from_slice(b"bots/x_c.c\0\0");
        let character = dispatch
            .trap(
                &mut host,
                &mut c,
                &args(500, &[1024, word_f32(4.0)]),
                &mut guest,
            )
            .unwrap()
            .value;
        dispatch
            .trap(&mut host, &mut c, &args(501, &[character]), &mut guest)
            .unwrap();
        dispatch.shutdown(&mut c);
        assert_eq!(c.lifecycle, 0);
        assert!(c.traps.is_empty(), "C traps called: {:?}", c.traps);
    }

    #[test]
    fn ea_routes_by_client_and_handles_by_owner() {
        let mut dispatch = BotDispatch::new(BotLibInstance::default(), vec![false, true]);
        let mut host = FakeHost::default();
        let mut c = FakeC::default();
        let mut guest = vec![0u8; 65536];
        // EA attack for client 1 (rust) and client 0 (C).
        dispatch
            .trap(&mut host, &mut c, &args(406, &[1]), &mut guest)
            .unwrap();
        dispatch
            .trap(&mut host, &mut c, &args(406, &[0]), &mut guest)
            .unwrap();
        assert_eq!(dispatch.stats().rust_served, 1);
        assert_eq!(dispatch.stats().c_served, 1);
        assert_eq!(c.traps, vec![406]);
        // Setup sequence for rust client 1: character load fans
        // out, goal alloc binds and allocates in Rust.
        guest[1024..1024 + 12].copy_from_slice(b"bots/x_c.c\0\0");
        let character = dispatch
            .trap(
                &mut host,
                &mut c,
                &args(500, &[1024, word_f32(4.0)]),
                &mut guest,
            )
            .unwrap()
            .value;
        assert_ne!(character, 0);
        let goal = dispatch
            .trap(&mut host, &mut c, &args(546, &[1]), &mut guest)
            .unwrap()
            .value;
        assert_ne!(goal, 0);
        // Goal trap on the rust handle stays in Rust.
        let c_before = c.traps.len();
        dispatch
            .trap(&mut host, &mut c, &args(529, &[goal]), &mut guest)
            .unwrap();
        assert_eq!(c.traps.len(), c_before);
        // Console queue: next returns the message handle, the
        // guest removes by it, and the queue drains.
        let chat = dispatch
            .trap(&mut host, &mut c, &args(507, &[]), &mut guest)
            .unwrap()
            .value;
        assert_ne!(chat, 0);
        guest[2048..2048 + 6].copy_from_slice(b"hello\0");
        for _ in 0..2 {
            dispatch
                .trap(&mut host, &mut c, &args(509, &[chat, 1, 2048]), &mut guest)
                .unwrap();
        }
        let mut drained = Vec::new();
        loop {
            let handle = dispatch
                .trap(&mut host, &mut c, &args(511, &[chat, 4096]), &mut guest)
                .unwrap()
                .value;
            if handle == 0 {
                break;
            }
            drained.push(handle);
            dispatch
                .trap(&mut host, &mut c, &args(510, &[chat, handle]), &mut guest)
                .unwrap();
            assert!(drained.len() <= 2, "console queue does not drain");
        }
        assert_eq!(drained, vec![1, 2]);
        // Camp-spot iteration ends at 0, not -1.
        assert_eq!(
            dispatch
                .trap(&mut host, &mut c, &args(567, &[0, 4096]), &mut guest)
                .unwrap()
                .value,
            0
        );
        // Bad handle fails loudly, never falls back.
        assert_eq!(
            dispatch.trap(&mut host, &mut c, &args(529, &[99]), &mut guest),
            Err(DispatchError::BadHandle {
                trap: 529,
                handle: 99
            })
        );
        // Uncovered trap fails loudly.
        assert_eq!(
            dispatch.trap(&mut host, &mut c, &args(999, &[]), &mut guest),
            Err(DispatchError::Uncovered { trap: 999 })
        );
    }

    #[test]
    fn trap_with_memory_shares_guest_buffer_without_aliasing() {
        struct SharedGuestHost {
            guest: Vec<u8>,
            contents_queries: usize,
        }
        impl script::FileLoader for SharedGuestHost {
            fn load(&mut self, _filename: &str) -> Option<Vec<u8>> {
                None
            }
        }
        impl BotHost for SharedGuestHost {
            fn trace(
                &mut self,
                _start: Vec3,
                _mins: Option<Vec3>,
                _maxs: Option<Vec3>,
                end: Vec3,
                _pass: i32,
                _mask: i32,
            ) -> HostTrace {
                // Read guest memory during a host query without aliasing.
                let _ = self.guest[0];
                HostTrace {
                    fraction: 1.0,
                    end_pos: end,
                    ..HostTrace::default()
                }
            }
            fn entity_trace(
                &mut self,
                start: Vec3,
                mins: Option<Vec3>,
                maxs: Option<Vec3>,
                end: Vec3,
                pass: i32,
                mask: i32,
            ) -> HostTrace {
                self.trace(start, mins, maxs, end, pass, mask)
            }
            fn point_contents(&mut self, _point: Vec3) -> i32 {
                self.contents_queries += 1;
                // Read a sentinel byte directly from the shared guest buffer.
                i32::from(self.guest[64])
            }
            fn in_pvs(&mut self, _p1: Vec3, _p2: Vec3) -> bool {
                true
            }
            fn bsp_entity_data(&mut self) -> Vec<u8> {
                Vec::new()
            }
            fn model_bounds(&mut self, _model: i32, _angles: Vec3) -> (Vec3, Vec3, Vec3) {
                ([0.0; 3], [0.0; 3], [0.0; 3])
            }
            fn client_command(&mut self, _client: i32, _command: &str) {}
        }
        impl BotTrapMemory for SharedGuestHost {
            fn guest_data(&mut self) -> &mut [u8] {
                &mut self.guest
            }
        }

        let mut dispatch = BotDispatch::new(BotLibInstance::default(), vec![true; 64]);
        let mut c = FakeC::default();
        let mut host = SharedGuestHost {
            guest: vec![0u8; 4096],
            contents_queries: 0,
        };
        host.guest[64] = 0x20;
        // Write point [1.0, 2.0, 3.0] at offset 128 and invoke trap 309
        // (AAS_POINT_CONTENTS), which reads guest[128..140] then calls
        // host.point_contents (reading guest[64]).
        for (i, v) in [1.0f32, 2.0, 3.0].iter().enumerate() {
            host.guest[128 + i * 4..132 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let ans = dispatch
            .trap_with_memory(&mut host, &mut c, &args(309, &[128]))
            .unwrap();
        assert_eq!(ans.value, 0x20);
        assert_eq!(host.contents_queries, 1);
    }
}
