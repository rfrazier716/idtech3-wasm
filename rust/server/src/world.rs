//! The world the game stands in: linking entities into sectors,
//! area queries, traces, point contents, and PVS (M3.3 scaffold:
//! binding signatures and ignored acceptance tests; bodies are the
//! fill executor's, against `sv_world.c` and `SV_inPVS` in
//! `sv_game.c`).
//!
//! Guest entities stay in guest memory. [`GuestEntities`] is a view
//! over the guest byte slice `LocateGameData` described (base,
//! stride, count: `SV_LocateGameData`, sv_game.c:264) plus the byte
//! offset of each `sharedEntity_t` field the world reads or writes.
//! Nothing here copies entity state into host structs; what C kept
//! outside the guest (`svEntity_t`, server.h:51) is
//! [`EntityData`](crate::EntityData) in `Server`, indexed by entity
//! number. The decision modules do the work: `sectors` files and
//! finds, `link` places and homes, `clip` probes, `sight`/`vantage`
//! answer PVS. This module is the composition those pieces were
//! waiting for, plus the guest field access they read through.
//!
//! The collision world is borrowed, never owned: methods take
//! `&Space` (link, clear, PVS) or a [`Collision`] bundle (probes,
//! which mutate the temporary shape and the scratch). There is no
//! trait: `collision::Space` is already the abstraction, the dry
//! run and the unit tests supply a real `Space` loaded with a
//! synthetic map (the pattern `clip` and `vantage` tests use), and
//! M3.7/M3.11 wire the product's world, which `cm_rust.c` owns and
//! the host borrows through the binder accessor (architecture.md,
//! Ownership). A trait would only duplicate the `Space` API.

use collision::{Rules, Scratch, Space, Sweep, Trace, Vec3};

use crate::clip::{ClipError, Solid, Tally};
use crate::link::Body;
use crate::sectors::{Bounds, Found};
use crate::server::Server;
use crate::vantage::{Blind, Glance};

/// `SVF_CAPSULE` (g_public.h:47): collision uses the capsule inside
/// the bounds instead of the box (`SV_ClipHandleForEntity`,
/// sv_world.c:36).
pub const SVF_CAPSULE: i32 = 0x0400;

/// Byte offsets of the `sharedEntity_t` fields the world touches,
/// within one guest entity. The layout is QVM ABI: `entityState_t`
/// (52 words) then `entityShared_t`, whose first field is a pad
/// `entityState_t` (g_public.h:56). [`EntityFields::SHARED`] is
/// that layout; the fields are parameters, not constants baked into
/// accessors, because the binder arms today receive the offsets
/// from C (`SV_GentityLayout`, sv_world.c:853) and M3.7 must be
/// able to check the two against each other before trusting
/// either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityFields {
    /// `s.number`: reported in a trace, named in the crowded-area
    /// print (sv_world.c:467).
    pub number: usize,
    /// `s.solid`: written by linking, the size clients predict
    /// with (sv_world.c:453).
    pub solid: usize,
    /// `s.modelindex`: the inline model of a brush entity
    /// (sv_world.c:39).
    pub modelindex: usize,
    /// `r.linked`: written by link and unlink (sv_world.c:231,
    /// :483).
    pub linked: usize,
    /// `r.linkcount`: incremented by a successful link
    /// (sv_world.c:475).
    pub linkcount: usize,
    /// `r.svFlags`: `SVF_CAPSULE` picks the shape (sv_world.c:41);
    /// the audience flags are M3.6's.
    pub sv_flags: usize,
    /// `r.singleClient`: M3.6 snapshot audience; no world read.
    pub single_client: usize,
    /// `r.bmodel`: brush entity or explicit box (sv_world.c:38).
    pub bmodel: usize,
    /// `r.mins` / `r.maxs`: the explicit box (sv_world.c:44).
    pub mins: usize,
    pub maxs: usize,
    /// `r.contents`: what the entity is made of; gates every probe
    /// (sv_world.c:618).
    pub contents: usize,
    /// `r.absmin` / `r.absmax`: written by linking
    /// (sv_world.c:454), read at query time by area queries
    /// (sv_world.c:521) and probes. Adjacent in the guest, as the
    /// product arm relies on (sv_world.c:478).
    pub absmin: usize,
    pub absmax: usize,
    /// `r.currentOrigin` / `r.currentAngles`: where the entity
    /// stands for linking and clipping (sv_world.c:448, :626).
    pub origin: usize,
    pub angles: usize,
    /// `r.ownerNum`: the pass-entity skip rule (sv_world.c:664).
    pub owner: usize,
}

impl EntityFields {
    /// The stock `sharedEntity_t` layout (g_public.h:56, :95):
    /// `s` is 52 words, `r.unused` pads another 52, then the
    /// `entityShared_t` fields in declaration order, all 4-byte
    /// words. `s.solid` is word 44 and `s.modelindex` word 40 of
    /// `entityState_t` (netcode's field table).
    pub const SHARED: Self = Self {
        number: 0,
        solid: 44 * 4,
        modelindex: 40 * 4,
        linked: 416,
        linkcount: 420,
        sv_flags: 424,
        single_client: 428,
        bmodel: 432,
        mins: 436,
        maxs: 448,
        contents: 460,
        absmin: 464,
        absmax: 476,
        origin: 488,
        angles: 500,
        owner: 512,
    };
}

/// Where the guest's entities are: `LocateGameData`'s three values
/// (sv_game.c:266) as offsets into the guest memory slice, plus
/// the field layout. `base` is a byte offset into guest memory,
/// not a pointer; the host (M3.7) owns the memory and hands over
/// the slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestLayout {
    pub base: usize,
    pub stride: usize,
    pub count: usize,
    pub fields: EntityFields,
}

/// The guest entity array as a view over guest memory. Reads and
/// writes go to the slice; there is no host copy to go stale when
/// the game moves an entity without relinking (area membership is
/// decided by the box at query time, sv_world.c:521).
///
/// A read outside the slice reads as zero and a write outside it
/// is dropped. C reads unchecked (`SV_GentityNum`, sv_game.c:44),
/// so this diverges only where C would read outside the guest
/// allocation; inside guest memory, including past `count`, the
/// view reads what C reads.
#[allow(dead_code)] // scaffold: fields read by the fill
pub struct GuestEntities<'a> {
    memory: &'a mut [u8],
    layout: GuestLayout,
}

impl<'a> GuestEntities<'a> {
    pub fn new(memory: &'a mut [u8], layout: GuestLayout) -> Self {
        let _ = (memory, layout);
        todo!("M3.3: guest entity view")
    }

    pub fn layout(&self) -> GuestLayout {
        todo!("M3.3: guest entity view")
    }

    /// Entities the guest located (`sv.num_entities`).
    pub fn count(&self) -> usize {
        todo!("M3.3: guest entity view")
    }

    /// Entity `number` for reading. Unchecked like C: any number
    /// whose bytes lie in the slice reads them.
    pub fn entity(&self, number: usize) -> GuestEntity<'_> {
        let _ = number;
        todo!("M3.3: guest entity view")
    }

    /// Entity `number` for the writes linking and unlinking make.
    pub fn entity_mut(&mut self, number: usize) -> GuestEntityMut<'_> {
        let _ = number;
        todo!("M3.3: guest entity view")
    }
}

/// One guest entity, read where it stands.
#[allow(dead_code)] // scaffold: fields read by the fill
pub struct GuestEntity<'a> {
    bytes: &'a [u8],
    fields: EntityFields,
}

impl GuestEntity<'_> {
    pub fn number(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn solid(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn modelindex(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn linked(&self) -> bool {
        todo!("M3.3: guest field reads")
    }
    pub fn linkcount(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn sv_flags(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn single_client(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn bmodel(&self) -> bool {
        todo!("M3.3: guest field reads")
    }
    pub fn contents(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn owner(&self) -> i32 {
        todo!("M3.3: guest field reads")
    }
    pub fn mins(&self) -> [f32; 3] {
        todo!("M3.3: guest field reads")
    }
    pub fn maxs(&self) -> [f32; 3] {
        todo!("M3.3: guest field reads")
    }
    pub fn absmin(&self) -> [f32; 3] {
        todo!("M3.3: guest field reads")
    }
    pub fn absmax(&self) -> [f32; 3] {
        todo!("M3.3: guest field reads")
    }
    pub fn origin(&self) -> [f32; 3] {
        todo!("M3.3: guest field reads")
    }
    pub fn angles(&self) -> [f32; 3] {
        todo!("M3.3: guest field reads")
    }

    /// The fields linking decides from (`link::Body`,
    /// sv_world.c:443).
    pub fn body(&self) -> Body {
        todo!("M3.3: guest field reads")
    }

    /// The fields a probe decides from (`clip::Solid`, shape by
    /// `SV_ClipHandleForEntity`, sv_world.c:36).
    pub fn solid_shape(&self) -> Solid {
        todo!("M3.3: guest field reads")
    }

    /// The abs box an area query tests (sv_world.c:521).
    pub fn reach(&self) -> Bounds {
        todo!("M3.3: guest field reads")
    }
}

/// One guest entity, for the writes linking and unlinking make.
/// Reads are the same accessors as [`GuestEntity`], through
/// [`GuestEntityMut::read`].
#[allow(dead_code)] // scaffold: fields read by the fill
pub struct GuestEntityMut<'a> {
    bytes: &'a mut [u8],
    fields: EntityFields,
}

impl GuestEntityMut<'_> {
    pub fn read(&self) -> GuestEntity<'_> {
        todo!("M3.3: guest field writes")
    }
    /// `gEnt->s.solid = home.solid` (sv_world.c:453).
    pub fn set_solid(&mut self, solid: i32) {
        let _ = solid;
        todo!("M3.3: guest field writes")
    }
    /// `r.absmin`/`r.absmax` from the placement (sv_world.c:454).
    pub fn set_abs_box(&mut self, absmin: [f32; 3], absmax: [f32; 3]) {
        let _ = (absmin, absmax);
        todo!("M3.3: guest field writes")
    }
    /// `r.linked` (sv_world.c:231, :483).
    pub fn set_linked(&mut self, linked: bool) {
        let _ = linked;
        todo!("M3.3: guest field writes")
    }
    /// `r.linkcount++` on a successful link (sv_world.c:475).
    pub fn bump_linkcount(&mut self) {
        todo!("M3.3: guest field writes")
    }
}

/// The collision world as one probe borrows it: the map, its
/// scratch, the cvar-derived rules, and the platform trig a
/// turning brush entity needs (`clip::Scene`'s fields minus the
/// entity closures, which the guest view supplies). The host
/// assembles this per probe or keeps it beside the `Space` it
/// borrows; `trig` is the platform `sin`/`cos` pair, as the
/// binder passes musl's today (binder/src/clip.rs:94).
pub struct Collision<'a> {
    pub space: &'a mut Space,
    pub scratch: &'a mut Scratch,
    pub rules: Rules,
    pub trig: &'a dyn Fn(f64) -> (f64, f64),
}

/// Why a world operation has no answer. The C host raises the
/// stock `Com_Error` for each after Rust unwinds; nothing here
/// raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldError {
    /// A probe failed (`clip::ClipError`: bad inline model, or
    /// the collision world refused a shape handle).
    Clip(ClipError),
    /// PVS has no answer (`vantage::Blind`: no map, or an area
    /// out of range).
    Blind(Blind),
    /// `clear_world` found no world model to bound the sectors
    /// (`CM_InlineModel(0)` / `CM_ModelBounds`, sv_world.c:223).
    NoWorldModel,
}

impl From<ClipError> for WorldError {
    fn from(e: ClipError) -> Self {
        Self::Clip(e)
    }
}

impl From<Blind> for WorldError {
    fn from(e: Blind) -> Self {
        Self::Blind(e)
    }
}

/// A probe's answer with what it cost. The host settles the tally
/// into the collision counters and prints one
/// `SV_AreaEntities: MAXCOUNT` per overflow, as `SV_SettleClip`
/// does today (sv_world.c:872); the domain never prints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe<T> {
    pub value: T,
    pub tally: Tally,
}

/// What linking did, for the host's prints. `crowded` counts the
/// third-area touches C prints about only while loading
/// (sv_world.c:464); the host owns the loading state and the
/// print, reading the entity number and absmin back from the
/// guest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkReport {
    /// The entity is filed in the sectors and `r.linked` is set.
    /// False means no leaf was inside the map: areas, clusters,
    /// `s.solid`, and the abs box were still written, `linkcount`
    /// was not incremented, and the entity is not filed
    /// (sv_world.c:458).
    pub linked: bool,
    pub crowded: u32,
}

impl Server {
    /// `SV_ClearWorld` (sv_world.c:223): forget every filing and
    /// rebuild the sectors for the world model's bounds. Guest
    /// `r.linked` flags and per-entity areas/clusters are not
    /// touched; C clears only the sector index, and spawn (M3.10)
    /// owns the rest of the reset.
    pub fn clear_world(&mut self, space: &Space) -> Result<(), WorldError> {
        let _ = space;
        todo!("M3.3: clear_world")
    }

    /// `SV_LinkEntity` (sv_world.c:432): unfile from the old
    /// position, place and home the entity (`link::place`,
    /// `link::home`), write `s.solid`, the abs box, areas, and
    /// clusters back, and file it in the sectors. An entity
    /// outside the world is left unfiled with its areas and
    /// clusters recorded (see [`LinkReport::linked`]).
    pub fn link_entity(
        &mut self,
        guest: &mut GuestEntities<'_>,
        space: &Space,
        number: usize,
    ) -> LinkReport {
        let _ = (guest, space, number);
        todo!("M3.3: link_entity")
    }

    /// `SV_UnlinkEntity` (sv_world.c:231): `r.linked` cleared
    /// whether or not the entity was filed, then unfiled. Areas
    /// and clusters are left as linking recorded them.
    pub fn unlink_entity(&mut self, guest: &mut GuestEntities<'_>, number: usize) {
        let _ = (guest, number);
        todo!("M3.3: unlink_entity")
    }

    /// `SV_AreaEntities` (sv_world.c:571): up to `limit` filed
    /// entities whose abs box, as it stands at query time, meets
    /// `query`, in sector walk order. Overflows are counted in
    /// `found` for the host to print (sv_world.c:581); the list
    /// is the caller's buffer, as C's `entityList` was.
    pub fn area_entities(
        &self,
        guest: &GuestEntities<'_>,
        query: &Bounds,
        limit: usize,
        found: &mut Found,
    ) {
        let _ = (guest, query, limit, found);
        todo!("M3.3: area_entities")
    }

    /// `SV_Trace` (sv_world.c:891): sweep through the world, then
    /// the entities filed near the move, skipping `pass`, what it
    /// owns, and what its owner owns (`clip::Scene::trace`).
    /// `pass` is a guest entity number as the game passes it
    /// (`ENTITYNUM_NONE` for none); `found` is the caller's area
    /// scratch, so nested probes cannot clobber each other.
    pub fn trace(
        &self,
        guest: &GuestEntities<'_>,
        collision: &mut Collision<'_>,
        sweep: Sweep,
        pass: i32,
        found: &mut Found,
    ) -> Result<Probe<Trace>, WorldError> {
        let _ = (guest, collision, sweep, pass, found);
        todo!("M3.3: trace")
    }

    /// `SV_ClipToEntity` (sv_world.c:879): sweep against entity
    /// `number` alone, whatever its link state
    /// (`clip::Scene::contact`). An entity whose contents the
    /// sweep's mask excludes is not looked at.
    pub fn clip_to_entity(
        &self,
        guest: &GuestEntities<'_>,
        collision: &mut Collision<'_>,
        sweep: Sweep,
        number: i32,
    ) -> Result<Probe<Trace>, WorldError> {
        let _ = (guest, collision, sweep, number);
        todo!("M3.3: clip_to_entity")
    }

    /// `SV_PointContents` (sv_world.c:905): the world's contents
    /// at `point`, joined with those of every entity filed there
    /// except `pass` (`clip::Scene::contents`).
    pub fn point_contents(
        &self,
        guest: &GuestEntities<'_>,
        collision: &mut Collision<'_>,
        point: Vec3,
        pass: i32,
        found: &mut Found,
    ) -> Result<Probe<i32>, WorldError> {
        let _ = (guest, collision, point, pass, found);
        todo!("M3.3: point_contents")
    }

    /// `SV_inPVS` (sv_game.c:197): whether `target` may be seen
    /// from `eye`, with closed area portals blocking
    /// (`vantage::glance`, `Doors::Block`). `no_areas` is the
    /// `cm_noAreas` cvar as a plain value. Stateless; a method
    /// only so the world surface is one place.
    pub fn in_pvs(
        &self,
        space: &Space,
        eye: Vec3,
        target: Vec3,
        no_areas: bool,
    ) -> Result<Glance, WorldError> {
        let _ = (space, eye, target, no_areas);
        todo!("M3.3: in_pvs")
    }

    /// `SV_inPVSIgnorePortals` (sv_game.c:201): as
    /// [`Server::in_pvs`], but doors do not block
    /// (`Doors::Ignored`).
    pub fn in_pvs_ignore_portals(
        &self,
        space: &Space,
        eye: Vec3,
        target: Vec3,
    ) -> Result<Glance, WorldError> {
        let _ = (space, eye, target);
        todo!("M3.3: in_pvs_ignore_portals")
    }
}

#[cfg(test)]
mod tests {
    // Acceptance tests for the M3.3 fill. Each is ignored until
    // the fill removes the attribute and writes the body; the
    // comment is the contract. Fixtures follow the `clip` and
    // `vantage` tests: a real `Space` loaded from synthetic BSP
    // lumps, and a guest byte array laid out by
    // `EntityFields::SHARED` with a stride past the shared part,
    // so stride arithmetic is exercised, not assumed.

    #[test]
    #[ignore = "M3.3 fill: link/unlink filing"]
    fn link_files_and_unlink_unfiles() {
        // Link two entities in different sectors of a cleared
        // world: both filed (sector counts), `r.linked` set in
        // the guest, `s.solid` and the abs box written back,
        // areas/clusters recorded in `EntityData`, `linkcount`
        // incremented once each. Relink one after moving its
        // guest origin: filed in the new sector only, linkcount
        // incremented again. Unlink: unfiled, `r.linked` cleared,
        // areas/clusters left recorded. Unlink again: no change,
        // no panic.
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: outside-world link"]
    fn link_outside_the_world_stays_unfiled() {
        // An entity whose abs box touches no leaf: `LinkReport`
        // not linked, not filed, `linkcount` not incremented, but
        // `s.solid`, abs box, areas ([-1, -1]), and clusters
        // (none) still written (sv_world.c:453). A previously
        // linked entity relinked outside: unfiled and `r.linked`
        // cleared by the unfile-first step (sv_world.c:440).
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: area query order and truncation"]
    fn area_entities_walk_order_and_maxcount() {
        // Entities filed across sectors, queried with a box
        // meeting all of them: numbers in sector walk order
        // (upper half before lower, most recently filed first
        // within a sector), membership by the guest abs box at
        // query time (move a box in the guest without relinking
        // and see membership follow). With a limit below the
        // match count: list truncated at the limit, overflows
        // counted once per sector that turned a match away, and
        // the halves below an overflowed sector not walked
        // (`sectors` rules, sv_world.c:508).
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: trace world and entities"]
    fn trace_hits_world_then_nearest_entity() {
        // A sweep that hits the world first reports
        // `WORLD_ENTITY`; one that misses the world and hits a
        // filed box entity reports that entity's `s.number` (not
        // its index, when the two differ) at the nearer fraction.
        // `pass` skips itself, its missiles, and its owner's
        // other missiles; a contents mask excluding an entity
        // skips it; an unlinked entity is not hit. The tally
        // carries the effort and any area overflows.
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: clip to entity capsule vs box"]
    fn clip_to_entity_capsule_vs_box() {
        // The same bounds with and without `SVF_CAPSULE`: a sweep
        // through the box's corner region hits the box and
        // misses the capsule. A brush entity clips against its
        // inline model turned by its angles; a box entity does
        // not turn. Contents-mask exclusion returns fraction 1
        // without looking; an unknown inline model is
        // `WorldError::Clip(ClipError::BadModel)`, not a panic.
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: point contents"]
    fn point_contents_joins_world_and_entities() {
        // A point inside the world solid and a filed entity
        // reports both contents joined; `pass` excludes its own
        // entity; an entity filed elsewhere contributes nothing.
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: PVS and ignore-portals"]
    fn in_pvs_doors_block_only_when_counted() {
        // Two points in clusters that see each other but in
        // areas joined only through a closed portal:
        // `in_pvs` false, `in_pvs_ignore_portals` true; opening
        // the portal (or `no_areas`) makes `in_pvs` true. A
        // target cluster outside the eye's PVS row is unseen by
        // both. No map loaded is `WorldError::Blind`, not false.
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: clear world reset"]
    fn clear_world_forgets_filings() {
        // Link entities, clear the world against the same map:
        // sector counts zero, area queries find nothing, guest
        // `r.linked` and recorded areas/clusters untouched
        // (C clears only the index, sv_world.c:223). Clearing
        // with no map loaded is `WorldError::NoWorldModel`.
        // Relinking after a clear files normally.
        todo!("M3.3 fill")
    }

    #[test]
    #[ignore = "M3.3 fill: guest view bounds"]
    fn guest_view_reads_guest_memory_only() {
        // Field reads and writes land at base + number * stride
        // + offset and nowhere else (sentinel bytes around the
        // entity survive). A number past `count` but inside the
        // slice reads what is there, as C does; a read past the
        // slice reads zero and a write past it is dropped,
        // neither panics.
        todo!("M3.3 fill")
    }
}
