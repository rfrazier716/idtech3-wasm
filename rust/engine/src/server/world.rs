//! The world as botlib's import table reads it (`BotImport_*`,
//! sv_bot.c:175-258), over the domain world and an entity memory
//! (the guest's own entity array inside a QVM call). Moved from the
//! legacy trap dispatch with the botlib service it feeds; only the
//! qagame adapter's legacy set lends it.

use alloc::string::String;
use alloc::vec::Vec;

use collision::{Bounds as ClipBounds, Rules, Scratch, Space, Sweep, Trace, Vec3};
use server::{Collision, Found, GuestEntities, Server, WorldError};

use super::services::{BotWorld, BspTrace};
use super::state::LocatedData;
use crate::output::Fault;

/// Nothing here mutates host state except the trace tally's
/// `SV_AreaEntities: MAXCOUNT` prints, which settle into the trap's
/// console lines as `SV_SettleClip` prints them (sv_world.c:872).
/// Without a located layout or a loaded map, probes answer as a
/// clear miss, where C would trace against whatever map state it
/// held; the game sets both up before botlib runs.
pub struct WorldView<'a> {
    pub server: &'a Server,
    pub space: Option<&'a mut Space>,
    pub scratch: &'a mut Scratch,
    pub rules: Rules,
    pub trig: fn(f64) -> (f64, f64),
    pub no_areas: bool,
    pub located: Option<LocatedData>,
    pub guest: &'a mut [u8],
    pub console_lines: &'a mut Vec<Vec<u8>>,
}

impl WorldView<'_> {
    pub(crate) fn guest_string(&self, address: u32) -> Vec<u8> {
        let mask = self.guest.len().saturating_sub(1);
        let at = (address as usize) & mask;
        let tail = &self.guest[at.min(self.guest.len())..];
        let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
        tail[..end].to_vec()
    }

    fn settle(&mut self, overflows: u32) {
        for _ in 0..overflows {
            self.console_lines
                .push(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
        }
    }

    fn sweep(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        mask: i32,
        capsule: bool,
    ) -> Sweep {
        Sweep {
            start: Vec3(start),
            end: Vec3(end),
            bounds: ClipBounds {
                mins: Vec3(mins),
                maxs: Vec3(maxs),
            },
            mask,
            capsule,
        }
    }

    fn probe_trace(
        &mut self,
        sweep: Sweep,
        pass: i32,
        entity: Option<i32>,
    ) -> Result<Trace, WorldError> {
        let (Some(located), Some(space)) = (self.located, self.space.as_deref_mut()) else {
            return Ok(clear_miss(sweep.end.0));
        };
        let guest = GuestEntities::new(self.guest, located.entities);
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.rules,
            trig: &self.trig,
        };
        let probe = match entity {
            Some(number) => self
                .server
                .clip_to_entity(&guest, &mut collision, sweep, number)?,
            None => {
                let mut found = Found::default();
                self.server
                    .trace(&guest, &mut collision, sweep, pass, &mut found)?
            }
        };
        self.settle(probe.tally.overflows);
        Ok(probe.value)
    }
}

/// A trace that hit nothing, as `SV_Trace` answers against an
/// empty world: fraction 1, end at the destination, no entity.
pub(crate) fn clear_miss(end: [f32; 3]) -> Trace {
    Trace {
        fraction: 1.0,
        end_pos: Vec3(end),
        entity_num: server::NO_ENTITY,
        ..Trace::default()
    }
}

fn bsp_trace(trace: Trace) -> BspTrace {
    BspTrace {
        all_solid: trace.all_solid,
        start_solid: trace.start_solid,
        fraction: trace.fraction,
        end_pos: trace.end_pos.0,
        plane_dist: trace.plane.dist,
        plane_normal: trace.plane.normal.0,
        plane_sign_bits: trace.plane.sign_mask,
        plane_type: trace.plane.plane_type,
        surface_flags: trace.surface_flags,
        entity: trace.entity_num,
    }
}

/// A world probe with no answer, as the fault C raised for it
/// (`CM_RustSettle`, cm_rust.c:152; the handle values C named
/// are not carried by the domain error).
pub(crate) fn world_fault(error: WorldError) -> Fault {
    Fault::Drop(String::from(match error {
        WorldError::Clip(server::ClipError::BadModel) => "CM_InlineModel: bad number",
        WorldError::Clip(server::ClipError::Handle(_)) => "CM_ClipHandleToModel: bad handle",
        WorldError::Blind(_) => "CM: no map loaded",
        WorldError::NoWorldModel => "CM_InlineModel: bad number",
    }))
}

impl BotWorld for WorldView<'_> {
    fn trace(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> BspTrace {
        let sweep = self.sweep(start, mins, maxs, end, content_mask, false);
        // Botlib's import table cannot raise; a probe fault
        // inside botlib is the adapter's capture problem, and
        // the clear miss keeps botlib running where C's
        // longjmp would have dropped the server. The game
        // trap path raises properly.
        bsp_trace(
            self.probe_trace(sweep, pass_entity, None)
                .unwrap_or_else(|_| clear_miss(end)),
        )
    }

    fn entity_trace(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        entity: i32,
        content_mask: i32,
    ) -> BspTrace {
        let sweep = self.sweep(start, mins, maxs, end, content_mask, false);
        bsp_trace(
            self.probe_trace(sweep, -1, Some(entity))
                .unwrap_or_else(|_| clear_miss(end)),
        )
    }

    fn point_contents(&mut self, point: [f32; 3]) -> i32 {
        let (Some(located), Some(space)) = (self.located, self.space.as_deref_mut()) else {
            return 0;
        };
        let guest = GuestEntities::new(self.guest, located.entities);
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.rules,
            trig: &self.trig,
        };
        let mut found = Found::default();
        match self
            .server
            .point_contents(&guest, &mut collision, Vec3(point), -1, &mut found)
        {
            Ok(probe) => {
                self.settle(probe.tally.overflows);
                probe.value
            }
            Err(_) => 0,
        }
    }

    fn in_pvs(&mut self, p1: [f32; 3], p2: [f32; 3]) -> bool {
        let Some(space) = self.space.as_deref() else {
            return true;
        };
        self.server
            .in_pvs(space, Vec3(p1), Vec3(p2), self.no_areas)
            .map(|glance| glance.seen)
            .unwrap_or(true)
    }

    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.space
            .as_deref()
            .and_then(|space| space.entity_bytes())
            .map(|bytes| bytes.to_vec())
            .unwrap_or_default()
    }

    fn model_bounds(&mut self, model: i32, angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let bounds = self.space.as_deref().and_then(|space| {
            let handle = space.submodel_handle(model).ok()?;
            space.bounds_of(handle).ok()
        });
        let Some(bounds) = bounds else {
            return ([0.0; 3], [0.0; 3], [0.0; 3]);
        };
        let (mut mins, mut maxs) = (bounds.mins.0, bounds.maxs.0);
        if angles.iter().any(|&angle| angle != 0.0) {
            // `RadiusFromBounds` (q_math.c:708): the farthest
            // corner's length, as a cube.
            let corner: [f32; 3] = core::array::from_fn(|i| mins[i].abs().max(maxs[i].abs()));
            let radius = collision::square_root(
                corner[0] * corner[0] + corner[1] * corner[1] + corner[2] * corner[2],
            );
            mins = [-radius; 3];
            maxs = [radius; 3];
        }
        (mins, maxs, [0.0; 3])
    }

    fn guest_data(&mut self) -> &mut [u8] {
        self.guest
    }
}
