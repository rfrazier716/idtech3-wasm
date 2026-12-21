//! Material catalog: registration, implicit image materials, handle lookup,
//! stable draw sorting, remapping, and listing.
//!
//! Replaces `tr_shader.c`'s global working structs, intrusive 1024-bucket hash
//! table, fixed `shaders[MAX_SHADERS]` / `sortedShaders[MAX_SHADERS]` arrays,
//! and direct mutations of backend command lists with an owned append-only
//! catalog value.
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use formats::script::number;

use crate::definition::{Definition, LONGEST_PATH, Note, Outcome};
use crate::library::MaterialLibrary;
use crate::material::compile::{
    AssetFound, AssetQuery, AtlasLayout, CompiledMaterial, DrawPath, FinishSettings, FogPass,
    ImageFlags, ImageKind, ImageMeta, Lighting, TextureRef, WorkSlot, finalize_material,
    implicit_slots, resolve_sky, single_plain_slot, slot_from_parsed, strip_extension,
};
use crate::material::{Content, FogFade, Material, Request, WorldChanges, sort};

/// Default upper bound on distinct catalog entries (14-bit draw-surface key).
pub const DEFAULT_CAPACITY: usize = 16_384;

/// Typed index into a [`Catalog`]. Handle `0` is always the built-in default
/// material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Handle(u32);

impl Handle {
    pub const DEFAULT: Self = Self(0);

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Handles for the built-in internal and external materials created at startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Builtins {
    pub default: Handle,
    pub stencil_shadow: Handle,
    pub projection_shadow: Handle,
    pub flare: Handle,
    pub sun: Handle,
    pub sun_flare: Handle,
}

/// One stored material entry inside a [`Catalog`].
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: Vec<u8>,
    pub lighting: Lighting,
    pub handle: Handle,
    /// Position in [`Catalog::draw_order`].
    pub sorted_index: usize,
    pub defaulted: bool,
    pub explicit: bool,
    pub time_offset: f64,
    pub remapped: Option<Handle>,
    pub material: CompiledMaterial,
}

/// Outcome of a lookup or registration call on [`Catalog`].
#[derive(Clone, Debug, PartialEq)]
pub struct LookupOutcome {
    pub handle: Handle,
    /// When a new entry was inserted into the sorted draw order, its position
    /// there so a command list can shift existing draw-surface sort keys.
    pub inserted_sorted_at: Option<usize>,
    pub notes: Vec<Note>,
    pub changes: WorldChanges,
}

/// Fatal definition error that aborts the current session without adding an
/// entry to the catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct FatalError {
    pub message: Vec<u8>,
    pub notes: Vec<Note>,
    pub changes: WorldChanges,
}

/// Owned material table for one renderer session.
pub struct Catalog {
    entries: Vec<Entry>,
    draw_order: Vec<Handle>,
    by_name: BTreeMap<Vec<u8>, Vec<Handle>>,
    image_meta: BTreeMap<u32, (Vec<u8>, ImageFlags)>,
    builtins: Builtins,
    capacity: usize,
    world_changes: WorldChanges,
}

impl Catalog {
    /// Initialize a catalog with its internal (`<default>`, `<stencil shadow>`)
    /// and external (`projectionShadow`, `flareShader`, `sun`,
    /// `gfx/2d/sunflare`) materials.
    pub fn open(
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<(Self, Vec<Note>), FatalError> {
        Self::open_with_capacity(DEFAULT_CAPACITY, scripts, settings, atlas, lookup)
    }

    /// Same as [`Catalog::open`], with a caller-chosen entry capacity.
    pub fn open_with_capacity(
        capacity: usize,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        mut lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<(Self, Vec<Note>), FatalError> {
        let mut catalog = Self {
            entries: Vec::new(),
            draw_order: Vec::new(),
            by_name: BTreeMap::new(),
            image_meta: BTreeMap::new(),
            builtins: Builtins {
                default: Handle::DEFAULT,
                stencil_shadow: Handle::DEFAULT,
                projection_shadow: Handle::DEFAULT,
                flare: Handle::DEFAULT,
                sun: Handle::DEFAULT,
                sun_flare: Handle::DEFAULT,
            },
            capacity,
            world_changes: WorldChanges::default(),
        };

        let mut notes = catalog.create_internals(settings, atlas, &mut lookup);
        notes.extend(catalog.create_externals(scripts, settings, atlas, &mut lookup)?);
        Ok((catalog, notes))
    }

    pub fn builtins(&self) -> Builtins {
        self.builtins
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn draw_order(&self) -> &[Handle] {
        &self.draw_order
    }

    pub fn world_changes(&self) -> WorldChanges {
        self.world_changes
    }

    pub fn entry(&self, handle: Handle) -> &Entry {
        &self.entries[handle.index()]
    }

    /// Follow a remap on `handle`, if one is active.
    pub fn effective(&self, handle: Handle) -> Handle {
        self.entry(handle).remapped.unwrap_or(handle)
    }

    /// Range-check a raw integer handle from a guest or caller.
    pub fn checked_handle(&self, raw: i32) -> (Handle, Option<Note>) {
        if raw < 0 || raw as usize >= self.entries.len() {
            let text = format!("R_GetShaderByHandle: out of range hShader '{raw}'\n").into_bytes();
            (
                Handle::DEFAULT,
                Some(Note {
                    developer: false,
                    text,
                }),
            )
        } else {
            (Handle(raw as u32), None)
        }
    }

    /// Find an already-loaded material by name (extension stripped,
    /// case-insensitive, newest entry first), falling back to the default
    /// material.
    pub fn find_loaded(&self, name: &[u8]) -> Handle {
        if name.is_empty() {
            return Handle::DEFAULT;
        }
        let stripped = strip_extension(name);
        let key = stripped.to_ascii_lowercase();
        self.by_name
            .get(&key)
            .and_then(|handles| handles.last().copied())
            .unwrap_or(Handle::DEFAULT)
    }

    /// Find or create a material with explicit lighting and atlas lightmap
    /// index (`R_FindShaderEx`).
    #[allow(clippy::too_many_arguments)]
    pub fn find_with_atlas(
        &mut self,
        name: &[u8],
        raw_lightmap: i32,
        mip_raw: bool,
        real_lightmap: i32,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        mut lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        self.find_inner(
            name,
            raw_lightmap,
            mip_raw,
            real_lightmap,
            scripts,
            settings,
            atlas,
            &mut lookup,
        )
    }

    /// Find or create a material (`R_FindShader`).
    #[allow(clippy::too_many_arguments)]
    pub fn find(
        &mut self,
        name: &[u8],
        raw_lightmap: i32,
        mip_raw: bool,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        mut lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        self.find_inner(
            name,
            raw_lightmap,
            mip_raw,
            raw_lightmap,
            scripts,
            settings,
            atlas,
            &mut lookup,
        )
    }

    /// Guest/public registration (`RE_RegisterShader`): 2D lighting with
    /// mipmaps, returning `Handle::DEFAULT` when the material defaulted.
    pub fn register_2d(
        &mut self,
        name: &[u8],
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        self.register_public(
            name,
            Lighting::TwoD.to_raw(),
            true,
            scripts,
            settings,
            atlas,
            lookup,
        )
    }

    /// Guest/public registration without mipmaps (`RE_RegisterShaderNoMip`).
    pub fn register_2d_nomip(
        &mut self,
        name: &[u8],
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        self.register_public(
            name,
            Lighting::TwoD.to_raw(),
            false,
            scripts,
            settings,
            atlas,
            lookup,
        )
    }

    /// Guest/public registration for a specific lightmap index
    /// (`RE_RegisterShaderLightMap`).
    pub fn register_lightmap(
        &mut self,
        name: &[u8],
        raw_lightmap: i32,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        self.register_public(name, raw_lightmap, true, scripts, settings, atlas, lookup)
    }

    /// Register an implicit material directly from an existing image (such as
    /// font atlas pages, `RE_RegisterShaderFromImage`). Does not strip the
    /// extension from `name`.
    pub fn register_from_image(
        &mut self,
        name: &[u8],
        raw_lightmap: i32,
        image: ImageMeta,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        mut lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> LookupOutcome {
        let lighting = if raw_lightmap >= atlas.lightmap_count as i32 {
            Lighting::WhiteImage
        } else {
            Lighting::from_raw(raw_lightmap).unwrap_or(Lighting::WhiteImage)
        };

        let key = name.to_ascii_lowercase();
        if let Some(handles) = self.by_name.get(&key)
            && let Some(&handle) = handles.iter().rev().find(|&&h| {
                self.entries[h.index()].lighting == lighting || self.entries[h.index()].defaulted
            })
        {
            return LookupOutcome {
                handle,
                inserted_sorted_at: None,
                notes: Vec::new(),
                changes: WorldChanges::default(),
            };
        }

        let stored_name = truncate_qpath(name);
        let tex = TextureRef::Image(image.id);
        self.remember_image(image);
        let (slots, had_lightmap) = implicit_slots(lighting, tex, &settings.parse);
        let mut material = Material::default();
        if lighting == Lighting::TwoD {
            material.sort = sort::BLENDED;
        }
        let (compiled, mut notes) = self.run_finalize(
            &stored_name,
            lighting,
            lighting.to_raw(),
            false,
            material,
            None,
            slots,
            had_lightmap,
            settings,
            atlas,
            &mut lookup,
        );
        let (handle, inserted_sorted_at, cap_note) =
            self.store_entry(stored_name, lighting, false, false, compiled);
        notes.extend(cap_note);
        LookupOutcome {
            handle,
            inserted_sorted_at,
            notes,
            changes: WorldChanges::default(),
        }
    }

    /// Redirect every entry matching `from_name` (regardless of lightmap) to
    /// `to_name`, and optionally set `time_offset` on the target
    /// (`R_RemapShader`).
    #[allow(clippy::too_many_arguments)]
    pub fn remap(
        &mut self,
        from_name: &[u8],
        to_name: &[u8],
        time_offset: Option<&[u8]>,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        mut lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<(Vec<Note>, Vec<usize>, WorldChanges), FatalError> {
        let mut notes = Vec::new();
        let mut insertions = Vec::new();
        let mut changes = WorldChanges::default();

        let mut source = self.find_loaded(from_name);
        if source == Handle::DEFAULT {
            let outcome =
                self.register_public(from_name, 0, true, scripts, settings, atlas, &mut lookup)?;
            notes.extend(outcome.notes);
            if let Some(pos) = outcome.inserted_sorted_at {
                insertions.push(pos);
            }
            changes = combine_changes(changes, outcome.changes);
            let (checked, warn) = self.checked_handle(outcome.handle.raw() as i32);
            if let Some(note) = warn {
                notes.push(note);
            }
            source = checked;
        }
        if source == Handle::DEFAULT {
            let mut text = b"WARNING: R_RemapShader: shader ".to_vec();
            text.extend_from_slice(from_name);
            text.extend_from_slice(b" not found\n");
            notes.push(Note {
                developer: false,
                text,
            });
            return Ok((notes, insertions, changes));
        }

        let mut target = self.find_loaded(to_name);
        if target == Handle::DEFAULT {
            let outcome =
                self.register_public(to_name, 0, true, scripts, settings, atlas, &mut lookup)?;
            notes.extend(outcome.notes);
            if let Some(pos) = outcome.inserted_sorted_at {
                insertions.push(pos);
            }
            changes = combine_changes(changes, outcome.changes);
            let (checked, warn) = self.checked_handle(outcome.handle.raw() as i32);
            if let Some(note) = warn {
                notes.push(note);
            }
            target = checked;
        }
        if target == Handle::DEFAULT {
            let mut text = b"WARNING: R_RemapShader: new shader ".to_vec();
            text.extend_from_slice(to_name);
            text.extend_from_slice(b" not found\n");
            notes.push(Note {
                developer: false,
                text,
            });
            return Ok((notes, insertions, changes));
        }

        let stripped = strip_extension(from_name);
        let key = stripped.to_ascii_lowercase();
        if let Some(handles) = self.by_name.get(&key) {
            let handles: Vec<Handle> = handles.clone();
            for handle in handles {
                let entry = &mut self.entries[handle.index()];
                entry.remapped = (handle != target).then_some(target);
            }
        }
        if let Some(offset) = time_offset {
            self.entries[target.index()].time_offset = number(offset);
        }
        Ok((notes, insertions, changes))
    }

    /// Format the console listing (`shaderlist` / `shaderlist sorted`).
    pub fn format_listing(&self, sorted: bool) -> Vec<Vec<u8>> {
        let mut lines = Vec::with_capacity(self.entries.len() + 3);
        lines.push(b"-----------------------\n".to_vec());
        let order: Vec<Handle> = if sorted {
            self.draw_order.clone()
        } else {
            (0..self.entries.len()).map(|i| Handle(i as u32)).collect()
        };
        for handle in &order {
            let entry = &self.entries[handle.index()];
            let mut line = Vec::new();
            line.extend_from_slice(format!("{} ", entry.material.passes.len()).as_bytes());
            line.extend_from_slice(if entry.lighting.lightmap_page().is_some() {
                b"L "
            } else {
                b"  "
            });
            line.extend_from_slice(if entry.explicit { b"E " } else { b"  " });
            line.extend_from_slice(match entry.material.draw_path {
                DrawPath::Generic => b"gen ",
                DrawPath::Sky => b"sky ",
            });
            line.extend_from_slice(b": ");
            line.extend_from_slice(&entry.name);
            if entry.defaulted {
                line.extend_from_slice(b" (DEFAULTED)\n");
            } else {
                line.push(b'\n');
            }
            lines.push(line);
        }
        lines.push(format!("{} total shaders\n", order.len()).into_bytes());
        lines.push(b"------------------\n".to_vec());
        lines
    }

    // --------------------------------------------------------- internals

    fn remember_image(&mut self, meta: ImageMeta) {
        self.image_meta.insert(meta.id, (meta.name, meta.flags));
    }

    fn create_internals(
        &mut self,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: &mut impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Vec<Note> {
        let slot = single_plain_slot(TextureRef::Default, &settings.parse);
        let (default_mat, mut notes) = self.run_finalize(
            b"<default>",
            Lighting::None,
            Lighting::None.to_raw(),
            false,
            Material::default(),
            None,
            vec![slot],
            false,
            settings,
            atlas,
            lookup,
        );
        let (default_handle, _, cap_note) = self.store_entry(
            b"<default>".to_vec(),
            Lighting::None,
            false,
            false,
            default_mat.clone(),
        );
        notes.extend(cap_note);
        self.builtins.default = default_handle;

        // `<stencil shadow>` is a marker that inherits `<default>`'s already-
        // collapsed stage in C (because InitShader is not called again).
        let mut shadow_mat = default_mat;
        shadow_mat.sort = sort::STENCIL_SHADOW;
        shadow_mat.fog_pass = FogPass::None;
        let (shadow_handle, _, cap_note) = self.store_entry(
            b"<stencil shadow>".to_vec(),
            Lighting::None,
            false,
            false,
            shadow_mat,
        );
        notes.extend(cap_note);
        self.builtins.stencil_shadow = shadow_handle;
        notes
    }

    fn create_externals(
        &mut self,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: &mut impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<Vec<Note>, FatalError> {
        let mut notes = Vec::new();
        let proj = self.find_inner(
            b"projectionShadow",
            Lighting::None.to_raw(),
            true,
            Lighting::None.to_raw(),
            scripts,
            settings,
            atlas,
            lookup,
        )?;
        notes.extend(proj.notes);
        self.builtins.projection_shadow = proj.handle;

        let flare = self.find_inner(
            b"flareShader",
            Lighting::None.to_raw(),
            true,
            Lighting::None.to_raw(),
            scripts,
            settings,
            atlas,
            lookup,
        )?;
        notes.extend(flare.notes);
        self.builtins.flare = flare.handle;
        if !self.entries[flare.handle.index()].defaulted {
            for pass in &mut self.entries[flare.handle.index()].material.passes {
                pass.fog_fade = FogFade::Nothing;
                pass.depth_test = false;
            }
        }

        let sun = self.find_inner(
            b"sun",
            Lighting::None.to_raw(),
            true,
            Lighting::None.to_raw(),
            scripts,
            settings,
            atlas,
            lookup,
        )?;
        notes.extend(sun.notes);
        self.builtins.sun = sun.handle;

        let sun_flare = self.find_inner(
            b"gfx/2d/sunflare",
            Lighting::None.to_raw(),
            true,
            Lighting::None.to_raw(),
            scripts,
            settings,
            atlas,
            lookup,
        )?;
        notes.extend(sun_flare.notes);
        if self.entries[sun_flare.handle.index()].defaulted {
            let fallback_tex = {
                let flare_entry = &self.entries[self.builtins.flare.index()];
                if !flare_entry.defaulted {
                    flare_entry
                        .material
                        .passes
                        .first()
                        .and_then(|p| p.diffuse.pictures.first().copied())
                        .unwrap_or(TextureRef::Dlight)
                } else {
                    TextureRef::Dlight
                }
            };
            let slot = single_plain_slot(fallback_tex, &settings.parse);
            let (mat, finish_notes) = self.run_finalize(
                b"gfx/2d/sunflare",
                Lighting::None,
                Lighting::None.to_raw(),
                false,
                Material::default(),
                None,
                vec![slot],
                false,
                settings,
                atlas,
                lookup,
            );
            notes.extend(finish_notes);
            let (handle, _, cap_note) = self.store_entry(
                b"gfx/2d/sunflare".to_vec(),
                Lighting::None,
                false,
                false,
                mat,
            );
            notes.extend(cap_note);
            self.builtins.sun_flare = handle;
        } else {
            self.builtins.sun_flare = sun_flare.handle;
        }
        Ok(notes)
    }

    #[allow(clippy::too_many_arguments)]
    fn register_public(
        &mut self,
        name: &[u8],
        raw_lightmap: i32,
        mip_raw: bool,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        mut lookup: impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        if name.len() > LONGEST_PATH {
            return Ok(LookupOutcome {
                handle: Handle::DEFAULT,
                inserted_sorted_at: None,
                notes: vec![Note {
                    developer: false,
                    text: b"Shader name exceeds MAX_QPATH\n".to_vec(),
                }],
                changes: WorldChanges::default(),
            });
        }
        let mut outcome = self.find_inner(
            name,
            raw_lightmap,
            mip_raw,
            raw_lightmap,
            scripts,
            settings,
            atlas,
            &mut lookup,
        )?;
        if self.entries[outcome.handle.index()].defaulted {
            outcome.handle = Handle::DEFAULT;
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn find_inner(
        &mut self,
        name: &[u8],
        raw_lightmap: i32,
        mip_raw: bool,
        real_lightmap: i32,
        scripts: &MaterialLibrary,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: &mut impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> Result<LookupOutcome, FatalError> {
        if name.is_empty() {
            return Ok(LookupOutcome {
                handle: Handle::DEFAULT,
                inserted_sorted_at: None,
                notes: Vec::new(),
                changes: WorldChanges::default(),
            });
        }

        let mut notes = Vec::new();
        let lighting = if raw_lightmap >= 0 && raw_lightmap >= atlas.lightmap_count as i32 {
            Lighting::ByVertex
        } else if raw_lightmap < Lighting::TwoD.to_raw() {
            let mut text = b"WARNING: shader '".to_vec();
            text.extend_from_slice(name);
            text.extend_from_slice(
                format!("' has invalid lightmap index of {raw_lightmap}\n").as_bytes(),
            );
            notes.push(Note {
                developer: false,
                text,
            });
            Lighting::ByVertex
        } else {
            Lighting::from_raw(raw_lightmap).unwrap_or(Lighting::ByVertex)
        };

        let stripped = strip_extension(name);
        let key = stripped.to_ascii_lowercase();
        if let Some(handles) = self.by_name.get(&key)
            && let Some(&handle) = handles.iter().rev().find(|&&h| {
                self.entries[h.index()].lighting == lighting || self.entries[h.index()].defaulted
            })
        {
            return Ok(LookupOutcome {
                handle,
                inserted_sorted_at: None,
                notes,
                changes: WorldChanges::default(),
            });
        }

        if let Some(text) = scripts.find(&stripped) {
            if settings.print_shaders {
                let mut line = b"*SHADER* ".to_vec();
                line.extend_from_slice(name);
                line.push(b'\n');
                notes.push(Note {
                    developer: false,
                    text: line,
                });
            }

            let mut resolved: Vec<Option<AssetFound>> = Vec::new();
            let parsed = Definition::parse_with(
                text,
                &stripped,
                &settings.parse,
                lighting.lightmap_page().is_some(),
                atlas.has_deluxemaps,
                |_, req| {
                    let found = match req {
                        Request::Video { name } => lookup(AssetQuery::Video { name }),
                        Request::Picture {
                            name,
                            holds,
                            mipmaps,
                            reducible,
                            clamp,
                            derive_normals,
                        } => {
                            let kind = match holds {
                                Content::Color | Content::Reflectance => ImageKind::ColorAlpha,
                                Content::Normals => ImageKind::Normal,
                                Content::NormalsAndHeight => ImageKind::NormalHeight,
                            };
                            let mut flags = ImageFlags::NONE;
                            if *mipmaps {
                                flags = flags.with(ImageFlags::MIPMAP);
                            }
                            if *reducible {
                                flags = flags.with(ImageFlags::PICMIP);
                            }
                            if *clamp {
                                flags = flags.with(ImageFlags::CLAMP);
                            }
                            if matches!(holds, Content::Normals | Content::NormalsAndHeight) {
                                flags = flags.with(ImageFlags::NO_LIGHT_SCALE);
                            }
                            if *derive_normals {
                                flags = flags.with(ImageFlags::DERIVE_NORMALS);
                            }
                            lookup(AssetQuery::Image { name, kind, flags })
                        }
                    };
                    let ok = found.is_some();
                    resolved.push(found);
                    ok
                },
            );

            for found in resolved.iter().flatten() {
                if let AssetFound::Image(meta) = found {
                    self.remember_image(meta.clone());
                }
            }
            notes.extend(parsed.notes);
            self.world_changes = combine_changes(self.world_changes, parsed.changes);

            match parsed.outcome {
                Outcome::Fatal(message) => {
                    return Err(FatalError {
                        message,
                        notes,
                        changes: parsed.changes,
                    });
                }
                outcome => {
                    let defaulted = outcome == Outcome::Unusable;
                    let explicit = !defaulted;
                    let sky = resolve_sky(parsed.material.sky, lighting, &resolved);
                    let slots: Vec<WorkSlot> = parsed
                        .slots
                        .into_iter()
                        .map(|slot| slot_from_parsed(slot, lighting, &resolved))
                        .collect();
                    let (compiled, finish_notes) = self.run_finalize(
                        &stripped,
                        lighting,
                        real_lightmap,
                        defaulted,
                        parsed.material,
                        sky,
                        slots,
                        parsed.had_lightmap,
                        settings,
                        atlas,
                        lookup,
                    );
                    notes.extend(finish_notes);
                    let (handle, inserted_sorted_at, cap_note) =
                        self.store_entry(stripped, lighting, defaulted, explicit, compiled);
                    notes.extend(cap_note);
                    return Ok(LookupOutcome {
                        handle,
                        inserted_sorted_at,
                        notes,
                        changes: parsed.changes,
                    });
                }
            }
        }

        // Not in shader scripts: look up a raw picture file.
        let mut flags = ImageFlags::NONE;
        if mip_raw {
            flags = flags.with(ImageFlags::MIPMAP).with(ImageFlags::PICMIP);
            if settings.parse.derive_normals {
                flags = flags.with(ImageFlags::DERIVE_NORMALS);
            }
        } else {
            flags = flags.with(ImageFlags::CLAMP);
        }

        let found = lookup(AssetQuery::Image {
            name,
            kind: ImageKind::ColorAlpha,
            flags,
        });
        let Some(AssetFound::Image(meta)) = found else {
            let mut text = b"Couldn't find image file for shader ".to_vec();
            text.extend_from_slice(name);
            text.push(b'\n');
            notes.push(Note {
                developer: true,
                text,
            });
            let (compiled, finish_notes) = self.run_finalize(
                &stripped,
                lighting,
                real_lightmap,
                true,
                Material::default(),
                None,
                Vec::new(),
                false,
                settings,
                atlas,
                lookup,
            );
            notes.extend(finish_notes);
            let (handle, inserted_sorted_at, cap_note) =
                self.store_entry(stripped, lighting, true, false, compiled);
            notes.extend(cap_note);
            return Ok(LookupOutcome {
                handle,
                inserted_sorted_at,
                notes,
                changes: WorldChanges::default(),
            });
        };

        let tex = TextureRef::Image(meta.id);
        self.remember_image(meta);
        let (slots, had_lightmap) = implicit_slots(lighting, tex, &settings.parse);
        let mut material = Material::default();
        if lighting == Lighting::TwoD {
            material.sort = sort::BLENDED;
        }
        let (compiled, finish_notes) = self.run_finalize(
            &stripped,
            lighting,
            real_lightmap,
            false,
            material,
            None,
            slots,
            had_lightmap,
            settings,
            atlas,
            lookup,
        );
        notes.extend(finish_notes);
        let (handle, inserted_sorted_at, cap_note) =
            self.store_entry(stripped, lighting, false, false, compiled);
        notes.extend(cap_note);
        Ok(LookupOutcome {
            handle,
            inserted_sorted_at,
            notes,
            changes: WorldChanges::default(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn run_finalize(
        &mut self,
        name: &[u8],
        lighting: Lighting,
        real_lightmap: i32,
        defaulted: bool,
        material: Material,
        sky: Option<crate::material::compile::CompiledSky>,
        slots: Vec<WorkSlot>,
        had_lightmap: bool,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        lookup: &mut impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> (CompiledMaterial, Vec<Note>) {
        let mut discovered = Vec::new();
        let result = finalize_material(
            name,
            lighting,
            real_lightmap,
            defaulted,
            material,
            sky,
            slots,
            had_lightmap,
            settings,
            atlas,
            &|id| self.image_meta.get(&id).cloned(),
            &mut |meta| discovered.push(meta),
            lookup,
        );
        for meta in discovered {
            self.remember_image(meta);
        }
        result
    }

    fn store_entry(
        &mut self,
        name: Vec<u8>,
        lighting: Lighting,
        defaulted: bool,
        explicit: bool,
        material: CompiledMaterial,
    ) -> (Handle, Option<usize>, Option<Note>) {
        if self.entries.len() >= self.capacity {
            let note = Note {
                developer: false,
                text: b"WARNING: GeneratePermanentShader - MAX_SHADERS hit\n".to_vec(),
            };
            return (Handle::DEFAULT, None, Some(note));
        }

        let handle = Handle(self.entries.len() as u32);
        let sort_key = material.sort;
        let mut insert_at = self.draw_order.len();
        while insert_at > 0 {
            let prev = self.draw_order[insert_at - 1];
            if self.entries[prev.index()].material.sort <= sort_key {
                break;
            }
            insert_at -= 1;
        }

        self.entries.push(Entry {
            name: name.clone(),
            lighting,
            handle,
            sorted_index: insert_at,
            defaulted,
            explicit,
            time_offset: 0.0,
            remapped: None,
            material,
        });

        self.draw_order.insert(insert_at, handle);
        for (pos, &h) in self.draw_order.iter().enumerate().skip(insert_at) {
            self.entries[h.index()].sorted_index = pos;
        }

        let key = name.to_ascii_lowercase();
        self.by_name.entry(key).or_default().push(handle);
        (handle, Some(insert_at), None)
    }
}

fn truncate_qpath(name: &[u8]) -> Vec<u8> {
    name[..name.len().min(LONGEST_PATH)].to_vec()
}

fn combine_changes(mut current: WorldChanges, incoming: WorldChanges) -> WorldChanges {
    if incoming.sun.is_some() {
        current.sun = incoming.sun;
    }
    if incoming.sun_shadow.is_some() {
        current.sun_shadow = incoming.sun_shadow;
    }
    if incoming.exposure.is_some() {
        current.exposure = incoming.exposure;
    }
    if incoming.cloud_height.is_some() {
        current.cloud_height = incoming.cloud_height;
    }
    current
}
