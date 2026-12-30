//! [`ServerState`]: everything the typed server host owns, and the
//! capability contexts implemented over it. It is one owned value
//! (`'static`), so `ServerCtx::legacy` can lend it to the qagame
//! adapter as `dyn Any` and the adapter can downcast it; a game crate
//! cannot name this type and so cannot.
//!
//! Scaffold: the entity store, the command under consideration, the
//! console queue and the log are real; every body marked `S2 fill`
//! moves here from `runtime::server_host` (traps.rs answers each of
//! these as a trap today) over `server::Server`, `collision` and the
//! console.

use alloc::vec::Vec;
use core::any::Any;

use abi::{DEFAULT_ENTITY_CAPACITY, EntityNum, UserCmd};
use contracts::{
    Audience, Clock, Commands, CvarFlags, CvarHandle, CvarRead, Cvars, Entity, GameFault, Log, Net,
    PlayerWords, RealTime, Seat, ServerCapabilities, TraceRequest, TraceResult, Vec3, Vfs, World,
};

/// The typed server host's state.
pub struct ServerState {
    /// The server domain: seats, bulletin (configstrings), sectors,
    /// usercmds, clocks. Capability bodies read and write it (fill).
    #[allow(dead_code)] // S2 fill: every Net and World body reads it
    pub(super) server: server::Server,
    /// The entity store, dense by entity number; capacity is a runtime
    /// value (rust/README.md, Interfaces).
    entities: Vec<Entity>,
    /// Entities in use (`sv.num_entities`).
    entity_count: u32,
    /// Player states, dense by seat.
    players: Vec<PlayerWords>,
    /// The tokenized command the game is handling.
    argv: Vec<Vec<u8>>,
    /// Console text the game queued, run after the entry point.
    queued_commands: Vec<u8>,
    /// Lines the game printed during the current entry point.
    printed: Vec<Vec<u8>>,
    /// Seats a capability call dropped; their disconnect runs after the
    /// entry point returns (`ServerHost::call`).
    deferred_disconnects: Vec<Seat>,
}

impl Default for ServerState {
    fn default() -> Self {
        Self::new()
    }
}

impl ServerState {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_ENTITY_CAPACITY, 0)
    }

    /// A state with `entities` entity slots and `seats` player slots.
    pub fn with_capacity(entities: u32, seats: u32) -> Self {
        ServerState {
            server: server::Server::new(),
            entities: alloc::vec![Entity::default(); entities as usize],
            entity_count: 0,
            players: alloc::vec![PlayerWords::zeroed(); seats as usize],
            argv: Vec::new(),
            queued_commands: Vec::new(),
            printed: Vec::new(),
            deferred_disconnects: Vec::new(),
        }
    }

    pub fn entity_count(&self) -> u32 {
        self.entity_count
    }

    pub fn entity(&self, num: EntityNum) -> Option<&Entity> {
        self.entities.get(num.index())
    }

    pub fn player(&self, seat: Seat) -> Option<&PlayerWords> {
        self.players.get(seat.index())
    }

    /// Takes the console text the game queued.
    pub fn take_queued_commands(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.queued_commands)
    }

    /// Takes the lines the game printed.
    pub fn take_printed(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.printed)
    }

    pub(super) fn set_argv(&mut self, argv: &[&[u8]]) {
        self.argv = argv.iter().map(|arg| arg.to_vec()).collect();
    }

    pub(super) fn next_deferred_disconnect(&mut self) -> Option<Seat> {
        if self.deferred_disconnects.is_empty() {
            None
        } else {
            Some(self.deferred_disconnects.remove(0))
        }
    }
}

fn out_of_range(what: &str, raw: usize) -> GameFault {
    GameFault::Drop(alloc::format!("{what} {raw} out of range"))
}

impl ServerCapabilities for ServerState {
    fn world(&mut self) -> &mut dyn World {
        self
    }
    fn net(&mut self) -> &mut dyn Net {
        self
    }
    fn cvars(&mut self) -> &mut dyn Cvars {
        self
    }
    fn commands(&mut self) -> &mut dyn Commands {
        self
    }
    fn vfs(&mut self) -> &mut dyn Vfs {
        self
    }
    fn clock(&mut self) -> &mut dyn Clock {
        self
    }
    fn log(&mut self) -> &mut dyn Log {
        self
    }
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

impl World for ServerState {
    fn set_entity_count(&mut self, count: u32) -> Result<(), GameFault> {
        if count as usize > self.entities.len() {
            return Err(out_of_range("entity count", count as usize));
        }
        self.entity_count = count;
        Ok(())
    }

    fn set_entity(&mut self, num: EntityNum, entity: &Entity) -> Result<(), GameFault> {
        let slot = self
            .entities
            .get_mut(num.index())
            .ok_or_else(|| out_of_range("entity", num.index()))?;
        *slot = *entity;
        Ok(())
    }

    fn set_player(&mut self, seat: Seat, state: &PlayerWords) -> Result<(), GameFault> {
        let slot = self
            .players
            .get_mut(seat.index())
            .ok_or_else(|| out_of_range("seat", seat.index()))?;
        *slot = *state;
        Ok(())
    }

    fn link(&mut self, _num: EntityNum) -> Result<(), GameFault> {
        todo!("S2 fill: SV_LinkEntity over server sectors (traps.rs G_LINKENTITY)")
    }

    fn unlink(&mut self, _num: EntityNum) -> Result<(), GameFault> {
        todo!("S2 fill: SV_UnlinkEntity (traps.rs G_UNLINKENTITY)")
    }

    fn set_brush_model(&mut self, _num: EntityNum, _name: &[u8]) -> Result<(), GameFault> {
        todo!("S2 fill: inline model bounds from the collision map, then link")
    }

    fn entities_in_box(&mut self, _mins: Vec3, _maxs: Vec3) -> Vec<EntityNum> {
        todo!("S2 fill: area query over server sectors (traps.rs G_ENTITIES_IN_BOX)")
    }

    fn trace(&mut self, _request: &TraceRequest) -> TraceResult {
        todo!("S2 fill: world plus entity clip (traps.rs G_TRACE)")
    }

    fn point_contents(&mut self, _point: Vec3, _pass_entity: Option<EntityNum>) -> i32 {
        todo!("S2 fill: traps.rs G_POINT_CONTENTS")
    }

    fn entity_contact(
        &mut self,
        _mins: Vec3,
        _maxs: Vec3,
        _num: EntityNum,
        _capsule: bool,
    ) -> bool {
        todo!("S2 fill: traps.rs G_ENTITY_CONTACT")
    }

    fn in_pvs(&mut self, _a: Vec3, _b: Vec3, _ignore_portals: bool) -> bool {
        todo!("S2 fill: traps.rs G_IN_PVS")
    }

    fn set_area_portal(&mut self, _num: EntityNum, _open: bool) -> Result<(), GameFault> {
        todo!("S2 fill: traps.rs G_ADJUST_AREA_PORTAL_STATE")
    }

    fn areas_connected(&mut self, _a: i32, _b: i32) -> bool {
        todo!("S2 fill: traps.rs G_AREAS_CONNECTED")
    }

    fn map_entities(&self) -> &[u8] {
        todo!("S2 fill: the entity lump spawn installs (ServerHost::set_entity_parse today)")
    }
}

impl Net for ServerState {
    fn set_configstring(&mut self, _index: u32, _text: &[u8]) -> Result<(), GameFault> {
        todo!("S2 fill: bulletin post; overflow drops become deferred disconnects")
    }

    fn configstring(&self, _index: u32) -> Result<&[u8], GameFault> {
        todo!("S2 fill: bulletin read (traps.rs G_GET_CONFIGSTRING)")
    }

    fn send_command(&mut self, _to: Audience, _text: &[u8]) -> Result<(), GameFault> {
        todo!("S2 fill: reliable post; overflow drops become deferred disconnects")
    }

    fn usercmd(&self, _seat: Seat) -> UserCmd {
        todo!("S2 fill: the seat's last usercmd (traps.rs G_GET_USERCMD)")
    }

    fn userinfo(&self, _seat: Seat) -> &[u8] {
        todo!("S2 fill: seat userinfo (traps.rs G_GET_USERINFO)")
    }

    fn set_userinfo(&mut self, _seat: Seat, _text: &[u8]) -> Result<(), GameFault> {
        todo!("S2 fill: traps.rs G_SET_USERINFO")
    }
}

impl Cvars for ServerState {
    fn register(&mut self, _name: &[u8], _default: &[u8], _flags: CvarFlags) -> CvarHandle {
        todo!("S2 fill: the console moves here from runtime (cvars.rs)")
    }

    fn read(&self, _handle: CvarHandle) -> CvarRead<'_> {
        todo!("S2 fill: cvars.rs GuestCopy as a typed read")
    }

    fn set(&mut self, _name: &[u8], _value: &[u8]) {
        todo!("S2 fill: traps.rs G_CVAR_SET")
    }

    fn integer(&self, _name: &[u8]) -> i32 {
        todo!("S2 fill: traps.rs G_CVAR_VARIABLE_INTEGER_VALUE")
    }

    fn string(&self, _name: &[u8]) -> Option<&[u8]> {
        todo!("S2 fill: traps.rs G_CVAR_VARIABLE_STRING_BUFFER")
    }

    fn serverinfo(&self) -> Vec<u8> {
        todo!("S2 fill: Cvar_InfoString(CVAR_SERVERINFO)")
    }
}

impl Commands for ServerState {
    fn argc(&self) -> usize {
        self.argv.len()
    }

    fn argv(&self, n: usize) -> &[u8] {
        self.argv.get(n).map(Vec::as_slice).unwrap_or(&[])
    }

    fn queue(&mut self, text: &[u8]) {
        self.queued_commands.extend_from_slice(text);
        if text.last() != Some(&b'\n') {
            self.queued_commands.push(b'\n');
        }
    }
}

impl Vfs for ServerState {
    fn read(&mut self, _path: &[u8]) -> Option<Vec<u8>> {
        todo!(
            "S2 fill: host services fs read (Engine::fs_open_read/fs_read today), marks the pak referenced"
        )
    }

    fn list(&mut self, _dir: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        todo!("S2 fill: host services file list (Engine::fs_file_list today)")
    }
}

impl Clock for ServerState {
    fn milliseconds(&mut self) -> i32 {
        todo!("S2 fill: host services clock (Engine::milliseconds today)")
    }

    fn real_time(&mut self) -> RealTime {
        todo!("S2 fill: host services calendar time (traps.rs G_REAL_TIME)")
    }
}

impl Log for ServerState {
    fn print(&mut self, text: &[u8]) {
        self.printed.push(text.to_vec());
    }
}

#[allow(dead_code)] // S2 fill: Net posts schedule deferred disconnects
impl ServerState {
    pub(super) fn defer_disconnect(&mut self, seat: Seat) {
        self.deferred_disconnects.push(seat);
    }
}
