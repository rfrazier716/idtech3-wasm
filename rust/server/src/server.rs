//! The server's domain state in one owner: seats, configstrings, the
//! reliable-command outbox, the snapshot ring, entity sectors,
//! per-entity server data, and the connectionless lobby. The decision
//! modules around this file become pieces `Server` calls directly
//! instead of C calling them through seams (M3.2-M3.9 fill the
//! behavior; this is the M3.1 skeleton they build against).
//!
//! Game entities and player states are not here: they stay in guest
//! memory where `LocateGameData` puts them, and the host reads them
//! through `abi` views. What lives here is what C kept outside the
//! guest, indexed by seat or entity number. Nothing mirrors
//! `client_t`/`svs` field by field.

use alloc::vec::Vec;

use crate::bulletin::Bulletin;
use crate::lobby::Lobby;
use crate::outbox::Outbox;
use crate::sectors::Sectors;

/// Where a seat is in its lifecycle. The transitions, and everything
/// else a seat carries, are M3.2's design; these are the states the
/// plan names (free, zombie, connected, primed, active).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeatState {
    #[default]
    Free,
    Zombie,
    Connected,
    Primed,
    Active,
}

/// One seat slot. Minimal placeholder until M3.2 designs the seat;
/// seats are named by index into [`Server::seats`] everywhere, never
/// by reference held across a game call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeatSlot {
    state: SeatState,
}

impl SeatSlot {
    /// A free slot.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> SeatState {
        self.state
    }

    pub fn set_state(&mut self, state: SeatState) {
        self.state = state;
    }
}

/// Per-entity server data C kept outside the guest: link state, sector
/// filing, snapshot bookkeeping. Minimal placeholder until M3.3 (world)
/// and M3.6 (snapshots) design it; indexed by entity number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntityData {
    /// The entity is linked into the world (M3.3 owns the meaning).
    pub linked: bool,
}

/// One kept snapshot frame's identity. Placeholder until M3.6 designs
/// what the ring actually retains for delta encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotFrame {
    pub number: i32,
    pub time: i32,
}

/// The snapshot ring: frames kept so later snapshots can delta against
/// them. M3.6 owns retention and contents; the skeleton only holds the
/// frames in order.
#[derive(Clone, Debug, Default)]
pub struct SnapshotRing {
    frames: Vec<SnapshotFrame>,
}

impl SnapshotRing {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn frames(&self) -> &[SnapshotFrame] {
        &self.frames
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

/// The domain state of one server. Constructed empty; spawn (M3.10)
/// sizes the seat and entity arrays and resets the sectors for the
/// map's world box.
#[derive(Default)]
pub struct Server {
    lobby: Lobby,
    /// Configstrings: what clients are told, and what each seat is owed.
    bulletin: Bulletin,
    /// Reliable server commands, per seat.
    outbox: Outbox,
    snapshots: SnapshotRing,
    /// The sector index of the current map; empty until spawn resets it
    /// for the world box.
    sectors: Sectors,
    seats: Vec<SeatSlot>,
    entities: Vec<EntityData>,
}

impl Server {
    /// An empty server: no seats, no entities, no map.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lobby(&self) -> &Lobby {
        &self.lobby
    }

    pub fn lobby_mut(&mut self) -> &mut Lobby {
        &mut self.lobby
    }

    pub fn bulletin(&self) -> &Bulletin {
        &self.bulletin
    }

    pub fn bulletin_mut(&mut self) -> &mut Bulletin {
        &mut self.bulletin
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    pub fn outbox_mut(&mut self) -> &mut Outbox {
        &mut self.outbox
    }

    pub fn snapshots(&self) -> &SnapshotRing {
        &self.snapshots
    }

    pub fn snapshots_mut(&mut self) -> &mut SnapshotRing {
        &mut self.snapshots
    }

    pub fn sectors(&self) -> &Sectors {
        &self.sectors
    }

    pub fn sectors_mut(&mut self) -> &mut Sectors {
        &mut self.sectors
    }

    /// Seat slots by index; the index is the client number.
    pub fn seats(&self) -> &[SeatSlot] {
        &self.seats
    }

    pub fn seats_mut(&mut self) -> &mut [SeatSlot] {
        &mut self.seats
    }

    /// Per-entity server data by entity number.
    pub fn entities(&self) -> &[EntityData] {
        &self.entities
    }

    pub fn entities_mut(&mut self) -> &mut [EntityData] {
        &mut self.entities
    }

    /// Sizes the seat and entity arrays, new slots free and unlinked.
    /// Spawn and `SV_ChangeMaxClients` (M3.10) decide when; shrinking
    /// past a live seat is the caller's problem to refuse first.
    pub fn resize(&mut self, seats: usize, entities: usize) {
        self.seats.resize(seats, SeatSlot::new());
        self.entities.resize(entities, EntityData::default());
    }
}
