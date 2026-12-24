//! Domain half of spawn/lifecycle (M3.10 scaffold):
//! level clear, max-clients bound/change, baselines.
//! Host sequencing is `runtime::server_host::lifecycle`;
//! these are the pure domain steps it calls, in C's order
//! (sv_init.c). Bodies are `todo!()` naming the fill.

use alloc::vec::Vec;

use crate::server::Server;
use crate::world::GuestEntities;

/// How `SV_BoundMaxClients` settled (sv_init.c:346):
/// the latched value clamped to `[minimum, MAX_CLIENTS]`,
/// with the cvar write C makes when it changes value.
/// The write rides back as a value; the host performs it
/// with the sequence's other cvar writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundMaxClients {
    pub clients: i32,
    pub write: Option<i32>,
}

impl Server {
    /// `SV_ClearServer` (sv_init.c:479): configstrings
    /// wiped, per-level state zeroed (clocks' map half,
    /// sectors, entity data, baselines), seats and lobby
    /// kept. M3.10 scaffold.
    pub fn clear_level(&mut self) {
        todo!("M3.10 fill: SV_ClearServer")
    }

    /// `SV_Startup`'s domain half (sv_init.c:370): bound
    /// max clients at 1, size seats and the snapshot
    /// ring (dedicated seats*32*256, local seats*4*256),
    /// outbox cleared. Already-initialized is the
    /// caller's `RaiseFatal` (sv_init.c:372), judged
    /// from host spawn state. M3.10 scaffold.
    pub fn startup(&mut self, _max_clients: i32, _dedicated: bool) -> BoundMaxClients {
        todo!("M3.10 fill: SV_Startup domain half")
    }

    /// `SV_ChangeMaxClients` (sv_init.c:405): never
    /// below highest connected seat + 1; connected seats
    /// carried by index, others zeroed (outbox cleared
    /// for seats not carried); ring resized. Returns
    /// the settled bound. M3.10 scaffold.
    pub fn change_max_clients(&mut self, _max_clients: i32, _dedicated: bool) -> BoundMaxClients {
        todo!("M3.10 fill: SV_ChangeMaxClients")
    }

    /// `SV_CreateBaseline` (sv_init.c:321): linked
    /// entities from 1 up take their current guest state
    /// as baseline, `s.number` written back. M3.10
    /// scaffold.
    pub fn create_baselines(&mut self, _guest: &mut GuestEntities<'_>) {
        todo!("M3.10 fill: SV_CreateBaseline")
    }

    /// Shutdown teardown domain half (sv_init.c:881-896):
    /// clear level, free every seat, lobby cleared.
    /// M3.10 scaffold.
    pub fn clear_all(&mut self) {
        todo!("M3.10 fill: shutdown teardown")
    }

    /// Seat indexes at or past `CS_CONNECTED`, in order:
    /// the reconnect and final-message walks
    /// (sv_init.c:633, :842). M3.10 scaffold.
    pub fn connected_seats(&self) -> Vec<usize> {
        todo!("M3.10 fill: connected seat walk")
    }
}

#[cfg(test)]
mod tests {
    // Acceptance tests for the M3.10 fill, ignored with
    // assertions sketched; the fill removes #[ignore].

    #[test]
    #[ignore = "M3.10 fill: clear level keeps seats"]
    fn clear_level_wipes_level_not_seats() {
        // Configstrings empty, map clock zero, sectors
        // and entity data cleared; connected seat state,
        // userinfo, and lobby entries survive.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: bound and change max clients"]
    fn bound_and_change_max_clients() {
        // Bound clamps to [minimum, MAX_CLIENTS] with a
        // write only on change; change carries connected
        // seats by index, zeroes the rest, resizes ring.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: baselines from guest"]
    fn baselines_take_linked_guest_state() {
        // Linked entities from 1 up: baseline equals
        // guest state, s.number fixed; unlinked and
        // entity 0 untouched.
        todo!("M3.10 fill")
    }
}
