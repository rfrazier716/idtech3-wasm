//! Top-level collision world (`Space`), combining loaded BSP geometry,
//! temporary box/capsule bounds, area portals, and debug surface tracking.
use alloc::vec::Vec;

use crate::areas::Areas;
use crate::capsule::CapsuleSpec;
use crate::load::{LoadError, parse_bsp};
use crate::map::{BOX, MapData, SUBMODEL_LIMIT, TempBox, TempShape};
use crate::patch::{DebugSurface, Oddity};
use crate::sweep::{
    DebugHit, Effort, Pose, Rules, Scratch, Sweep, SweepOutcome, Target, Touched, Trace,
    contents_at, leaves_in_box, point_leaf, run_sweep,
};
use crate::vector::{Bounds, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleError {
    Negative(i32),
    MissingSubModel { num_submodels: usize, handle: i32 },
    AboveMax(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AreaError {
    OutOfRange,
    NegativePortalCount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexError {
    OutOfRange,
}

/// Summary returned after loading a BSP into [`Space`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadReport {
    pub oddities: Vec<Oddity>,
}

/// Collision and visibility state for the currently loaded map.
pub struct Space {
    map: Option<MapData>,
    temp_box: TempBox,
    areas: Areas,
    debug_hit: Option<DebugHit>,
    debug_block: [Vec3; 4],
    has_debug_block: bool,
}

impl Default for Space {
    fn default() -> Self {
        Self::new()
    }
}

impl Space {
    pub fn new() -> Self {
        Self {
            map: None,
            temp_box: TempBox::new(),
            areas: Areas::new(0),
            debug_hit: None,
            debug_block: [Vec3::ZERO; 4],
            has_debug_block: false,
        }
    }

    /// Loads a `.bsp` file, replacing any previous map and priming `scratch`.
    pub fn load(&mut self, bytes: &[u8], scratch: &mut Scratch) -> Result<LoadReport, LoadError> {
        self.clear();
        let loaded = parse_bsp(bytes)?;
        scratch.prepare(&loaded.data);
        self.areas = Areas::new(loaded.data.num_areas);
        if !self.has_debug_block
            && let Some(quad) = loaded.first_mixed_quad
        {
            self.debug_block = quad;
            self.has_debug_block = true;
        }
        self.map = Some(loaded.data);
        Ok(LoadReport {
            oddities: loaded.oddities,
        })
    }

    /// Clears the loaded map and debug patch highlight.
    pub fn clear(&mut self) {
        self.map = None;
        self.areas = Areas::new(0);
        self.debug_hit = None;
    }

    pub fn is_loaded(&self) -> bool {
        self.map.is_some()
    }

    pub(crate) fn map_data(&self) -> Option<&MapData> {
        self.map.as_ref()
    }

    pub fn cluster_count(&self) -> usize {
        self.map.as_ref().map_or(0, |m| m.visibility.num_clusters)
    }

    pub fn submodel_count(&self) -> usize {
        self.map.as_ref().map_or(0, |m| m.submodels.len())
    }

    pub fn area_count(&self) -> usize {
        self.areas.len()
    }

    pub fn area_bitset_bytes(&self) -> usize {
        self.areas.bitset_bytes()
    }

    /// NUL-terminated entity lump bytes, or `None` when no map is loaded.
    pub fn entity_bytes(&self) -> Option<&[u8]> {
        self.map.as_ref().map(|m| m.entity_text.as_slice())
    }

    pub fn submodel_handle(&self, index: i32) -> Result<i32, IndexError> {
        let count = self.submodel_count();
        if index < 0 || (index as usize) >= count {
            return Err(IndexError::OutOfRange);
        }
        Ok(index)
    }

    pub fn set_temp_box(&mut self, bounds: Bounds, as_capsule: bool) -> TempShape {
        self.temp_box.update(bounds, as_capsule)
    }

    pub fn bounds_of(&self, handle: i32) -> Result<Bounds, HandleError> {
        match self.resolve_handle(handle)? {
            ResolvedHandle::World => {
                Ok(self.map.as_ref().expect("world exists").submodels[0].bounds)
            }
            ResolvedHandle::SubModel(idx) => {
                Ok(self.map.as_ref().expect("submodel exists").submodels[idx].bounds)
            }
            ResolvedHandle::TempBox => Ok(self.temp_box.bounds),
        }
    }

    pub fn cluster_of_leaf(&self, leaf: i32) -> Result<i32, IndexError> {
        let map = self.map.as_ref().ok_or(IndexError::OutOfRange)?;
        let idx = usize::try_from(leaf).map_err(|_| IndexError::OutOfRange)?;
        map.leaves
            .get(idx)
            .map(|l| l.cluster)
            .ok_or(IndexError::OutOfRange)
    }

    pub fn area_of_leaf(&self, leaf: i32) -> Result<i32, IndexError> {
        let map = self.map.as_ref().ok_or(IndexError::OutOfRange)?;
        let idx = usize::try_from(leaf).map_err(|_| IndexError::OutOfRange)?;
        map.leaves
            .get(idx)
            .map(|l| l.area)
            .ok_or(IndexError::OutOfRange)
    }

    pub fn pvs_row(&self, cluster: i32) -> Option<&[u8]> {
        self.map.as_ref().map(|m| m.visibility.pvs_row(cluster))
    }

    /// Whether the map compiler recorded cluster `target` as potentially
    /// visible from cluster `eye`, read the way the server reads its rows
    /// (see `Visibility::lit`). `None` without a map.
    pub fn cluster_lit(&self, eye: i32, target: i32) -> Option<bool> {
        self.map.as_ref().map(|m| m.visibility.lit(eye, target))
    }

    /// Whether a viewer at `eye` may see `target`, as the renderer answers
    /// cgame (`trap_R_inPVS`): the clusters recorded by the map compiler, with
    /// no doors closing areas. `None` without a map.
    ///
    /// The renderer walks down the tree with its own rule, which is not the
    /// one of [`Space::point_leaf`]: a point lying exactly on a split goes to
    /// the back, and axial splits are measured with the whole dot product.
    /// Players observe the difference (a sound or effect culled or not), so
    /// the rule stays. A target outside the map (no cluster) is not seen; C
    /// read the byte before the row there.
    pub fn sees(&self, eye: Vec3, target: Vec3) -> Option<bool> {
        let map = self.map.as_ref()?;
        let cluster_at = |p: Vec3| -> i32 {
            let mut node: i32 = 0;
            while node >= 0 {
                let Some(split) = map.nodes.get(node as usize) else {
                    return -1;
                };
                let plane = &map.planes[split.plane];
                let n = plane.normal;
                let side = p[0] * n[0] + p[1] * n[1] + p[2] * n[2] - plane.dist;
                // Negated on purpose: NaN takes the back child, as in C.
                #[allow(clippy::neg_cmp_op_on_partial_ord)]
                let back = !(side > 0.0);
                node = split.children[usize::from(back)];
            }
            map.leaves
                .get((-1 - node) as usize)
                .map_or(-1, |l| l.cluster)
        };
        let row = map.visibility.pvs_row(cluster_at(eye));
        let to = cluster_at(target);
        if to < 0 {
            return Some(false);
        }
        Some(
            row.get(to as usize >> 3)
                .is_some_and(|bits| bits & (1 << (to & 7)) != 0),
        )
    }

    pub fn point_leaf(&self, point: Vec3) -> (usize, Effort) {
        match self.map.as_ref() {
            Some(map) => point_leaf(map, point),
            None => (0, Effort::default()),
        }
    }

    pub fn leaves_in_box(&self, bounds: Bounds, leaves: &mut [usize]) -> Touched {
        match self.map.as_ref() {
            Some(map) => leaves_in_box(map, bounds, leaves),
            None => Touched::default(),
        }
    }

    pub fn contents_at(&self, point: Vec3, handle: i32) -> Result<(i32, Effort), HandleError> {
        let Some(map) = self.map.as_ref() else {
            return Ok((0, Effort::default()));
        };
        let target = if handle == 0 {
            Target::World
        } else {
            match self.resolve_handle(handle)? {
                ResolvedHandle::World => Target::World,
                ResolvedHandle::SubModel(idx) => Target::SubModel {
                    index: handle,
                    model: &map.submodels[idx],
                },
                ResolvedHandle::TempBox => Target::TempBox,
            }
        };
        Ok(contents_at(map, &self.temp_box, point, target))
    }

    pub fn contents_at_pose(
        &self,
        point: Vec3,
        handle: i32,
        pose: Pose,
    ) -> Result<(i32, Effort), HandleError> {
        let mut local = point - pose.origin;
        if handle != BOX
            && let Some(axes) = pose.axes
        {
            local = local.turned(&axes);
        }
        self.contents_at(local, handle)
    }

    /// Untransformed sweep (`CM_BoxTrace`).
    pub fn sweep(
        &self,
        handle: i32,
        sweep: Sweep,
        rules: Rules,
        scratch: &mut Scratch,
    ) -> Result<SweepOutcome, HandleError> {
        let resolved = self.resolve_handle(handle)?;
        let Some(map) = self.map.as_ref() else {
            return Ok(SweepOutcome {
                trace: Trace::clear_miss(),
                effort: Effort {
                    traces: 1,
                    ..Effort::default()
                },
                debug_hit: None,
                temp_box_override: None,
            });
        };
        let target = self.target_for(map, handle, resolved);
        Ok(run_sweep(
            map,
            &self.temp_box,
            target,
            sweep,
            Vec3::ZERO,
            None,
            rules,
            scratch,
        ))
    }

    /// Transformed sweep (`CM_TransformedBoxTrace`).
    pub fn sweep_transformed(
        &self,
        handle: i32,
        sweep: Sweep,
        pose: Pose,
        rules: Rules,
        scratch: &mut Scratch,
    ) -> Result<SweepOutcome, HandleError> {
        let (center, sym) = sweep.bounds.centered();
        let mut start_l = sweep.start + center - pose.origin;
        let mut end_l = sweep.end + center - pose.origin;

        let axes = if handle != BOX { pose.axes } else { None };
        let capsule_spec = if sweep.capsule {
            Some(match axes {
                Some(ref basis) => CapsuleSpec::from_half_extents_rotated(sym.maxs, basis),
                None => CapsuleSpec::from_half_extents(sym.maxs),
            })
        } else {
            None
        };

        if let Some(ref basis) = axes {
            start_l = start_l.turned(basis);
            end_l = end_l.turned(basis);
        }

        let resolved = self.resolve_handle(handle)?;
        let mut outcome = match self.map.as_ref() {
            None => SweepOutcome {
                trace: Trace::clear_miss(),
                effort: Effort {
                    traces: 1,
                    ..Effort::default()
                },
                debug_hit: None,
                temp_box_override: None,
            },
            Some(map) => {
                let target = self.target_for(map, handle, resolved);
                let local_sweep = Sweep {
                    start: start_l,
                    end: end_l,
                    bounds: sym,
                    mask: sweep.mask,
                    capsule: sweep.capsule,
                };
                run_sweep(
                    map,
                    &self.temp_box,
                    target,
                    local_sweep,
                    pose.origin,
                    Some(capsule_spec),
                    rules,
                    scratch,
                )
            }
        };

        if let Some(ref basis) = axes
            && outcome.trace.fraction != 1.0
        {
            outcome.trace.plane.normal = outcome.trace.plane.normal.unturned(basis);
        }
        outcome.trace.end_pos = sweep.start.toward(sweep.end, outcome.trace.fraction);
        Ok(outcome)
    }

    /// Applies optional side effects recorded during a sweep (`debug_hit` and
    /// the legacy bbox-vs-capsule `TempBox` overwrite).
    pub fn record_outcome(&mut self, outcome: &SweepOutcome) {
        if let Some(hit) = outcome.debug_hit {
            self.debug_hit = Some(hit);
        }
        if let Some(bounds) = outcome.temp_box_override {
            self.temp_box.update(bounds, false);
        }
    }

    pub fn set_area_portal(&mut self, a: i32, b: i32, open: bool) -> Result<(), AreaError> {
        if a < 0 || b < 0 {
            return Ok(());
        }
        let (a, b) = (a as usize, b as usize);
        if a >= self.areas.len() || b >= self.areas.len() {
            return Err(AreaError::OutOfRange);
        }
        if self.areas.set_door(a, b, open).is_none() {
            return Err(AreaError::NegativePortalCount);
        }
        Ok(())
    }

    pub fn are_areas_joined(&self, a: i32, b: i32, no_areas: bool) -> Result<bool, AreaError> {
        if no_areas {
            return Ok(true);
        }
        if a < 0 || b < 0 {
            return Ok(false);
        }
        let (a, b) = (a as usize, b as usize);
        self.areas.connected(a, b).ok_or(AreaError::OutOfRange)
    }

    pub fn area_group_members(&self, area: usize) -> impl Iterator<Item = usize> + '_ {
        self.areas.group_members(area)
    }

    /// Sets in `out` the bit of every area joined to `area` (all of them
    /// when `no_areas` or `area` is -1), leaving bits already set; returns
    /// how many bytes the map's areas need.
    pub fn mark_joined_areas(&self, area: i32, no_areas: bool, out: &mut [u8]) -> usize {
        let bytes = self.area_bitset_bytes();
        if no_areas || area == -1 {
            let end = bytes.min(out.len());
            out[..end].fill(0xFF);
        } else if let Ok(area) = usize::try_from(area) {
            for member in self.area_group_members(area) {
                if let Some(byte) = out.get_mut(member >> 3) {
                    *byte |= 1 << (member & 7);
                }
            }
        }
        bytes
    }

    pub fn debug_surface(&self, debug_size: f32) -> Option<DebugSurface> {
        let hit = self.debug_hit?;
        let map = self.map.as_ref()?;
        let slot = map.patches.get(hit.surface)?.as_ref()?;
        Some(
            slot.mesh
                .debug_surface(hit.facet, debug_size, self.debug_block),
        )
    }

    fn resolve_handle(&self, handle: i32) -> Result<ResolvedHandle, HandleError> {
        if handle < 0 {
            return Err(HandleError::Negative(handle));
        }
        let num_submodels = self.submodel_count();
        if (handle as usize) < num_submodels {
            return Ok(if handle == 0 {
                ResolvedHandle::World
            } else {
                ResolvedHandle::SubModel(handle as usize)
            });
        }
        if handle == BOX {
            return Ok(ResolvedHandle::TempBox);
        }
        if (handle as usize) < SUBMODEL_LIMIT {
            return Err(HandleError::MissingSubModel {
                num_submodels,
                handle,
            });
        }
        Err(HandleError::AboveMax(handle + SUBMODEL_LIMIT as i32))
    }

    fn target_for<'a>(
        &self,
        map: &'a MapData,
        handle: i32,
        resolved: ResolvedHandle,
    ) -> Target<'a> {
        match resolved {
            ResolvedHandle::World => Target::World,
            ResolvedHandle::SubModel(idx) => Target::SubModel {
                index: handle,
                model: &map.submodels[idx],
            },
            ResolvedHandle::TempBox => Target::TempBox,
        }
    }
}

#[derive(Clone, Copy)]
enum ResolvedHandle {
    World,
    SubModel(usize),
    TempBox,
}
