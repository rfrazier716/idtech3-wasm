//! Domain half of spawn/lifecycle (M3.10): level clear,
//! max-clients bound/change, baselines. Host sequencing is
//! `runtime::server_host::lifecycle`; these are the pure
//! domain steps it calls, in C's order (sv_init.c).

use alloc::vec::Vec;
use game_api::WorldEntities;

use crate::server::{EntityData, SeatSlot, SeatState, Server};

/// `MAX_CLIENTS` (q_shared.h:64): the bound's ceiling.
const MAX_CLIENTS: i32 = 64;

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

/// `SV_BoundMaxClients(minimum)` over a plain latched
/// value: clamp, and name the write when clamping moved
/// it (sv_init.c:352-356).
fn bound(max_clients: i32, minimum: i32) -> BoundMaxClients {
    let clients = max_clients.clamp(minimum, MAX_CLIENTS);
    BoundMaxClients {
        clients,
        write: (clients != max_clients).then_some(clients),
    }
}

impl Server {
    /// `SV_ClearServer` (sv_init.c:479): configstrings
    /// wiped, per-level state zeroed (clocks' map half,
    /// entity data including baselines), seats and lobby
    /// kept. The sector index is the world clear's
    /// (`SV_ClearWorld`, host stage InitGame), not this
    /// memset's: `sv.svEntities` is in `sv`, the sectors
    /// are not. What clients are owed survives the wipe,
    /// as it lives with the client in C.
    pub fn clear_level(&mut self) {
        self.bulletin_mut().wipe();
        let clocks = self.clocks_mut();
        clocks.map_time = 0;
        clocks.residual = 0;
        clocks.restart_at = 0;
        clocks.snapshot_counter = 0;
        for entity in self.entities_mut() {
            *entity = EntityData::default();
        }
    }

    /// `SV_Startup`'s domain half (sv_init.c:370): bound
    /// max clients at 1, size seats and the snapshot
    /// ring (dedicated seats*32*256, local seats*4*256),
    /// outbox cleared. Already-initialized is the
    /// caller's `RaiseFatal` (sv_init.c:372), judged
    /// from host spawn state.
    pub fn startup(&mut self, max_clients: i32, dedicated: bool) -> BoundMaxClients {
        let bound = bound(max_clients, 1);
        let entities = self.entities().len();
        self.resize(bound.clients as usize, entities);
        // A zeroed seat array keeps no command
        // (sv_init.c:377 outbox clear).
        self.outbox_mut().clear_all();
        self.resize_snapshot_entities(bound.clients as usize, dedicated);
        bound
    }

    /// `SV_ChangeMaxClients` (sv_init.c:405): never
    /// below highest connected seat + 1; connected seats
    /// carried by index, others zeroed (outbox cleared
    /// for seats not carried); ring resized. Returns
    /// the settled bound. When the bound is the seat
    /// count already in force, C returns before touching
    /// anything (sv_init.c:424), ring included.
    pub fn change_max_clients(&mut self, max_clients: i32, dedicated: bool) -> BoundMaxClients {
        // Highest connected seat + 1, at least 1
        // (sv_init.c:412-420).
        let count = self
            .seats()
            .iter()
            .rposition(|slot| slot.state >= SeatState::Connected)
            .map_or(1, |seat| seat as i32 + 1);
        let bound = bound(max_clients, count);
        if bound.clients as usize == self.seats().len() {
            return bound;
        }
        let old: Vec<SeatSlot> = self.seats().to_vec();
        let entities = self.entities().len();
        self.resize(bound.clients as usize, entities);
        let mut cleared = Vec::new();
        for (seat, slot) in self.seats_mut().iter_mut().enumerate() {
            // Carried only below `count` and connected
            // (sv_init.c:443-449); the rest zeroed.
            *slot = match old.get(seat) {
                Some(carried) if (seat as i32) < count && carried.state >= SeatState::Connected => {
                    carried.clone()
                }
                _ => SeatSlot::new(),
            };
            if slot.state < SeatState::Connected {
                cleared.push(seat);
            }
        }
        for seat in cleared {
            self.outbox_mut().clear(seat);
        }
        self.resize_snapshot_entities(bound.clients as usize, dedicated);
        bound
    }

    /// `SV_CreateBaseline` (sv_init.c:321): linked
    /// entities from 1 up take their current state as
    /// baseline, `s.number` written back. The walk is
    /// bounded by the world the game located
    /// (`sv.num_entities`) and by the domain array; an
    /// entity the domain has no slot for is skipped
    /// rather than grown into, as spawn sizes both.
    pub fn create_baselines(&mut self, world: &mut dyn WorldEntities) {
        for entity in self.entities_mut() {
            entity.baseline = crate::frame::NO_BASELINE;
        }
        let count = world.count().min(self.entities().len());
        for number in 1..count {
            if !world.is_linked(number) {
                continue;
            }
            world.set_number(number, number as i32);
            let state = world.entity_state(number);
            self.entities_mut()[number].baseline = state;
        }
    }

    /// Shutdown teardown domain half (sv_init.c:881-896):
    /// clear level, free every seat, lobby cleared. The
    /// `svs` memset also zeroes the server clock and
    /// heartbeat stamp; the seat array itself is freed
    /// in C and re-sized by the next startup, so it
    /// empties here.
    pub fn clear_all(&mut self) {
        self.clear_level();
        let entities = self.entities().len();
        self.resize(0, entities);
        self.outbox_mut().clear_all();
        self.lobby_mut().clear();
        let clocks = self.clocks_mut();
        clocks.server_time = 0;
        clocks.next_heartbeat = 0;
    }

    /// Seat indexes at or past `CS_CONNECTED`, in order:
    /// the reconnect and final-message walks
    /// (sv_init.c:633, :842).
    pub fn connected_seats(&self) -> Vec<usize> {
        self.seats()
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.state >= SeatState::Connected)
            .map(|(seat, _)| seat)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{EntityFields, GuestEntities, GuestLayout};

    fn server_with_seats(states: &[SeatState]) -> Server {
        let mut server = Server::new();
        server.resize(states.len(), 4);
        for (seat, state) in states.iter().enumerate() {
            server.seats_mut()[seat].state = *state;
            server.seats_mut()[seat].name = alloc::format!("seat{seat}").into_bytes();
        }
        server
    }

    #[test]
    fn clear_level_wipes_level_not_seats() {
        // Configstrings empty, map clock zero, entity
        // data cleared; connected seat state, userinfo,
        // and lobby entries survive.
        let mut server = server_with_seats(&[SeatState::Active, SeatState::Free]);
        server.seats_mut()[0].userinfo = b"\\name\\Tester".to_vec();
        server.clocks_mut().map_time = 5000;
        server.clocks_mut().server_time = 9000;
        server.clocks_mut().snapshot_counter = 7;
        server.entities_mut()[2].linked = true;
        server.entities_mut()[2].baseline[0] = abi::Word::from_i32(99);
        let readers = [crate::bulletin::Reader {
            standing: crate::bulletin::Standing::Present,
            hides_server_info: false,
        }];
        server
            .bulletin_mut()
            .post(1, b"cs1", true, &readers)
            .expect("post");
        assert_eq!(server.bulletin().entry(1), Ok(&b"cs1"[..]));

        server.clear_level();

        assert_eq!(server.bulletin().entry(1), Ok(&b""[..]));
        assert_eq!(server.clocks().map_time, 0);
        assert_eq!(server.clocks().snapshot_counter, 0);
        // svs.time is not the level's: it survives.
        assert_eq!(server.clocks().server_time, 9000);
        assert!(!server.entities()[2].linked);
        assert_eq!(server.entities()[2].baseline[0].as_i32(), 0);
        assert_eq!(server.seats()[0].state, SeatState::Active);
        assert_eq!(server.seats()[0].userinfo, b"\\name\\Tester");
        assert_eq!(server.connected_seats(), alloc::vec![0]);
    }

    #[test]
    fn bound_and_change_max_clients() {
        // Bound clamps to [minimum, MAX_CLIENTS] with a
        // write only on change; change carries connected
        // seats by index, zeroes the rest, resizes ring.
        let mut server = Server::new();
        let bound = server.startup(0, true);
        assert_eq!(bound.clients, 1);
        assert_eq!(bound.write, Some(1));
        assert_eq!(server.seats().len(), 1);
        assert_eq!(server.entity_ring().states.len(), 32 * 256);

        let bound = server.startup(100, false);
        assert_eq!(bound.clients, 64);
        assert_eq!(bound.write, Some(64));
        assert_eq!(server.entity_ring().states.len(), 64 * 4 * 256);

        // Seats 0 and 3 connected, latch shrinks to 2:
        // bound never below 4, seats carried, ring sized
        // for 4.
        let mut server = server_with_seats(&[
            SeatState::Active,
            SeatState::Zombie,
            SeatState::Free,
            SeatState::Connected,
            SeatState::Free,
        ]);
        let bound = server.change_max_clients(2, true);
        assert_eq!(bound.clients, 4);
        assert_eq!(bound.write, Some(4));
        assert_eq!(server.seats().len(), 4);
        assert_eq!(server.seats()[0].name, b"seat0");
        assert_eq!(server.seats()[3].name, b"seat3");
        // Zombie and free seats below the count zero.
        assert_eq!(server.seats()[1].state, SeatState::Free);
        assert!(server.seats()[1].name.is_empty());
        assert_eq!(server.entity_ring().states.len(), 4 * 32 * 256);

        // Same bound again: nothing moves.
        let bound = server.change_max_clients(4, true);
        assert_eq!(bound.clients, 4);
        assert_eq!(bound.write, None);
        assert_eq!(server.seats()[3].name, b"seat3");
    }

    #[test]
    fn baselines_take_linked_guest_state() {
        // Linked entities from 1 up: baseline equals
        // guest state, s.number fixed; unlinked and
        // entity 0 untouched.
        let mut server = Server::new();
        server.resize(2, 4);
        // Guest array: 4 entities, stride 516, fields at
        // the shared offsets.
        let mut memory = alloc::vec![0u8; 4 * 516];
        let put = |memory: &mut [u8], at: usize, value: i32| {
            memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        // Entity 0 linked (skipped), 1 linked, 2 unlinked,
        // 3 linked with a wrong s.number.
        for (number, linked) in [(0, 1), (1, 1), (2, 0), (3, 1)] {
            put(&mut memory, number * 516 + 416, linked);
            put(&mut memory, number * 516, 777);
            put(&mut memory, number * 516 + 4, 10 + number as i32);
        }
        let layout = GuestLayout {
            base: 0,
            stride: 516,
            count: 4,
            fields: EntityFields::SHARED,
        };
        {
            let mut guest = GuestEntities::new(&mut memory, layout);
            server.create_baselines(&mut guest);
        }

        assert_eq!(server.entities()[0].baseline[1].as_i32(), 0);
        assert_eq!(server.entities()[1].baseline[0].as_i32(), 1);
        assert_eq!(server.entities()[1].baseline[1].as_i32(), 11);
        assert_eq!(server.entities()[2].baseline[1].as_i32(), 0);
        assert_eq!(server.entities()[3].baseline[0].as_i32(), 3);
        assert_eq!(server.entities()[3].baseline[1].as_i32(), 13);
        // s.number written back in guest memory.
        let word = |at: usize| i32::from_le_bytes(memory[at..at + 4].try_into().unwrap());
        assert_eq!(word(516), 1);
        assert_eq!(word(2 * 516), 777);
        assert_eq!(word(3 * 516), 3);
    }

    #[test]
    fn baselines_work_on_native_world_with_zero_full_entity_copies() {
        use core::cell::Cell;
        use game_api::{EntityBody, EntityClip, EntitySnapshotMeta, NativeWorld, SharedEntity};

        struct CountingWorld {
            inner: NativeWorld,
            full_copies: Cell<usize>,
            linked_checks: Cell<usize>,
            state_reads: Cell<usize>,
        }
        impl WorldEntities for CountingWorld {
            fn count(&self) -> usize {
                self.inner.count()
            }
            fn entity(&self, number: usize) -> SharedEntity {
                self.full_copies.set(self.full_copies.get() + 1);
                self.inner.entity(number)
            }
            fn is_linked(&self, number: usize) -> bool {
                self.linked_checks.set(self.linked_checks.get() + 1);
                self.inner.is_linked(number)
            }
            fn sv_flags(&self, number: usize) -> i32 {
                self.inner.sv_flags(number)
            }
            fn abs_bounds(&self, number: usize) -> ([f32; 3], [f32; 3]) {
                self.inner.abs_bounds(number)
            }
            fn entity_body(&self, number: usize) -> EntityBody {
                self.inner.entity_body(number)
            }
            fn entity_clip(&self, number: usize) -> EntityClip {
                self.inner.entity_clip(number)
            }
            fn snapshot_meta(&self, number: usize) -> EntitySnapshotMeta {
                self.inner.snapshot_meta(number)
            }
            fn portal_fields(&self, number: usize) -> ([f32; 3], [f32; 3], i32) {
                self.inner.portal_fields(number)
            }
            fn entity_state(&self, number: usize) -> abi::EntityState {
                self.state_reads.set(self.state_reads.get() + 1);
                self.inner.entity_state(number)
            }
            fn set_linked(&mut self, number: usize, linked: bool) {
                self.inner.set_linked(number, linked);
            }
            fn bump_linkcount(&mut self, number: usize) {
                self.inner.bump_linkcount(number);
            }
            fn set_solid(&mut self, number: usize, solid: i32) {
                self.inner.set_solid(number, solid);
            }
            fn set_abs_box(&mut self, number: usize, absmin: [f32; 3], absmax: [f32; 3]) {
                self.inner.set_abs_box(number, absmin, absmax);
            }
            fn set_number(&mut self, number: usize, number_value: i32) {
                self.inner.set_number(number, number_value);
            }
            fn set_bounds(&mut self, number: usize, mins: [f32; 3], maxs: [f32; 3]) {
                self.inner.set_bounds(number, mins, maxs);
            }
            fn set_contents(&mut self, number: usize, contents: i32) {
                self.inner.set_contents(number, contents);
            }
            fn set_bmodel(&mut self, number: usize, bmodel: bool) {
                self.inner.set_bmodel(number, bmodel);
            }
            fn set_modelindex(&mut self, number: usize, modelindex: i32) {
                self.inner.set_modelindex(number, modelindex);
            }
            fn set_sv_flags(&mut self, number: usize, sv_flags: i32) {
                self.inner.set_sv_flags(number, sv_flags);
            }
            fn player_count(&self) -> usize {
                self.inner.player_count()
            }
            fn player_state(&self, seat: usize) -> abi::PlayerState {
                self.inner.player_state(seat)
            }
            fn write_player_ping(&mut self, seat: usize, ping: i32) {
                self.inner.write_player_ping(seat, ping);
            }
        }

        let mut server = Server::new();
        server.resize(2, 5);
        let mut native = NativeWorld::new(5, 2);
        native.entities[0].linked = true;
        native.entities[1].linked = true;
        native.entities[1].set_number(999);
        native.entities[1].state[1] = abi::Word::from_i32(42);
        native.entities[3].linked = true;
        native.entities[3].set_number(888);
        native.entities[3].state[1] = abi::Word::from_i32(99);
        let mut counting = CountingWorld {
            inner: native,
            full_copies: Cell::new(0),
            linked_checks: Cell::new(0),
            state_reads: Cell::new(0),
        };

        server.create_baselines(&mut counting);

        assert_eq!(counting.full_copies.get(), 0);
        assert_eq!(counting.linked_checks.get(), 4);
        assert_eq!(counting.state_reads.get(), 2);
        assert_eq!(server.entities()[1].baseline[0].as_i32(), 1);
        assert_eq!(server.entities()[1].baseline[1].as_i32(), 42);
        assert_eq!(server.entities()[2].baseline[1].as_i32(), 0);
        assert_eq!(server.entities()[3].baseline[0].as_i32(), 3);
        assert_eq!(server.entities()[3].baseline[1].as_i32(), 99);
        assert_eq!(counting.inner.entities[1].number(), 1);
        assert_eq!(counting.inner.entities[3].number(), 3);
    }
}
