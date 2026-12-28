//! The world the game stands in: linking entities into sectors,
//! area queries, traces, point contents, and PVS (M3.3, against
//! `sv_world.c` and `SV_inPVS` in `sv_game.c`).
//!
//! The shared world is split from private game state behind
//! [`WorldEntities`]: server queries borrow it disjointly from
//! the module, so a native game and the QVM adapter answer the
//! same link, area, trace, and contents questions. A native game
//! holds dense vectors (`game_api::NativeWorld`). [`GuestEntities`]
//! is the QVM form: a view over the guest byte slice
//! `LocateGameData` described (base, stride, count:
//! `SV_LocateGameData`, sv_game.c:264) plus the byte offset of
//! each `sharedEntity_t` field the world reads or writes. Reads
//! copy the shared fields out per query; no host mirror is kept,
//! so a game that moves an entity without relinking is read
//! where it stands. What C kept outside the guest (`svEntity_t`,
//! server.h:51) is [`EntityData`](crate::EntityData) in
//! `Server`, indexed by entity number. The decision modules do
//! the work: `sectors` files and finds, `link` places and homes,
//! `clip` probes, `sight`/`vantage` answer PVS.
//!
//! The collision world is borrowed, never owned: methods take
//! `&Space` (link, clear, PVS) or a [`Collision`] bundle (probes,
//! which mutate the temporary shape and the scratch). There is no
//! trait over the collision world: `collision::Space` is already
//! the abstraction. Snapshot build, ping calculation, and baseline
//! capture read the same [`WorldEntities`] trait through narrow
//! accessors so hot paths avoid copying full `SharedEntity` values.

use collision::{Rules, Scratch, Space, Sweep, Trace, Vec3};
use game_api::{EntityBody, EntityClip, EntitySnapshotMeta, SharedEntity, WorldEntities};

use crate::clip::{ClipError, Scene, Shape, Solid, Tally};
use crate::link::{Body, home, place};
use crate::sectors::{Bounds, Found};
use crate::server::Server;
use crate::vantage::{Blind, Doors, Glance, glance};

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
pub struct GuestEntities<'a> {
    memory: &'a mut [u8],
    layout: GuestLayout,
    players: Option<PlayerLayout>,
}

impl<'a> GuestEntities<'a> {
    pub fn new(memory: &'a mut [u8], layout: GuestLayout) -> Self {
        Self {
            memory,
            layout,
            players: None,
        }
    }

    /// Name where the player states live in the same guest
    /// slice, so the [`WorldEntities`] player reads answer
    /// from the guest instead of reading as an empty world.
    pub fn with_players(mut self, players: PlayerLayout) -> Self {
        self.players = Some(players);
        self
    }

    pub fn layout(&self) -> GuestLayout {
        self.layout
    }

    /// Entities the guest located (`sv.num_entities`).
    pub fn count(&self) -> usize {
        self.layout.count
    }

    /// Byte offset of entity `number` in the slice, or `None`
    /// when the arithmetic itself leaves the address space.
    fn start(&self, number: usize) -> Option<usize> {
        number
            .checked_mul(self.layout.stride)
            .and_then(|at| self.layout.base.checked_add(at))
    }

    /// Entity `number` for reading. Unchecked like C: any number
    /// whose bytes lie in the slice reads them.
    pub fn entity(&self, number: usize) -> GuestEntity<'_> {
        let bytes = match self.start(number) {
            Some(at) => self.memory.get(at..).unwrap_or(&[]),
            None => &[],
        };
        GuestEntity {
            bytes,
            fields: self.layout.fields,
        }
    }

    /// Entity `number` for the writes linking and unlinking make.
    pub fn entity_mut(&mut self, number: usize) -> GuestEntityMut<'_> {
        let fields = self.layout.fields;
        let bytes = match self.start(number) {
            Some(at) => self.memory.get_mut(at..).unwrap_or(&mut []),
            None => &mut [],
        };
        GuestEntityMut { bytes, fields }
    }
}

/// One word of guest memory at `offset`, little-endian as the QVM
/// lays it out; bytes past the slice read as zero.
fn word(bytes: &[u8], offset: usize) -> [u8; 4] {
    let mut out = [0u8; 4];
    if let Some(tail) = bytes.get(offset..) {
        let n = tail.len().min(4);
        out[..n].copy_from_slice(&tail[..n]);
    }
    out
}

fn write_word(bytes: &mut [u8], offset: usize, value: [u8; 4]) {
    if let Some(tail) = bytes.get_mut(offset..) {
        let n = tail.len().min(4);
        tail[..n].copy_from_slice(&value[..n]);
    }
}

/// One guest entity, read where it stands.
pub struct GuestEntity<'a> {
    bytes: &'a [u8],
    fields: EntityFields,
}

impl GuestEntity<'_> {
    fn int(&self, offset: usize) -> i32 {
        i32::from_le_bytes(word(self.bytes, offset))
    }

    fn vec(&self, offset: usize) -> [f32; 3] {
        core::array::from_fn(|i| f32::from_le_bytes(word(self.bytes, offset + 4 * i)))
    }

    pub fn number(&self) -> i32 {
        self.int(self.fields.number)
    }
    pub fn solid(&self) -> i32 {
        self.int(self.fields.solid)
    }
    pub fn modelindex(&self) -> i32 {
        self.int(self.fields.modelindex)
    }
    pub fn linked(&self) -> bool {
        self.int(self.fields.linked) != 0
    }
    pub fn linkcount(&self) -> i32 {
        self.int(self.fields.linkcount)
    }
    pub fn sv_flags(&self) -> i32 {
        self.int(self.fields.sv_flags)
    }
    pub fn single_client(&self) -> i32 {
        self.int(self.fields.single_client)
    }
    pub fn bmodel(&self) -> bool {
        self.int(self.fields.bmodel) != 0
    }
    pub fn contents(&self) -> i32 {
        self.int(self.fields.contents)
    }
    pub fn owner(&self) -> i32 {
        self.int(self.fields.owner)
    }
    pub fn mins(&self) -> [f32; 3] {
        self.vec(self.fields.mins)
    }
    pub fn maxs(&self) -> [f32; 3] {
        self.vec(self.fields.maxs)
    }
    pub fn absmin(&self) -> [f32; 3] {
        self.vec(self.fields.absmin)
    }
    pub fn absmax(&self) -> [f32; 3] {
        self.vec(self.fields.absmax)
    }
    pub fn origin(&self) -> [f32; 3] {
        self.vec(self.fields.origin)
    }
    pub fn angles(&self) -> [f32; 3] {
        self.vec(self.fields.angles)
    }

    /// The fields linking decides from (`link::Body`,
    /// sv_world.c:443).
    /// The entity state as the guest holds it
    /// (`sharedEntity_t.s`, the first 52 words): snapshot
    /// build copies it into the shared ring, and portal
    /// choice reads `s.origin`/`s.origin2`/`s.generic1`
    /// (words 23-28 and 51) from it. Note `origin()` above
    /// reads `r.currentOrigin`, a different field; C's
    /// snapshot candidate reads `s.origin`.
    pub fn state(&self) -> abi::EntityState {
        core::array::from_fn(|i| abi::Word::from_u32(u32::from_le_bytes(word(self.bytes, i * 4))))
    }

    /// The shared fields as one value: what a native game's
    /// `NativeWorld` holds directly and the QVM adapter reads
    /// out of guest memory.
    pub fn shared(&self) -> SharedEntity {
        SharedEntity {
            state: self.state(),
            linked: self.linked(),
            linkcount: self.linkcount(),
            sv_flags: self.sv_flags(),
            single_client: self.single_client(),
            bmodel: self.bmodel(),
            mins: self.mins(),
            maxs: self.maxs(),
            contents: self.contents(),
            absmin: self.absmin(),
            absmax: self.absmax(),
            origin: self.origin(),
            angles: self.angles(),
            owner: self.owner(),
        }
    }

    /// Narrow read of portal fields (`s.origin`, `s.origin2`,
    /// `s.generic1`), skipping the rest of `entityState_t`.
    pub fn portal_fields(&self) -> ([f32; 3], [f32; 3], i32) {
        let f = |word_idx: usize| f32::from_le_bytes(word(self.bytes, word_idx * 4));
        (
            [f(23), f(24), f(25)],
            [f(26), f(27), f(28)],
            self.int(51 * 4),
        )
    }

    /// Narrow read of linking geometry (`link::Body`, sv_world.c:443).
    pub fn entity_body(&self) -> EntityBody {
        EntityBody {
            bmodel: self.bmodel(),
            contents: self.contents(),
            mins: self.mins(),
            maxs: self.maxs(),
            origin: self.origin(),
            angles: self.angles(),
        }
    }

    /// Narrow read of collision fields (`clip::Solid`).
    pub fn entity_clip(&self) -> EntityClip {
        EntityClip {
            number: self.number(),
            owner: self.owner(),
            contents: self.contents(),
            bmodel: self.bmodel(),
            modelindex: self.modelindex(),
            sv_flags: self.sv_flags(),
            mins: self.mins(),
            maxs: self.maxs(),
            origin: self.origin(),
            angles: self.angles(),
        }
    }

    /// Narrow read of snapshot candidate flags.
    pub fn snapshot_meta(&self) -> EntitySnapshotMeta {
        EntitySnapshotMeta {
            linked: self.linked(),
            number: self.number(),
            sv_flags: self.sv_flags(),
            single_client: self.single_client(),
        }
    }

    pub fn body(&self) -> Body {
        body_of_entity(self.entity_body())
    }

    /// The fields a probe decides from (`clip::Solid`, shape by
    /// `SV_ClipHandleForEntity`, sv_world.c:36).
    pub fn solid_shape(&self) -> Solid {
        solid_of_clip(self.entity_clip())
    }

    /// The abs box an area query tests (sv_world.c:521).
    pub fn reach(&self) -> Bounds {
        reach_of_bounds((self.absmin(), self.absmax()))
    }
}

/// One guest entity, for the writes linking and unlinking make.
/// Reads are the same accessors as [`GuestEntity`], through
/// [`GuestEntityMut::read`].
pub struct GuestEntityMut<'a> {
    bytes: &'a mut [u8],
    fields: EntityFields,
}

impl GuestEntityMut<'_> {
    pub fn read(&self) -> GuestEntity<'_> {
        GuestEntity {
            bytes: self.bytes,
            fields: self.fields,
        }
    }

    fn set_int(&mut self, offset: usize, value: i32) {
        write_word(self.bytes, offset, value.to_le_bytes());
    }

    fn set_vec(&mut self, offset: usize, value: [f32; 3]) {
        for (i, component) in value.iter().enumerate() {
            write_word(self.bytes, offset + 4 * i, component.to_le_bytes());
        }
    }

    /// `ent->s.number = e`, the snapshot build's fix for a
    /// guest entity whose number disagrees with its index
    /// (sv_snapshot.c:566).
    pub fn set_number(&mut self, number: i32) {
        self.set_int(self.fields.number, number);
    }

    /// `gEnt->s.solid = home.solid` (sv_world.c:453).
    pub fn set_solid(&mut self, solid: i32) {
        self.set_int(self.fields.solid, solid);
    }
    /// `r.absmin`/`r.absmax` from the placement (sv_world.c:454).
    pub fn set_abs_box(&mut self, absmin: [f32; 3], absmax: [f32; 3]) {
        self.set_vec(self.fields.absmin, absmin);
        self.set_vec(self.fields.absmax, absmax);
    }
    /// `r.linked` (sv_world.c:231, :483).
    pub fn set_linked(&mut self, linked: bool) {
        self.set_int(self.fields.linked, i32::from(linked));
    }
    /// `r.linkcount++` on a successful link (sv_world.c:475).
    pub fn bump_linkcount(&mut self) {
        let next = self.read().linkcount().wrapping_add(1);
        self.set_int(self.fields.linkcount, next);
    }
    /// `r.mins`/`r.maxs` written by `SV_SetBrushModel`.
    pub fn set_bounds(&mut self, mins: [f32; 3], maxs: [f32; 3]) {
        self.set_vec(self.fields.mins, mins);
        self.set_vec(self.fields.maxs, maxs);
    }
    /// `r.contents` written by `SV_SetBrushModel`.
    pub fn set_contents(&mut self, contents: i32) {
        self.set_int(self.fields.contents, contents);
    }
    /// `r.bmodel` written by `SV_SetBrushModel`.
    pub fn set_bmodel(&mut self, bmodel: bool) {
        self.set_int(self.fields.bmodel, i32::from(bmodel));
    }
    /// `s.modelindex` written by `SV_SetBrushModel`.
    pub fn set_modelindex(&mut self, modelindex: i32) {
        self.set_int(self.fields.modelindex, modelindex);
    }
    /// `r.svFlags` written when clearing `SVF_BOT` on seat free.
    pub fn set_sv_flags(&mut self, sv_flags: i32) {
        self.set_int(self.fields.sv_flags, sv_flags);
    }
}

/// The fields linking decides from (`link::Body`, sv_world.c:443),
/// read from the narrow body query without copying `entityState_t`.
fn body_of_entity(body: EntityBody) -> Body {
    Body {
        brush: body.bmodel,
        contents: body.contents,
        mins: body.mins,
        maxs: body.maxs,
        origin: body.origin,
        angles: body.angles,
    }
}

/// The fields a probe decides from (`clip::Solid`, shape by
/// `SV_ClipHandleForEntity`, sv_world.c:36), built from the narrow
/// clip query without copying `entityState_t`.
fn solid_of_clip(clip: EntityClip) -> Solid {
    let bounds = collision::Bounds {
        mins: Vec3(clip.mins),
        maxs: Vec3(clip.maxs),
    };
    Solid {
        number: clip.number,
        owner: clip.owner,
        contents: clip.contents,
        shape: if clip.bmodel {
            Shape::Model(clip.modelindex)
        } else if clip.sv_flags & SVF_CAPSULE != 0 {
            Shape::Capsule(bounds)
        } else {
            Shape::Box(bounds)
        },
        origin: clip.origin,
        angles: clip.angles,
    }
}

/// The abs box an area query tests (sv_world.c:521).
fn reach_of_bounds((mins, maxs): ([f32; 3], [f32; 3])) -> Bounds {
    Bounds { mins, maxs }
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
        let world = space.bounds_of(0).map_err(|_| WorldError::NoWorldModel)?;
        self.sectors.reset(Bounds {
            mins: world.mins.0,
            maxs: world.maxs.0,
        });
        Ok(())
    }

    /// `SV_LinkEntity` (sv_world.c:432): unfile from the old
    /// position, place and home the entity (`link::place`,
    /// `link::home`), write `s.solid`, the abs box, areas, and
    /// clusters back, and file it in the sectors. An entity
    /// outside the world is left unfiled with its areas and
    /// clusters recorded (see [`LinkReport::linked`]).
    pub fn link_entity(
        &mut self,
        world: &mut dyn WorldEntities,
        space: &Space,
        number: usize,
    ) -> LinkReport {
        // Unlink from the old position first; C clears `r.linked`
        // only when the entity was actually filed (sv_world.c:440),
        // so a flag left set by `clear_world` survives a relink
        // that then finds no leaf.
        let filed_as = u16::try_from(number).ok();
        if let Some(filed_as) = filed_as
            && self.sectors.unfile(filed_as)
        {
            world.set_linked(number, false);
        }
        if number >= self.entities.len() {
            self.entities
                .resize(number + 1, crate::server::EntityData::default());
        }
        self.entities[number].linked = false;

        let placement = place(&body_of_entity(world.entity_body(number)));
        let home = home(space, &placement);

        world.set_solid(number, placement.solid);
        world.set_abs_box(number, placement.absmin, placement.absmax);

        let data = &mut self.entities[number];
        data.areas = home.areas;
        data.clusters = home.clusters;
        data.cluster_count = home.cluster_count;
        data.last_cluster = home.last_cluster;

        // If none of the leaves were inside the map, the entity
        // is outside the world and can be considered unlinked
        // (sv_world.c:458). The crowded-area print is past this
        // return in C, so the report carries no count either.
        if home.leaves == 0 {
            return LinkReport {
                linked: false,
                crowded: 0,
            };
        }

        world.bump_linkcount(number);
        if let Some(filed_as) = filed_as {
            self.sectors.file(
                filed_as,
                &Bounds {
                    mins: placement.absmin,
                    maxs: placement.absmax,
                },
            );
        }
        world.set_linked(number, true);
        self.entities[number].linked = filed_as.is_some();
        LinkReport {
            linked: filed_as.is_some(),
            crowded: home.crowded,
        }
    }

    /// `SV_UnlinkEntity` (sv_world.c:231): `r.linked` cleared
    /// whether or not the entity was filed, then unfiled. Areas
    /// and clusters are left as linking recorded them.
    pub fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        world.set_linked(number, false);
        if let Ok(filed_as) = u16::try_from(number) {
            self.sectors.unfile(filed_as);
        }
        if let Some(data) = self.entities.get_mut(number) {
            data.linked = false;
        }
    }

    /// `SV_AreaEntities` (sv_world.c:571): up to `limit` filed
    /// entities whose abs box, as it stands at query time, meets
    /// `query`, in sector walk order. Overflows are counted in
    /// `found` for the host to print (sv_world.c:581); the list
    /// is the caller's buffer, as C's `entityList` was.
    pub fn area_entities(
        &self,
        world: &dyn WorldEntities,
        query: &Bounds,
        limit: usize,
        found: &mut Found,
    ) {
        self.sectors.find(
            query,
            limit,
            |n| reach_of_bounds(world.abs_bounds(usize::from(n))),
            found,
        );
    }

    /// `SV_Trace` (sv_world.c:891): sweep through the world, then
    /// the entities filed near the move, skipping `pass`, what it
    /// owns, and what its owner owns (`clip::Scene::trace`).
    /// `pass` is a guest entity number as the game passes it
    /// (`ENTITYNUM_NONE` for none); `found` is the caller's area
    /// scratch, so nested probes cannot clobber each other.
    pub fn trace(
        &self,
        world: &dyn WorldEntities,
        collision: &mut Collision<'_>,
        sweep: Sweep,
        pass: i32,
        found: &mut Found,
    ) -> Result<Probe<Trace>, WorldError> {
        let solid =
            |n: i32| solid_of_clip(world.entity_clip(usize::try_from(n).unwrap_or(usize::MAX)));
        let reach = |n: u16| reach_of_bounds(world.abs_bounds(usize::from(n)));
        let mut scene = Scene {
            space: collision.space,
            scratch: collision.scratch,
            rules: collision.rules,
            solid: &solid,
            reach: &reach,
            trig: collision.trig,
            tally: Tally::default(),
        };
        let value = scene.trace(&self.sectors, found, sweep, pass)?;
        Ok(Probe {
            value,
            tally: scene.tally,
        })
    }

    /// `SV_ClipToEntity` (sv_world.c:879): sweep against entity
    /// `number` alone, whatever its link state
    /// (`clip::Scene::contact`). An entity whose contents the
    /// sweep's mask excludes is not looked at.
    pub fn clip_to_entity(
        &self,
        world: &dyn WorldEntities,
        collision: &mut Collision<'_>,
        sweep: Sweep,
        number: i32,
    ) -> Result<Probe<Trace>, WorldError> {
        let solid =
            |n: i32| solid_of_clip(world.entity_clip(usize::try_from(n).unwrap_or(usize::MAX)));
        let reach = |n: u16| reach_of_bounds(world.abs_bounds(usize::from(n)));
        let mut scene = Scene {
            space: collision.space,
            scratch: collision.scratch,
            rules: collision.rules,
            solid: &solid,
            reach: &reach,
            trig: collision.trig,
            tally: Tally::default(),
        };
        let value = scene.contact(sweep, number)?;
        Ok(Probe {
            value,
            tally: scene.tally,
        })
    }

    /// `SV_PointContents` (sv_world.c:905): the world's contents
    /// at `point`, joined with those of every entity filed there
    /// except `pass` (`clip::Scene::contents`).
    pub fn point_contents(
        &self,
        world: &dyn WorldEntities,
        collision: &mut Collision<'_>,
        point: Vec3,
        pass: i32,
        found: &mut Found,
    ) -> Result<Probe<i32>, WorldError> {
        let solid =
            |n: i32| solid_of_clip(world.entity_clip(usize::try_from(n).unwrap_or(usize::MAX)));
        let reach = |n: u16| reach_of_bounds(world.abs_bounds(usize::from(n)));
        let mut scene = Scene {
            space: collision.space,
            scratch: collision.scratch,
            rules: collision.rules,
            solid: &solid,
            reach: &reach,
            trig: collision.trig,
            tally: Tally::default(),
        };
        let value = scene.contents(&self.sectors, found, point, pass)?;
        Ok(Probe {
            value,
            tally: scene.tally,
        })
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
        Ok(glance(space, eye, target, Doors::Block, no_areas)?)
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
        Ok(glance(space, eye, target, Doors::Ignored, false)?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    // Acceptance tests for the M3.3 fill, contracts in each
    // test's comment. Fixtures follow the `clip` and `vantage`
    // tests: a real `Space` loaded from synthetic BSP lumps, and
    // a guest byte array laid out by `EntityFields::SHARED` with
    // a base offset and a stride past the shared part, so base
    // and stride arithmetic are exercised, not assumed.
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;
    use collision::Scratch;

    const SOLID: i32 = 1;
    const BODY: i32 = 0x0200_0000;
    const NONE: i32 = crate::clip::NO_ENTITY;

    /// Splits on x = 0, 128 and 256 into four leaves, left to
    /// right: solid (no cluster, no area), then clusters 0, 1, 2
    /// in areas 0, 1, 1 (the `vantage` map). A solid wall brush
    /// stands at x 40..56 in the cluster-0 leaf, and inline
    /// model 1 is a brush box x +-16, y +-8, z +-16. Visibility:
    /// clusters 0 and 1 see all, cluster 2 sees only cluster 1.
    /// The world model bounds x -256..512, y/z -256..256, which
    /// is the box `clear_world` builds the sectors for.
    pub(crate) fn map() -> Space {
        let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
        lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();
        // One shader: surface flags 0x10, contents SOLID.
        lumps[1].extend_from_slice(&[0u8; 64]);
        lumps[1].extend_from_slice(&0x10_i32.to_le_bytes());
        lumps[1].extend_from_slice(&SOLID.to_le_bytes());
        // Planes 0..2 split on x; brushes append their own.
        let mut planes: Vec<([f32; 3], f32)> = vec![
            ([1.0, 0.0, 0.0], 128.0),
            ([1.0, 0.0, 0.0], 0.0),
            ([1.0, 0.0, 0.0], 256.0),
        ];
        let mut brushes: Vec<(i32, i32, i32)> = Vec::new();
        let mut sides: Vec<(i32, i32)> = Vec::new();
        let add_brush = |planes: &mut Vec<([f32; 3], f32)>,
                         brushes: &mut Vec<(i32, i32, i32)>,
                         sides: &mut Vec<(i32, i32)>,
                         mins: [f32; 3],
                         maxs: [f32; 3]|
         -> i32 {
            let first = sides.len() as i32;
            for (normal, dist) in [
                ([-1.0, 0.0, 0.0], -mins[0]),
                ([1.0, 0.0, 0.0], maxs[0]),
                ([0.0, -1.0, 0.0], -mins[1]),
                ([0.0, 1.0, 0.0], maxs[1]),
                ([0.0, 0.0, -1.0], -mins[2]),
                ([0.0, 0.0, 1.0], maxs[2]),
            ] {
                sides.push((planes.len() as i32, 0));
                planes.push((normal, dist));
            }
            brushes.push((first, 6, 0));
            brushes.len() as i32 - 1
        };
        let wall = add_brush(
            &mut planes,
            &mut brushes,
            &mut sides,
            [40.0, -64.0, -64.0],
            [56.0, 64.0, 64.0],
        );
        let sub = add_brush(
            &mut planes,
            &mut brushes,
            &mut sides,
            [-16.0, -8.0, -16.0],
            [16.0, 8.0, 16.0],
        );
        for (normal, dist) in &planes {
            for c in normal {
                lumps[2].extend_from_slice(&c.to_le_bytes());
            }
            lumps[2].extend_from_slice(&dist.to_le_bytes());
        }
        // Node 0: x = 128, back to node 1, front to node 2.
        // Node 1: x = 0, back to the solid leaf, front to leaf 1.
        // Node 2: x = 256, back to leaf 2, front to leaf 3.
        for (plane, front, back) in [(0_i32, 2_i32, 1_i32), (1, -2, -1), (2, -4, -3)] {
            for v in [plane, front, back] {
                lumps[3].extend_from_slice(&v.to_le_bytes());
            }
            lumps[3].extend_from_slice(&[0u8; 24]);
        }
        // Leaves: (cluster, area, first brush, brush count); the
        // wall is filed in leaf 1 only.
        lumps[6].extend_from_slice(&wall.to_le_bytes());
        for (cluster, area, first_brush, brush_count) in [
            (-1_i32, -1_i32, 0_i32, 0_i32),
            (0, 0, 0, 1),
            (1, 1, 1, 0),
            (2, 1, 1, 0),
        ] {
            lumps[4].extend_from_slice(&cluster.to_le_bytes());
            lumps[4].extend_from_slice(&area.to_le_bytes());
            lumps[4].extend_from_slice(&[0u8; 24]);
            lumps[4].extend_from_slice(&0_i32.to_le_bytes());
            lumps[4].extend_from_slice(&0_i32.to_le_bytes());
            lumps[4].extend_from_slice(&first_brush.to_le_bytes());
            lumps[4].extend_from_slice(&brush_count.to_le_bytes());
        }
        // Models: the world, then the inline brush box.
        for (mins, maxs, first_brush, brush_count) in [
            (
                [-256.0_f32, -256.0, -256.0],
                [512.0_f32, 256.0, 256.0],
                wall,
                1_i32,
            ),
            ([-16.0_f32, -8.0, -16.0], [16.0_f32, 8.0, 16.0], sub, 1),
        ] {
            for c in mins.iter().chain(maxs.iter()) {
                lumps[7].extend_from_slice(&c.to_le_bytes());
            }
            lumps[7].extend_from_slice(&0_i32.to_le_bytes());
            lumps[7].extend_from_slice(&0_i32.to_le_bytes());
            lumps[7].extend_from_slice(&first_brush.to_le_bytes());
            lumps[7].extend_from_slice(&brush_count.to_le_bytes());
        }
        // Pad the model lump past the capsule handle (254): the
        // collision world rejects that handle unless the map
        // defines more submodels than it, a C quirk real maps
        // satisfy and this fixture must too for capsule entities
        // to clip at all.
        for _ in 2..255 {
            lumps[7].extend_from_slice(&[0u8; 40]);
        }
        for (first, count, shader) in &brushes {
            for v in [first, count, shader] {
                lumps[8].extend_from_slice(&v.to_le_bytes());
            }
        }
        for (plane, shader) in &sides {
            lumps[9].extend_from_slice(&plane.to_le_bytes());
            lumps[9].extend_from_slice(&shader.to_le_bytes());
        }
        lumps[16].extend_from_slice(&3_i32.to_le_bytes());
        lumps[16].extend_from_slice(&1_i32.to_le_bytes());
        lumps[16].extend_from_slice(&[0b111, 0b111, 0b010]);
        let mut out = Vec::new();
        out.extend_from_slice(b"IBSP");
        out.extend_from_slice(&46_i32.to_le_bytes());
        let mut offset = 8 + 17 * 8;
        for lump in &lumps {
            out.extend_from_slice(&(offset as i32).to_le_bytes());
            out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
            offset += lump.len();
        }
        for lump in &lumps {
            out.extend_from_slice(lump);
        }
        let mut space = Space::default();
        space.load(&out, &mut Scratch::default()).unwrap();
        space
    }

    const BASE: usize = 64;
    const STRIDE: usize = 1024;
    const COUNT: usize = 16;

    fn layout() -> GuestLayout {
        GuestLayout {
            base: BASE,
            stride: STRIDE,
            count: COUNT,
            fields: EntityFields::SHARED,
        }
    }

    /// Guest memory full of sentinel bytes, so a write landing
    /// anywhere but its field shows.
    fn memory() -> Vec<u8> {
        vec![0xA5; BASE + STRIDE * COUNT]
    }

    fn put_i32(memory: &mut [u8], number: usize, offset: usize, value: i32) {
        let at = BASE + number * STRIDE + offset;
        memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_vec(memory: &mut [u8], number: usize, offset: usize, value: [f32; 3]) {
        for (i, component) in value.iter().enumerate() {
            put_i32(memory, number, offset + 4 * i, component.to_bits() as i32);
        }
    }

    /// A stock player-shaped entity at `origin`, ownerless,
    /// unlinked, every field the world reads set.
    fn spawn(memory: &mut [u8], number: usize, origin: [f32; 3]) {
        let f = EntityFields::SHARED;
        put_i32(memory, number, f.number, number as i32);
        put_i32(memory, number, f.solid, 0);
        put_i32(memory, number, f.modelindex, 0);
        put_i32(memory, number, f.linked, 0);
        put_i32(memory, number, f.linkcount, 0);
        put_i32(memory, number, f.sv_flags, 0);
        put_i32(memory, number, f.single_client, 0);
        put_i32(memory, number, f.bmodel, 0);
        put_vec(memory, number, f.mins, [-15.0, -15.0, -24.0]);
        put_vec(memory, number, f.maxs, [15.0, 15.0, 32.0]);
        put_i32(memory, number, f.contents, BODY);
        put_vec(memory, number, f.absmin, [0.0; 3]);
        put_vec(memory, number, f.absmax, [0.0; 3]);
        put_vec(memory, number, f.origin, origin);
        put_vec(memory, number, f.angles, [0.0; 3]);
        put_i32(memory, number, f.owner, NONE);
    }

    fn guest(memory: &mut [u8]) -> GuestEntities<'_> {
        GuestEntities::new(memory, layout())
    }

    fn server(space: &Space) -> Server {
        let mut server = Server::new();
        server.resize(0, COUNT);
        server.clear_world(space).unwrap();
        server
    }

    fn filed(server: &Server) -> usize {
        (0..64).map(|i| server.sectors().count(i)).sum()
    }

    fn shot(from: [f32; 3], to: [f32; 3], mask: i32) -> Sweep {
        Sweep {
            start: Vec3(from),
            end: Vec3(to),
            bounds: collision::Bounds::default(),
            mask,
            capsule: false,
        }
    }

    fn trig(angle: f64) -> (f64, f64) {
        (angle.sin(), angle.cos())
    }

    #[test]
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
        let space = map();
        let mut server = server(&space);
        let mut memory = memory();
        spawn(&mut memory, 0, [64.0, 0.0, 0.0]);
        spawn(&mut memory, 1, [320.0, 0.0, 0.0]);

        let report = server.link_entity(&mut guest(&mut memory), &space, 0);
        assert_eq!(
            report,
            LinkReport {
                linked: true,
                crowded: 0
            }
        );
        let report = server.link_entity(&mut guest(&mut memory), &space, 1);
        assert!(report.linked);
        assert_eq!(filed(&server), 2);
        let sectors_of = |server: &Server| {
            (0..64)
                .filter(|&i| server.sectors().count(i) > 0)
                .collect::<Vec<_>>()
        };
        assert_eq!(sectors_of(&server).len(), 2, "different sectors");

        let view = guest(&mut memory);
        let e0 = view.entity(0);
        assert!(e0.linked());
        assert_eq!(e0.linkcount(), 1);
        assert_eq!(e0.solid(), (64 << 16) | (24 << 8) | 15);
        assert_eq!(e0.absmin(), [48.0, -16.0, -25.0]);
        assert_eq!(e0.absmax(), [80.0, 16.0, 33.0]);
        assert_eq!(view.entity(1).linkcount(), 1);
        assert_eq!(server.entities()[0].areas, [0, -1]);
        assert_eq!(server.entities()[0].clusters[0], 0);
        assert_eq!(server.entities()[0].cluster_count, 1);
        assert!(server.entities()[0].linked);
        assert_eq!(server.entities()[1].areas, [1, -1]);
        assert_eq!(server.entities()[1].clusters[0], 2);
        let footprint = server.entities()[1].footprint();
        assert_eq!(footprint.areas, [1, -1]);
        assert_eq!(footprint.clusters[0], 2);
        assert_eq!(footprint.cluster_count, 1);

        // Relink entity 0 from the cluster-1 leaf.
        put_vec(
            &mut memory,
            0,
            EntityFields::SHARED.origin,
            [192.0, 0.0, 0.0],
        );
        let before = sectors_of(&server);
        let report = server.link_entity(&mut guest(&mut memory), &space, 0);
        assert!(report.linked);
        assert_eq!(filed(&server), 2, "filed once, in the new sector");
        assert_ne!(sectors_of(&server), before);
        assert_eq!(guest(&mut memory).entity(0).linkcount(), 2);
        assert_eq!(server.entities()[0].areas, [1, -1]);
        assert_eq!(server.entities()[0].clusters[0], 1);

        server.unlink_entity(&mut guest(&mut memory), 0);
        assert_eq!(filed(&server), 1);
        assert!(!guest(&mut memory).entity(0).linked());
        assert!(!server.entities()[0].linked);
        assert_eq!(server.entities()[0].areas, [1, -1], "left recorded");
        assert_eq!(server.entities()[0].cluster_count, 1);

        server.unlink_entity(&mut guest(&mut memory), 0);
        assert_eq!(filed(&server), 1);
        assert_eq!(guest(&mut memory).entity(0).linkcount(), 2);
    }

    #[test]
    fn link_outside_the_world_stays_unfiled() {
        // An entity whose abs box touches no leaf: `LinkReport`
        // not linked, not filed, `linkcount` not incremented, but
        // `s.solid`, abs box, areas ([-1, -1]), and clusters
        // (none) still written (sv_world.c:453). A previously
        // linked entity relinked outside: unfiled and `r.linked`
        // cleared by the unfile-first step (sv_world.c:440).
        // With a map loaded every box touches some leaf, solid
        // ones included, so no leaf is the no-map case, exactly
        // where C's `CM_BoxLeafnums` also returns none.
        let space = map();
        let nowhere = Space::default();
        let mut server = server(&space);
        let mut memory = memory();
        spawn(&mut memory, 0, [64.0, 0.0, 0.0]);

        let report = server.link_entity(&mut guest(&mut memory), &nowhere, 0);
        assert_eq!(
            report,
            LinkReport {
                linked: false,
                crowded: 0
            }
        );
        assert_eq!(filed(&server), 0);
        let view = guest(&mut memory);
        assert_eq!(view.entity(0).linkcount(), 0);
        assert!(!view.entity(0).linked());
        assert_eq!(view.entity(0).solid(), (64 << 16) | (24 << 8) | 15);
        assert_eq!(view.entity(0).absmin(), [48.0, -16.0, -25.0]);
        assert_eq!(server.entities()[0].areas, [-1, -1]);
        assert_eq!(server.entities()[0].cluster_count, 0);
        assert!(!server.entities()[0].linked);

        // Link for real, then relink outside: the unfile-first
        // step takes it out of the sectors and clears the flag.
        assert!(
            server
                .link_entity(&mut guest(&mut memory), &space, 0)
                .linked
        );
        assert_eq!(filed(&server), 1);
        let report = server.link_entity(&mut guest(&mut memory), &nowhere, 0);
        assert!(!report.linked);
        assert_eq!(filed(&server), 0);
        assert!(!guest(&mut memory).entity(0).linked());
        assert_eq!(guest(&mut memory).entity(0).linkcount(), 1);
        assert_eq!(server.entities()[0].areas, [-1, -1]);

        // An entity standing in the solid leaf is filed all the
        // same, with no area and no cluster: the stock quirk
        // behind "outside the world" being near-unreachable.
        spawn(&mut memory, 1, [-64.0, 0.0, 0.0]);
        let report = server.link_entity(&mut guest(&mut memory), &space, 1);
        assert!(report.linked);
        assert_eq!(filed(&server), 1);
        assert_eq!(server.entities()[1].areas, [-1, -1]);
        assert_eq!(server.entities()[1].cluster_count, 0);
    }

    #[test]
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
        let space = map();
        let mut server = server(&space);
        let mut memory = memory();
        for (number, x) in [(0, 64.0), (1, 192.0), (2, 320.0), (3, 64.0)] {
            spawn(&mut memory, number, [x, 0.0, 0.0]);
            assert!(
                server
                    .link_entity(&mut guest(&mut memory), &space, number)
                    .linked
            );
        }
        let whole = Bounds {
            mins: [-256.0, -256.0, -256.0],
            maxs: [512.0, 256.0, 256.0],
        };
        let mut found = Found::default();
        server.area_entities(&guest(&mut memory), &whole, 16, &mut found);
        assert_eq!(found.numbers, vec![2, 1, 3, 0]);
        assert_eq!(found.overflows, 0);

        // Move entity 0's abs box out of the query in the guest,
        // without relinking: membership follows the box.
        put_vec(
            &mut memory,
            0,
            EntityFields::SHARED.absmin,
            [48.0, 1000.0, -25.0],
        );
        put_vec(
            &mut memory,
            0,
            EntityFields::SHARED.absmax,
            [80.0, 1032.0, 33.0],
        );
        server.area_entities(&guest(&mut memory), &whole, 16, &mut found);
        assert_eq!(found.numbers, vec![2, 1, 3]);
        put_vec(
            &mut memory,
            0,
            EntityFields::SHARED.absmin,
            [48.0, -16.0, -25.0],
        );
        put_vec(
            &mut memory,
            0,
            EntityFields::SHARED.absmax,
            [80.0, 16.0, 33.0],
        );

        server.area_entities(&guest(&mut memory), &whole, 2, &mut found);
        assert_eq!(found.numbers, vec![2, 1]);
        assert_eq!(found.overflows, 1, "the lower sector turned one away");
        server.area_entities(&guest(&mut memory), &whole, 3, &mut found);
        assert_eq!(found.numbers, vec![2, 1, 3]);
        assert_eq!(found.overflows, 1);
    }

    #[test]
    fn trace_hits_world_then_nearest_entity() {
        // A sweep that hits the world first reports
        // `WORLD_ENTITY`; one that misses the world and hits a
        // filed box entity reports that entity's `s.number` (not
        // its index, when the two differ) at the nearer fraction.
        // `pass` skips itself, its missiles, and its owner's
        // other missiles; a contents mask excluding an entity
        // skips it; an unlinked entity is not hit. The tally
        // carries the effort and any area overflows.
        let space = map();
        let mut server = server(&space);
        let mut memory = memory();
        // Along y = 100, clear of the wall: 0 shoots, 1 is its
        // missile, 2 owns 0, 3 is 2's other missile, 4 is a
        // stranger, 5 is never linked.
        let cast = [
            (0, 0.0, 2),
            (1, 100.0, 0),
            (2, 450.0, NONE),
            (3, 150.0, 2),
            (4, 250.0, NONE),
            (5, 180.0, NONE),
        ];
        for (number, x, owner) in cast {
            spawn(&mut memory, number, [x, 100.0, 0.0]);
            put_i32(&mut memory, number, EntityFields::SHARED.owner, owner);
        }
        put_i32(&mut memory, 4, EntityFields::SHARED.number, 77);
        for number in 0..5 {
            assert!(
                server
                    .link_entity(&mut guest(&mut memory), &space, number)
                    .linked
            );
        }
        let mut space = space;
        let mut scratch = Scratch::default();
        let mut found = Found::default();
        let probe = |server: &Server,
                     memory: &mut [u8],
                     space: &mut Space,
                     scratch: &mut Scratch,
                     found: &mut Found,
                     sweep: Sweep,
                     pass: i32| {
            let mut collision = Collision {
                space,
                scratch,
                rules: Rules::default(),
                trig: &trig,
            };
            server
                .trace(&guest(memory), &mut collision, sweep, pass, found)
                .unwrap()
        };

        // Through the wall at y = 0: the world wins.
        let hit = probe(
            &server,
            &mut memory,
            &mut space,
            &mut scratch,
            &mut found,
            shot([-100.0, 0.0, 0.0], [400.0, 0.0, 0.0], SOLID | BODY),
            NONE,
        );
        assert_eq!(hit.value.entity_num, crate::clip::WORLD_ENTITY);
        assert!((hit.value.fraction - 0.28).abs() < 0.01, "{hit:?}");
        assert!(hit.tally.effort.traces > 0);

        // Along y = 100 passing entity 0: itself, its missile,
        // its owner and the owner's other missile are skipped,
        // the unlinked 5 is not filed, so the stranger at 250
        // is hit and reports its `s.number`.
        let hit = probe(
            &server,
            &mut memory,
            &mut space,
            &mut scratch,
            &mut found,
            shot([-100.0, 100.0, 0.0], [500.0, 100.0, 0.0], SOLID | BODY),
            0,
        );
        assert_eq!(hit.value.entity_num, 77);
        assert!((hit.value.end_pos.0[0] - 235.0).abs() < 0.5, "{hit:?}");

        // A mask that excludes bodies hits nothing on that line.
        let miss = probe(
            &server,
            &mut memory,
            &mut space,
            &mut scratch,
            &mut found,
            shot([-100.0, 100.0, 0.0], [500.0, 100.0, 0.0], SOLID),
            NONE,
        );
        assert_eq!(miss.value.fraction, 1.0);
        assert_eq!(miss.value.entity_num, NONE);
    }

    #[test]
    fn clip_to_entity_capsule_vs_box() {
        // The same bounds with and without `SVF_CAPSULE`: a sweep
        // through the box's corner region hits the box and
        // misses the capsule. A brush entity clips against its
        // inline model turned by its angles; a box entity does
        // not turn. Contents-mask exclusion returns fraction 1
        // without looking; an unknown inline model is
        // `WorldError::Clip(ClipError::BadModel)`, not a panic.
        let space = map();
        let server = server(&space);
        let mut memory = memory();
        let f = EntityFields::SHARED;
        // Entity 0: a +-16 cube at x = 200, box or capsule.
        spawn(&mut memory, 0, [200.0, 0.0, 0.0]);
        put_vec(&mut memory, 0, f.mins, [-16.0, -16.0, -16.0]);
        put_vec(&mut memory, 0, f.maxs, [16.0, 16.0, 16.0]);
        // Entity 1: brush model 1 (x +-16, y +-8) yawed 90
        // degrees, so its long side faces y.
        spawn(&mut memory, 1, [200.0, 0.0, 0.0]);
        put_i32(&mut memory, 1, f.bmodel, 1);
        put_i32(&mut memory, 1, f.modelindex, 1);
        put_vec(&mut memory, 1, f.angles, [0.0, 90.0, 0.0]);
        // Entity 2: the same bounds as a box, same yaw; boxes do
        // not turn.
        spawn(&mut memory, 2, [200.0, 0.0, 0.0]);
        put_vec(&mut memory, 2, f.mins, [-16.0, -8.0, -16.0]);
        put_vec(&mut memory, 2, f.maxs, [16.0, 8.0, 16.0]);
        put_vec(&mut memory, 2, f.angles, [0.0, 90.0, 0.0]);
        // Entity 3: a brush entity naming a model the map lacks.
        spawn(&mut memory, 3, [200.0, 0.0, 0.0]);
        put_i32(&mut memory, 3, f.bmodel, 1);
        put_i32(&mut memory, 3, f.modelindex, 999);

        let mut space = space;
        let mut scratch = Scratch::default();
        let clip = |memory: &mut [u8],
                    space: &mut Space,
                    scratch: &mut Scratch,
                    sweep: Sweep,
                    number: i32| {
            let mut collision = Collision {
                space,
                scratch,
                rules: Rules::default(),
                trig: &trig,
            };
            server.clip_to_entity(&guest(memory), &mut collision, sweep, number)
        };

        // Through the corner region y = z = 15: the box is hit.
        let corner = shot([150.0, 15.0, 15.0], [250.0, 15.0, 15.0], SOLID | BODY);
        let hit = clip(&mut memory, &mut space, &mut scratch, corner, 0).unwrap();
        assert!(hit.value.fraction < 1.0, "{hit:?}");
        assert_eq!(hit.value.entity_num, 0);
        // The capsule inside the same bounds is missed there.
        put_i32(&mut memory, 0, f.sv_flags, SVF_CAPSULE);
        let miss = clip(&mut memory, &mut space, &mut scratch, corner, 0).unwrap();
        assert_eq!(miss.value.fraction, 1.0, "{miss:?}");
        put_i32(&mut memory, 0, f.sv_flags, 0);

        // Along y = 12 the turned brush model reaches (long side
        // now on y); the unturned box with the same bounds does
        // not.
        let side = shot([150.0, 12.0, 0.0], [250.0, 12.0, 0.0], SOLID | BODY);
        let hit = clip(&mut memory, &mut space, &mut scratch, side, 1).unwrap();
        assert!(hit.value.fraction < 1.0, "{hit:?}");
        let miss = clip(&mut memory, &mut space, &mut scratch, side, 2).unwrap();
        assert_eq!(miss.value.fraction, 1.0, "{miss:?}");

        // A mask excluding the entity's contents is not looked
        // at, even dead center.
        let center = shot([150.0, 0.0, 0.0], [250.0, 0.0, 0.0], SOLID);
        let miss = clip(&mut memory, &mut space, &mut scratch, center, 0).unwrap();
        assert_eq!(miss.value.fraction, 1.0);

        let bad = clip(
            &mut memory,
            &mut space,
            &mut scratch,
            shot([150.0, 0.0, 0.0], [250.0, 0.0, 0.0], SOLID | BODY),
            3,
        );
        assert_eq!(bad, Err(WorldError::Clip(ClipError::BadModel)));
    }

    #[test]
    fn point_contents_joins_world_and_entities() {
        // A point inside the world solid and a filed entity
        // reports both contents joined; `pass` excludes its own
        // entity; an entity filed elsewhere contributes nothing.
        let space = map();
        let mut server = server(&space);
        let mut memory = memory();
        spawn(&mut memory, 0, [48.0, 0.0, 0.0]);
        spawn(&mut memory, 1, [320.0, 0.0, 0.0]);
        for number in [0, 1] {
            assert!(
                server
                    .link_entity(&mut guest(&mut memory), &space, number)
                    .linked
            );
        }
        let mut space = space;
        let mut scratch = Scratch::default();
        let mut found = Found::default();
        let contents = |memory: &mut [u8],
                        space: &mut Space,
                        scratch: &mut Scratch,
                        found: &mut Found,
                        point: Vec3,
                        pass: i32| {
            let mut collision = Collision {
                space,
                scratch,
                rules: Rules::default(),
                trig: &trig,
            };
            server
                .point_contents(&guest(memory), &mut collision, point, pass, found)
                .unwrap()
                .value
        };
        // Inside the wall (x 40..56) and entity 0's box.
        assert_eq!(
            contents(
                &mut memory,
                &mut space,
                &mut scratch,
                &mut found,
                Vec3([48.0, 0.0, 0.0]),
                NONE
            ),
            SOLID | BODY
        );
        assert_eq!(
            contents(
                &mut memory,
                &mut space,
                &mut scratch,
                &mut found,
                Vec3([48.0, 0.0, 0.0]),
                0
            ),
            SOLID
        );
        // Entity 1's box alone, away from the wall.
        assert_eq!(
            contents(
                &mut memory,
                &mut space,
                &mut scratch,
                &mut found,
                Vec3([320.0, 0.0, 0.0]),
                NONE
            ),
            BODY
        );
        assert_eq!(
            contents(
                &mut memory,
                &mut space,
                &mut scratch,
                &mut found,
                Vec3([192.0, 100.0, 0.0]),
                NONE
            ),
            0
        );
    }

    #[test]
    fn in_pvs_doors_block_only_when_counted() {
        // Two points in clusters that see each other but in
        // areas joined only through a closed portal:
        // `in_pvs` false, `in_pvs_ignore_portals` true; opening
        // the portal (or `no_areas`) makes `in_pvs` true. A
        // target cluster outside the eye's PVS row is unseen by
        // both. No map loaded is `WorldError::Blind`, not false.
        let mut space = map();
        let server = Server::new();
        let c0 = Vec3([64.0, 0.0, 0.0]);
        let c1 = Vec3([192.0, 0.0, 0.0]);
        let c2 = Vec3([320.0, 0.0, 0.0]);
        assert!(!server.in_pvs(&space, c0, c1, false).unwrap().seen);
        assert!(server.in_pvs_ignore_portals(&space, c0, c1).unwrap().seen);
        assert!(server.in_pvs(&space, c0, c1, true).unwrap().seen);
        space.set_area_portal(0, 1, true).unwrap();
        assert!(server.in_pvs(&space, c0, c1, false).unwrap().seen);
        // Cluster 2's row lights only cluster 1.
        assert!(!server.in_pvs(&space, c2, c0, false).unwrap().seen);
        assert!(!server.in_pvs_ignore_portals(&space, c2, c0).unwrap().seen);
        assert_eq!(
            server.in_pvs(&Space::default(), c0, c1, false),
            Err(WorldError::Blind(Blind::NoMap))
        );
    }

    #[test]
    fn clear_world_forgets_filings() {
        // Link entities, clear the world against the same map:
        // sector counts zero, area queries find nothing, guest
        // `r.linked` and recorded areas/clusters untouched
        // (C clears only the index, sv_world.c:223). Clearing
        // with no map loaded is `WorldError::NoWorldModel`.
        // Relinking after a clear files normally.
        let space = map();
        let mut server = server(&space);
        let mut memory = memory();
        spawn(&mut memory, 0, [64.0, 0.0, 0.0]);
        spawn(&mut memory, 1, [320.0, 0.0, 0.0]);
        for number in [0, 1] {
            assert!(
                server
                    .link_entity(&mut guest(&mut memory), &space, number)
                    .linked
            );
        }
        assert_eq!(filed(&server), 2);

        server.clear_world(&space).unwrap();
        assert_eq!(filed(&server), 0);
        let mut found = Found::default();
        server.area_entities(
            &guest(&mut memory),
            &Bounds {
                mins: [-256.0, -256.0, -256.0],
                maxs: [512.0, 256.0, 256.0],
            },
            16,
            &mut found,
        );
        assert!(found.numbers.is_empty());
        assert!(
            guest(&mut memory).entity(0).linked(),
            "guest flag untouched"
        );
        assert!(server.entities()[0].linked, "recorded flag untouched");
        assert_eq!(server.entities()[0].areas, [0, -1]);
        assert_eq!(server.entities()[1].clusters[0], 2);

        assert_eq!(
            server.clear_world(&Space::default()),
            Err(WorldError::NoWorldModel)
        );

        let report = server.link_entity(&mut guest(&mut memory), &space, 0);
        assert!(report.linked);
        assert_eq!(filed(&server), 1);
        assert_eq!(guest(&mut memory).entity(0).linkcount(), 2);
    }

    #[test]
    fn native_world_answers_the_same_queries_as_the_guest_view() {
        // The WorldEntities split: a native game's dense vectors
        // and the QVM guest view sit behind one trait, and the
        // server link, area, trace, and contents queries answer
        // the same for both. Linking writes solid, abs box,
        // linked, and linkcount back into whichever world it was
        // handed; nothing is mirrored host-side.
        use game_api::NativeWorld;
        let space = map();
        let mut server = server(&space);
        let mut world = NativeWorld::new(COUNT, 2);
        for (number, origin) in [(0, [64.0, 0.0, 0.0]), (1, [320.0, 100.0, 0.0])] {
            let entity = &mut world.entities[number];
            entity.set_number(number as i32);
            entity.mins = [-15.0, -15.0, -24.0];
            entity.maxs = [15.0, 15.0, 32.0];
            entity.contents = BODY;
            entity.origin = origin;
            entity.owner = NONE;
            assert!(server.link_entity(&mut world, &space, number).linked);
        }
        assert_eq!(filed(&server), 2);
        let e0 = WorldEntities::entity(&world, 0);
        assert!(e0.linked);
        assert_eq!(e0.linkcount, 1);
        assert_eq!(e0.solid(), (64 << 16) | (24 << 8) | 15);
        assert_eq!(e0.absmin, [48.0, -16.0, -25.0]);
        assert_eq!(e0.absmax, [80.0, 16.0, 33.0]);

        let whole = Bounds {
            mins: [-256.0, -256.0, -256.0],
            maxs: [512.0, 256.0, 256.0],
        };
        let mut found = Found::default();
        server.area_entities(&world, &whole, 16, &mut found);
        assert_eq!(found.numbers, vec![1, 0]);

        let mut space = space;
        let mut scratch = Scratch::default();
        let mut collision = Collision {
            space: &mut space,
            scratch: &mut scratch,
            rules: Rules::default(),
            trig: &trig,
        };
        // Along y = 100 the sweep meets entity 1's box.
        let hit = server
            .trace(
                &world,
                &mut collision,
                shot([-100.0, 100.0, 0.0], [500.0, 100.0, 0.0], SOLID | BODY),
                NONE,
                &mut found,
            )
            .unwrap();
        assert_eq!(hit.value.entity_num, 1);
        assert!((hit.value.end_pos.0[0] - 305.0).abs() < 0.5, "{hit:?}");
        let contents = server
            .point_contents(
                &world,
                &mut collision,
                Vec3([64.0, 0.0, 0.0]),
                NONE,
                &mut found,
            )
            .unwrap()
            .value;
        assert_eq!(contents, BODY);

        server.unlink_entity(&mut world, 0);
        assert_eq!(filed(&server), 1);
        assert!(!WorldEntities::entity(&world, 0).linked);

        // Player state rides the same split.
        WorldEntities::write_player_ping(&mut world, 1, 33);
        assert_eq!(WorldEntities::player_state(&world, 1)[113].as_i32(), 33);
        assert_eq!(WorldEntities::player_count(&world), 2);
    }

    #[test]
    fn guest_view_trait_reads_match_the_inherent_view() {
        // The QVM adapter form of WorldEntities reads and writes
        // the same guest fields the inherent view does, and the
        // player reads answer once the layout is named.
        let mut memory = memory();
        spawn(&mut memory, 2, [64.0, 0.0, 0.0]);
        let players = PlayerLayout {
            base: BASE,
            stride: STRIDE,
            count: 2,
        };
        let mut view = guest(&mut memory).with_players(players);
        assert_eq!(WorldEntities::count(&view), COUNT);
        let shared = WorldEntities::entity(&view, 2);
        assert_eq!(shared.number(), 2);
        assert_eq!(shared.origin, [64.0, 0.0, 0.0]);
        assert_eq!(shared.contents, BODY);
        assert_eq!(shared.owner, NONE);
        WorldEntities::set_linked(&mut view, 2, true);
        WorldEntities::bump_linkcount(&mut view, 2);
        WorldEntities::set_number(&mut view, 2, 9);
        WorldEntities::set_bounds(&mut view, 2, [-8.0, -8.0, -8.0], [8.0, 8.0, 8.0]);
        WorldEntities::set_contents(&mut view, 2, -1);
        WorldEntities::set_bmodel(&mut view, 2, true);
        WorldEntities::set_modelindex(&mut view, 2, 4);
        WorldEntities::set_sv_flags(&mut view, 2, game_api::sv_flags::BOT);
        assert!(view.entity(2).linked());
        assert!(WorldEntities::is_linked(&view, 2));
        assert_eq!(view.entity(2).linkcount(), 1);
        assert_eq!(view.entity(2).number(), 9);
        assert_eq!(view.entity(2).mins(), [-8.0; 3]);
        assert_eq!(view.entity(2).maxs(), [8.0; 3]);
        assert_eq!(view.entity(2).contents(), -1);
        assert!(view.entity(2).bmodel());
        assert_eq!(view.entity(2).modelindex(), 4);
        assert_eq!(WorldEntities::sv_flags(&view, 2), game_api::sv_flags::BOT);
        let clip = WorldEntities::entity_clip(&view, 2);
        assert_eq!(clip.number, 9);
        assert_eq!(clip.modelindex, 4);
        assert!(clip.bmodel);
        let meta = WorldEntities::snapshot_meta(&view, 2);
        assert!(meta.linked);
        assert_eq!(meta.number, 9);
        assert_eq!(meta.sv_flags, game_api::sv_flags::BOT);
        assert_eq!(WorldEntities::entity_state(&view, 2)[0].as_i32(), 9);
        assert_eq!(WorldEntities::player_count(&view), 2);
        WorldEntities::write_player_ping(&mut view, 0, 44);
        assert_eq!(WorldEntities::player_state(&view, 0)[113].as_i32(), 44);
        // Without a named layout, player reads are an empty world.
        let bare = guest(&mut memory);
        assert_eq!(WorldEntities::player_count(&bare), 0);
        assert_eq!(WorldEntities::player_state(&bare, 0)[113].as_i32(), 0);
    }

    #[test]
    fn hot_paths_avoid_full_shared_entity_copies() {
        // Count full SharedEntity copies vs narrow queries across
        // link, area, trace, clip_to_entity, and point_contents:
        // full entity() copies must be 0 on every hot path.
        use core::cell::Cell;
        use game_api::NativeWorld;

        struct CountingWorld {
            inner: NativeWorld,
            full_copies: Cell<usize>,
            narrow_bounds: Cell<usize>,
            narrow_body: Cell<usize>,
            narrow_clip: Cell<usize>,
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
                self.inner.is_linked(number)
            }
            fn sv_flags(&self, number: usize) -> i32 {
                self.inner.sv_flags(number)
            }
            fn abs_bounds(&self, number: usize) -> ([f32; 3], [f32; 3]) {
                self.narrow_bounds.set(self.narrow_bounds.get() + 1);
                self.inner.abs_bounds(number)
            }
            fn entity_body(&self, number: usize) -> EntityBody {
                self.narrow_body.set(self.narrow_body.get() + 1);
                self.inner.entity_body(number)
            }
            fn entity_clip(&self, number: usize) -> EntityClip {
                self.narrow_clip.set(self.narrow_clip.get() + 1);
                self.inner.entity_clip(number)
            }
            fn snapshot_meta(&self, number: usize) -> EntitySnapshotMeta {
                self.inner.snapshot_meta(number)
            }
            fn portal_fields(&self, number: usize) -> ([f32; 3], [f32; 3], i32) {
                self.inner.portal_fields(number)
            }
            fn entity_state(&self, number: usize) -> abi::EntityState {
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

        let mut space = map();
        let mut srv = server(&space);
        let mut inner = NativeWorld::new(COUNT, 2);
        for (number, origin) in [(0, [64.0, 0.0, 0.0]), (1, [320.0, 100.0, 0.0])] {
            let e = &mut inner.entities[number];
            e.set_number(number as i32);
            e.mins = [-15.0, -15.0, -24.0];
            e.maxs = [15.0, 15.0, 32.0];
            e.contents = BODY;
            e.origin = origin;
            e.owner = NONE;
        }
        let mut world = CountingWorld {
            inner,
            full_copies: Cell::new(0),
            narrow_bounds: Cell::new(0),
            narrow_body: Cell::new(0),
            narrow_clip: Cell::new(0),
        };
        assert!(srv.link_entity(&mut world, &space, 0).linked);
        assert!(srv.link_entity(&mut world, &space, 1).linked);
        let mut found = Found::default();
        srv.area_entities(
            &world,
            &Bounds {
                mins: [-256.0; 3],
                maxs: [512.0; 3],
            },
            16,
            &mut found,
        );
        assert_eq!(found.numbers.len(), 2);
        let mut scratch = Scratch::default();
        let mut collision = Collision {
            space: &mut space,
            scratch: &mut scratch,
            rules: Rules::default(),
            trig: &trig,
        };
        let hit = srv
            .trace(
                &world,
                &mut collision,
                shot([-100.0, 100.0, 0.0], [500.0, 100.0, 0.0], SOLID | BODY),
                NONE,
                &mut found,
            )
            .unwrap();
        assert_eq!(hit.value.entity_num, 1);
        let clip_hit = srv
            .clip_to_entity(
                &world,
                &mut collision,
                shot([200.0, 100.0, 0.0], [400.0, 100.0, 0.0], BODY),
                1,
            )
            .unwrap();
        assert_eq!(clip_hit.value.entity_num, 1);
        let contents = srv
            .point_contents(
                &world,
                &mut collision,
                Vec3([64.0, 0.0, 0.0]),
                NONE,
                &mut found,
            )
            .unwrap()
            .value;
        assert_eq!(contents, BODY);

        assert_eq!(
            world.full_copies.get(),
            0,
            "hot paths must never call full SharedEntity copy"
        );
        assert_eq!(world.narrow_body.get(), 2);
        assert!(world.narrow_bounds.get() >= 2);
        assert!(world.narrow_clip.get() >= 3);
    }

    #[test]
    fn guest_view_reads_guest_memory_only() {
        // Field reads and writes land at base + number * stride
        // + offset and nowhere else (sentinel bytes around the
        // entity survive). A number past `count` but inside the
        // slice reads what is there, as C does; a read past the
        // slice reads zero and a write past it is dropped,
        // neither panics.
        let mut memory = memory();
        spawn(&mut memory, 2, [64.0, 0.0, 0.0]);
        let before = memory.clone();
        {
            let mut view = guest(&mut memory);
            view.entity_mut(2).set_solid(0x1234_5678);
            view.entity_mut(2).set_linked(true);
            view.entity_mut(2).bump_linkcount();
        }
        let f = EntityFields::SHARED;
        for (index, (was, now)) in before.iter().zip(memory.iter()).enumerate() {
            let entity_at = BASE + 2 * STRIDE;
            let in_written = [f.solid, f.linked, f.linkcount]
                .iter()
                .any(|&offset| (entity_at + offset..entity_at + offset + 4).contains(&index));
            if !in_written {
                assert_eq!(was, now, "byte {index} outside the written fields");
            }
        }
        let view = guest(&mut memory);
        assert_eq!(view.count(), COUNT);
        assert_eq!(view.layout(), layout());
        assert_eq!(view.entity(2).solid(), 0x1234_5678);
        assert!(view.entity(2).linked());
        assert_eq!(view.entity(2).linkcount(), 1);
        assert_eq!(view.entity(2).origin(), [64.0, 0.0, 0.0]);

        // Past `count`, inside the slice: reads what is there.
        let mut wide = vec![0u8; BASE + STRIDE * (COUNT + 4)];
        put_i32(&mut wide, COUNT + 2, f.number, 4242);
        assert_eq!(guest(&mut wide).entity(COUNT + 2).number(), 4242);

        // Past the slice: reads zero, writes dropped.
        let mut view = guest(&mut memory);
        assert_eq!(view.entity(1000).number(), 0);
        assert_eq!(view.entity(usize::MAX).origin(), [0.0; 3]);
        view.entity_mut(1000).set_solid(1);
        view.entity_mut(usize::MAX).set_linked(true);
        assert_eq!(guest(&mut memory).entity(2).solid(), 0x1234_5678);
    }
}

/// Where the guest's player states are: `LocateGameData`'s
/// client base and stride (`SV_GameClientNum`, sv_game.c:54)
/// as offsets into the same guest slice the entities view.
/// The layout rides beside [`GuestEntities`] rather than
/// holding its own slice, so entities and player states can
/// never be read from two different guest memories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerLayout {
    pub base: usize,
    pub stride: usize,
    pub count: usize,
}

impl GuestEntities<'_> {
    /// Seat `seat`'s player state copied out of the guest
    /// (117 words). Snapshot build stores the copy in the
    /// retained frame; the guest original stays the game's.
    /// Reads outside the slice read as zero, as entity reads
    /// do.
    pub fn player_state(&self, layout: PlayerLayout, seat: usize) -> abi::PlayerState {
        let bytes = seat
            .checked_mul(layout.stride)
            .and_then(|at| layout.base.checked_add(at))
            .and_then(|at| self.memory.get(at..))
            .unwrap_or(&[]);
        core::array::from_fn(|i| abi::Word::from_u32(u32::from_le_bytes(word(bytes, i * 4))))
    }

    /// Writes the shown ping into seat `seat`'s guest player
    /// state (`ps->ping`, byte 452 of `playerState_t`;
    /// offsetof verified against q_shared.h 2026-12-24, M3.7),
    /// as ping calculation does for a person. Writes outside
    /// the slice are dropped.
    pub fn write_player_ping(&mut self, layout: PlayerLayout, seat: usize, ping: i32) {
        let Some(at) = seat
            .checked_mul(layout.stride)
            .and_then(|at| layout.base.checked_add(at))
            .and_then(|at| at.checked_add(452))
        else {
            return;
        };
        if let Some(word) = self.memory.get_mut(at..at + 4) {
            word.copy_from_slice(&ping.to_le_bytes());
        }
    }
}

/// The QVM form of the world split: shared fields read and
/// written in guest memory, player states read from the same
/// slice when the layout was named with
/// [`GuestEntities::with_players`]. Without a player layout the
/// player reads answer as an empty world, which is the honest
/// answer for a view that was never told where they live.
impl WorldEntities for GuestEntities<'_> {
    fn count(&self) -> usize {
        self.layout.count
    }

    fn entity(&self, number: usize) -> SharedEntity {
        // The inherent view read, spelled through the type so
        // this does not recurse into the trait method.
        GuestEntities::entity(self, number).shared()
    }

    fn is_linked(&self, number: usize) -> bool {
        GuestEntities::entity(self, number).linked()
    }

    fn sv_flags(&self, number: usize) -> i32 {
        GuestEntities::entity(self, number).sv_flags()
    }

    fn abs_bounds(&self, number: usize) -> ([f32; 3], [f32; 3]) {
        let entity = GuestEntities::entity(self, number);
        (entity.absmin(), entity.absmax())
    }

    fn entity_body(&self, number: usize) -> EntityBody {
        GuestEntities::entity(self, number).entity_body()
    }

    fn entity_clip(&self, number: usize) -> EntityClip {
        GuestEntities::entity(self, number).entity_clip()
    }

    fn snapshot_meta(&self, number: usize) -> EntitySnapshotMeta {
        GuestEntities::entity(self, number).snapshot_meta()
    }

    fn portal_fields(&self, number: usize) -> ([f32; 3], [f32; 3], i32) {
        GuestEntities::entity(self, number).portal_fields()
    }

    fn entity_state(&self, number: usize) -> abi::EntityState {
        GuestEntities::entity(self, number).state()
    }

    fn set_linked(&mut self, number: usize, linked: bool) {
        self.entity_mut(number).set_linked(linked);
    }

    fn bump_linkcount(&mut self, number: usize) {
        self.entity_mut(number).bump_linkcount();
    }

    fn set_solid(&mut self, number: usize, solid: i32) {
        self.entity_mut(number).set_solid(solid);
    }

    fn set_abs_box(&mut self, number: usize, absmin: [f32; 3], absmax: [f32; 3]) {
        self.entity_mut(number).set_abs_box(absmin, absmax);
    }

    fn set_number(&mut self, number: usize, number_value: i32) {
        self.entity_mut(number).set_number(number_value);
    }

    fn set_bounds(&mut self, number: usize, mins: [f32; 3], maxs: [f32; 3]) {
        self.entity_mut(number).set_bounds(mins, maxs);
    }

    fn set_contents(&mut self, number: usize, contents: i32) {
        self.entity_mut(number).set_contents(contents);
    }

    fn set_bmodel(&mut self, number: usize, bmodel: bool) {
        self.entity_mut(number).set_bmodel(bmodel);
    }

    fn set_modelindex(&mut self, number: usize, modelindex: i32) {
        self.entity_mut(number).set_modelindex(modelindex);
    }

    fn set_sv_flags(&mut self, number: usize, sv_flags: i32) {
        self.entity_mut(number).set_sv_flags(sv_flags);
    }

    fn player_count(&self) -> usize {
        self.players.map_or(0, |layout| layout.count)
    }

    fn player_state(&self, seat: usize) -> abi::PlayerState {
        match self.players {
            Some(layout) => GuestEntities::player_state(self, layout, seat),
            None => [abi::Word::default(); 117],
        }
    }

    fn write_player_ping(&mut self, seat: usize, ping: i32) {
        if let Some(layout) = self.players {
            GuestEntities::write_player_ping(self, layout, seat, ping);
        }
    }
}
