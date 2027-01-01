//! The ledger observer after one game tick (`Harness_MatchTick`,
//! sv_harness.c:399, called after GAME_RUN_FRAME in
//! sv_main.c:1526), run by the adapter after `FrameStep::Tick` when
//! the host is running `SV_Frame`'s ticks (not settle ticks): the
//! entity fault verdict first (a push added to velocity[0] of the
//! chosen bot in play, before hashing), then hashes and snapshot rows
//! over the same guest bytes C reads, before the store mirrors them.
//! Without located guest data the hashes are zero and rows carry
//! seat state only. Harness builds only: the product never pays for
//! the per-tick guest memory and entity hashes.

use alloc::vec::Vec;

use engine::server::{
    HarnessEntity, HarnessNet, HarnessPlayer, HarnessTick, LocatedData, ServerState,
};
use server::{SeatOccupant, SeatState};

use crate::guest::GuestAccess;

/// Speed the entity fault adds. Ground friction takes up to 30 a
/// tick, so a small push on a standing bot left no later trace.
const ENTITY_FAULT_PUSH: f32 = 800.0;

pub fn tick(
    state: &mut ServerState,
    guest: &mut dyn GuestAccess,
    located: Option<LocatedData>,
    time: i32,
) {
    fn hash(mut h: u64, bytes: &[u8]) -> u64 {
        for &byte in bytes {
            h = (h ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        h
    }
    let bots_in_play: Vec<usize> = match located {
        Some(located) => state
            .core
            .server
            .seats()
            .iter()
            .enumerate()
            .filter(|(seat, slot)| {
                slot.state == SeatState::Active
                    && slot.occupant == SeatOccupant::Bot
                    && guest.word(
                        located.players.base as u32
                            + *seat as u32 * located.players.stride as u32
                            + 4,
                    ) == 0
            })
            .map(|(seat, _)| seat)
            .collect(),
        _ => Vec::new(),
    };
    if let (Some(located), Some(seat)) = (
        located,
        state.core.engine.harness_entity_fault(&bots_in_play),
    ) {
        let at = located.players.base as u32 + seat as u32 * located.players.stride as u32 + 32;
        let velocity = guest.float(at);
        guest.set_float(at, velocity + ENTITY_FAULT_PUSH);
    }
    let mut tick = HarnessTick {
        time,
        ..HarnessTick::default()
    };
    if let Some(located) = located {
        let data = guest.data_mut();
        let word = |data: &[u8], at: usize| -> i32 {
            let at = at & (data.len() - 1);
            i32::from_le_bytes([
                data[at],
                data[(at + 1) & (data.len() - 1)],
                data[(at + 2) & (data.len() - 1)],
                data[(at + 3) & (data.len() - 1)],
            ])
        };
        let float = |data: &[u8], at: usize| f32::from_bits(word(data, at) as u32);
        let vec3 =
            |data: &[u8], at: usize| [float(data, at), float(data, at + 4), float(data, at + 8)];
        let array = |data: &[u8], at: usize| -> [i32; 16] {
            core::array::from_fn(|i| word(data, at + i * 4))
        };
        for (seat, slot) in state.core.server.seats().iter().enumerate() {
            if slot.state < SeatState::Connected {
                continue;
            }
            let base = located.players.base + seat * located.players.stride;
            let mask = data.len() - 1;
            let start = base & mask;
            // Player state is 468 bytes; the guest is a
            // power of two at least that large in play,
            // and the wrap keeps a synthetic guest safe.
            let mut bytes = [0u8; 468];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = data[(start + i) & mask];
            }
            tick.players_hash = hash(tick.players_hash, &bytes);
            tick.players.push(HarnessPlayer {
                seat,
                bot: slot.occupant == SeatOccupant::Bot,
                state: slot.state as i32,
                ping: word(data, base + 452),
                command_time: word(data, base),
                viewheight: word(data, base + 164),
                origin: vec3(data, base + 20),
                velocity: vec3(data, base + 32),
                angles: vec3(data, base + 152),
                pm_type: word(data, base + 4),
                pm_flags: word(data, base + 12),
                ground_entity: word(data, base + 68),
                weapon: word(data, base + 144),
                weapon_state: word(data, base + 148),
                e_flags: word(data, base + 104),
                stats: array(data, base + 184),
                persistant: array(data, base + 248),
                ammo: array(data, base + 376),
                powerups: array(data, base + 312),
            });
        }
        for id in 0..located.entities.count {
            let base = located.entities.base + id * located.entities.stride;
            if word(data, base + located.entities.fields.linked) == 0 {
                continue;
            }
            let mask = data.len() - 1;
            let start = base & mask;
            let mut bytes = [0u8; 516];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = data[(start + i) & mask];
            }
            tick.entities_hash = hash(tick.entities_hash, &bytes[..208]);
            tick.entities_hash = hash(tick.entities_hash, &bytes[208..]);
            tick.entities.push(HarnessEntity {
                id,
                e_type: word(data, base + 4),
                e_flags: word(data, base + 8),
                origin: vec3(data, base + located.entities.fields.origin),
                tr_type: word(data, base + 12),
                tr_time: word(data, base + 16),
                tr_base: vec3(data, base + 24),
                tr_delta: vec3(data, base + 36),
                other_entity: word(data, base + 140),
                other_entity2: word(data, base + 144),
                model_index: word(data, base + 160),
                model_index2: word(data, base + 164),
                client_num: word(data, base + 168),
                event: word(data, base + 180),
                event_parm: word(data, base + 184),
                weapon: word(data, base + 192),
                powerups: word(data, base + 188),
                sv_flags: word(data, base + located.entities.fields.sv_flags),
                contents: word(data, base + located.entities.fields.contents),
                owner: word(data, base + located.entities.fields.owner),
            });
        }
        let mut guest_hash = 0xcbf29ce484222325u64;
        for chunk in data.as_chunks::<4>().0 {
            let word = u64::from(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            guest_hash = (guest_hash ^ word).wrapping_mul(0x100000001b3);
            guest_hash ^= guest_hash >> 32;
        }
        tick.game_memory_hash = guest_hash;
    }
    // The loopback seat's network half (sv_net_harness.c
    // Harness_NetTick): first connected loopback seat, its
    // retained frames hashed slot by slot, configstrings
    // hashed entry by entry with the empty string for
    // unset, reliable counters from the seat.
    for (seat, slot) in state.core.server.seats().iter().enumerate() {
        let SeatOccupant::Client(peer) = slot.occupant else {
            continue;
        };
        if slot.state < SeatState::Connected || peer.kind != 2 {
            continue;
        }
        let mut net = HarnessNet {
            present: true,
            seat,
            state: slot.state as i32,
            outgoing_sequence: slot.netchan.outgoing_sequence,
            reliable_sequence: slot.reliable.sequence,
            reliable_acknowledge: slot.reliable.acknowledge,
            last_client_command: slot.reliable.last_client_command,
            ..HarnessNet::default()
        };
        let ring = state.core.server.entity_ring();
        for (index, frame) in slot.snapshot.ring.frames().iter().enumerate() {
            net.frame_counts[index] = frame.entities.count;
            let mut h = 0u64;
            if !ring.states.is_empty() {
                for i in 0..frame.entities.count {
                    let at = (i64::from(frame.entities.first) + i64::from(i))
                        .rem_euclid(ring.states.len() as i64) as usize;
                    for word in ring.states[at] {
                        h = hash(h, &word.as_i32().to_le_bytes());
                    }
                }
            }
            net.frame_hashes[index] = h;
        }
        let mut strings = 0u64;
        for entry in 0..1024 {
            // MAX_CONFIGSTRINGS
            let text = state.core.server.bulletin().entry(entry).unwrap_or(&[]);
            strings = hash(strings, text);
            strings = hash(strings, &[0]);
        }
        net.strings_hash = strings;
        tick.net = net;
        break;
    }
    let net_seat = tick.net.present.then_some(tick.net.seat);
    let (fault, fault_value) = state.core.engine.harness_tick(&tick);
    if let Some(seat) = net_seat {
        match fault {
            // Delta fault: basis rewound to the last
            // outgoing sequence (sv_net_harness.c).
            1 => state.core.server.seats_mut()[seat].snapshot.delta_message = fault_value,
            // Reliable fault: acknowledge everything sent.
            2 => {
                let slot = &mut state.core.server.seats_mut()[seat];
                slot.reliable.acknowledge = slot.reliable.acknowledge.max(slot.reliable.sent);
            }
            _ => {}
        }
    }
}
