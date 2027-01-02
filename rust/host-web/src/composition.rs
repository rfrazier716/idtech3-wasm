//! Raw-module composition: render, audio, client, server,
//! vfs, and bots composed for the shipped raw product.
//!
//! This module is the composition root: one value owns the
//! engine wiring, the renderer over a `Gpu`, the audio
//! mixer and its DMA ring, the client core and input, the
//! server domain, the VFS mounts and storage cache, the
//! Rust botlib instance, the AVI session, and the Mumble
//! link. Frame input settles against those live subsystems
//! in step-leg order; host requests come back as values.
//! Guest trap settlement for cgame, UI, and game hosts runs
//! here through the runtime hosts. Harness ledger taps are
//! runtime cvar gated in this composition so corpus checks
//! judge the product artifact.
//!
//! C botlib cannot join a `wasm32-unknown-unknown` module,
//! so the raw composition carries the Rust instance only
//! and names C selection as an explicit unavailable fault,
//! never a silent Rust substitution.

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use runtime::audio::voip::{CaptureOutcome, VoipCapture, VoipPacket, VoipReceive, VoipSettings};
use runtime::audio::{MixSettings, Mixer, MixerConfig, OutputSpec, SampleFormat};
use runtime::cinematics::{CinRequest, CinStatus, Cinematics};
use runtime::client::{
    ClientSettings, Effect, Effects, KEYCATCH_CGAME, KEYCATCH_CONSOLE, KEYCATCH_MESSAGE,
    KEYCATCH_UI, key_for_name,
    keynum_to_string,
};
use runtime::engine::client::ClientHost;
use runtime::engine::client::services::{HostStep, Request as ClientRequest};
use runtime::engine::contracts::{ClientQuery, KeyEvent, Menu, PointerEvent, StereoEye};
use runtime::engine::server::{
    EngineRequest, FrameExternal, LifecycleFacts, LifecycleOutcome, PacketExternal, ResumeResult,
    ServerHost, SpawnKind, Step as ServerStep,
};
use runtime::engine_step::{EngineFault, StepFacts, StepLeg, TimingConfig};
use runtime::engine_wiring::Subsystems;
use runtime::mumble::MumbleLink;
use runtime::render::gpu::Gpu;
use runtime::render::host::{Host as RenderHost, LogLevel};
use runtime::render::renderer::{RenderConfig, Renderer};
use runtime::shim::{AviHandle, AviLeg, AviSession};
#[cfg(test)]
use runtime::vfs::MemoryPackStore;
use runtime::vfs::{
    Candidate, Extent, Listing, MountId, Mounts, Pack, PackHandle, PackStore, Progress, Query,
};
use runtime::{EngineWiring, Fault};

use crate::CallbackTransport;
use crate::pack_imports::{HostPackStore, host_pack_store};

/// The platform services the composition lent the server host.
fn composition_engine(host: &mut ServerHost) -> &mut CompositionEngine {
    host.engine_mut()
        .as_any_mut()
        .downcast_mut::<CompositionEngine>()
        .expect("the server host runs on the composition's services")
}
use crate::guests::{CompositionEngine, GuestServices, NoInput};

/// The platform services the composition lent the client host.
pub fn client_services<G: Gpu + 'static>(host: &mut ClientHost) -> &mut GuestServices<G> {
    host.state
        .services
        .as_any_mut()
        .downcast_mut::<GuestServices<G>>()
        .expect("the client host runs on the composition's services")
}

pub fn client_services_ref<G: Gpu + 'static>(host: &ClientHost) -> &GuestServices<G> {
    host.state
        .services
        .as_any()
        .downcast_ref::<GuestServices<G>>()
        .expect("the client host runs on the composition's services")
}
use crate::instrument::{self, Drained, Instrument, NS_CLIENT, NS_SERVER};
use crate::settings::Settings;

use crate::contract::{
    AudioOutputConfig, CanvasSize, CursorShape, FrameInput, GlCapabilities, GlContextAttributes,
    GlPowerPreference, HostEvent, HostRequest, StorageClass, StorageDurability, StorageKind,
    StorageRequest, StorageValue, controller_key_events,
};
use crate::engine_adapter::{settle_frame, wiring_requests};

/// Which botlib the composition serves. `C` is the kept
/// escape hatch; it cannot link into the raw module, so
/// selecting it faults instead of substituting Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotlibSelection {
    Rust,
    C,
}

/// DMA ring shape the mixer paints and the host folds its
/// played-frames report into: 16384 frames stereo i16,
/// the SDL device shape the product used.
pub const DMA_RING_FRAMES: usize = 16384;
pub const DMA_CHANNELS: u16 = 2;

/// Baseoa pack set the flip page fetches through storage,
/// mirroring web/ioquake3-config.json.
pub const BASEOA_PAKS: [&str; 9] = [
    "baseoa/pak0.pk3",
    "baseoa/pak1-maps.pk3",
    "baseoa/pak2-players-mature.pk3",
    "baseoa/pak2-players.pk3",
    "baseoa/pak4-textures.pk3",
    "baseoa/pak5-TA.pk3",
    "baseoa/pak6-misc.pk3",
    "baseoa/pak6-patch085.pk3",
    "baseoa/pak6-patch088.pk3",
];

/// Whether this build registers no game at all: legacy QVM
/// support off (S5, #213) and no native game composed. It
/// boots to the host console fallback and logs
/// "no game registered" once packs settle.
const NO_GAME: bool = !cfg!(feature = "push-cube") && !cfg!(feature = "legacy-qvm");

/// The game this build composes. Default: QVM OpenArena through
/// the adapters. The `push-cube` feature (S4, #203) composes
/// the native proof game instead; the dependency is optional
/// so the default product does not link the game and
/// deletability leg (a) can remove it. With `legacy-qvm` off
/// (S5, #213) and no native game, nothing registers.
fn game_composition() -> runtime::engine::Composition {
    #[cfg(feature = "push-cube")]
    {
        pushcube_app::composition()
    }
    #[cfg(all(not(feature = "push-cube"), feature = "legacy-qvm"))]
    {
        runtime::engine::Composition {
            name: "openarena",
            server: Some(runtime::qagame::new),
            client: Some(runtime::client_game::new),
        }
    }
    #[cfg(all(not(feature = "push-cube"), not(feature = "legacy-qvm")))]
    {
        runtime::engine::Composition {
            name: "none",
            server: None,
            client: None,
        }
    }
}

/// Pack paths this build fetches at boot: the OpenArena base set
/// always (the proof game is a mod over those assets), plus the
/// proof game's own packs under its fs_game in push-cube builds.
fn boot_packs() -> Vec<String> {
    if NO_GAME {
        return Vec::new();
    }
    let packs: Vec<String> = BASEOA_PAKS.iter().map(|p| String::from(*p)).collect();
    #[cfg(feature = "push-cube")]
    let mut packs = packs;
    #[cfg(feature = "push-cube")]
    for pack in pushcube_app::PACKS {
        packs.push(alloc::format!("{}/{}", pushcube_app::FS_GAME, pack));
    }
    packs
}

/// Where the player's settings and key bindings are kept.
const SAVED_CONFIG: &str = "q3config.cfg";

/// The console line for a persistent-storage fact: whether the
/// browser promised to keep saved state and cached packs, and the
/// room used and left. A denial says what it costs, so a lost
/// config is never the first sign of it.
fn persistence_line(persistent: bool, usage_bytes: u64, quota_bytes: Option<u64>) -> String {
    let quota = match quota_bytes {
        Some(quota) => alloc::format!("{usage_bytes} of {quota} bytes used"),
        None => alloc::format!("{usage_bytes} bytes used, quota unknown"),
    };
    if persistent {
        alloc::format!("raw page: storage is persistent ({quota})")
    } else {
        alloc::format!(
            "raw page: storage persistence denied; the browser may evict saved settings and cached packs ({quota})"
        )
    }
}

/// pmtype_t PM_INTERMISSION (bg_public.h).
const PM_INTERMISSION: i32 = 5;

/// CL_Init USERINFO registrations (cl_main.c), in
/// Cvar_InfoString order: newest first. Recorded set values
/// override these in the userinfo string, and Info_SetValueForKey
/// leaves empty ones out. Missing model and handicap reached the
/// game guest as empty strings and changed configstrings and
/// health handling against the product.
const USERINFO_DEFAULTS: [(&str, &str); 16] = [
    ("cl_voipProtocol", "opus"),
    ("cg_predictItems", "1"),
    ("password", ""),
    ("cl_anonymous", "0"),
    ("sex", "male"),
    ("teamtask", "0"),
    ("handicap", "100"),
    ("color2", "5"),
    ("color1", "4"),
    ("team_headmodel", "*james"),
    ("team_model", "james"),
    ("headmodel", "sarge"),
    ("model", "sarge"),
    ("snaps", "20"),
    ("rate", "25000"),
    ("name", "UnnamedPlayer"),
];

/// Render host services settled against composition state:
/// files from the storage cache, logs and writes as host
/// requests, AVI frames into the session, swap as Present
/// counting. Math legs are exact-enough series; the flip
/// replaces them with the host imports if profiling asks.
/// A mounted pack: which store holds it, and its central
/// directory. Cloning shares both.
#[derive(Clone)]
pub struct PackSource {
    pub store: Rc<dyn PackStore>,
    pub handle: PackHandle,
    pub pack: Rc<Pack>,
}

pub struct CompositionHost {
    pub files: BTreeMap<String, Vec<u8>>,
    pub requests: Vec<HostRequest>,
    pub clock_ms: i32,
    pub swaps: u32,
    pub gamma_ramps: u32,
    rng: u64,
    pub avi: AviSession,
    pub avi_handle: Option<AviHandle>,
    pub mounts: Mounts,
    /// Packs by mount id, for PackedFile supply: where to read
    /// a range, and the central directory every mount table
    /// (client, UI snapshot, server) shares.
    pub pack_sources: BTreeMap<u32, PackSource>,
    /// Packs by path, the source every remount reads. Packs
    /// are not in `files`: the loose cache is cloned for
    /// guest snapshots and must stay small.
    pub packs: BTreeMap<String, PackSource>,
    /// Every pack the host opened, read by range through the
    /// shell's `storage.read_range`. The engine never holds an
    /// archive, only the central directories above.
    pub range: Rc<HostPackStore>,
    /// Packs handed over as bytes by tests, read through the
    /// [`PackStore`] like any other.
    #[cfg(test)]
    pub memory: Rc<MemoryPackStore>,
    pub cinematics: Cinematics,
    pub cin_frames: BTreeMap<i32, (u32, u32, Vec<u8>)>,
    pub cin_audio: Vec<(i32, Vec<i16>, u32, u32)>,
    pub cin_alter: Vec<bool>,
}

impl Default for CompositionHost {
    fn default() -> Self {
        Self {
            files: BTreeMap::new(),
            requests: Vec::new(),
            clock_ms: 0,
            swaps: 0,
            gamma_ramps: 0,
            rng: 0,
            avi: AviSession::new(),
            avi_handle: None,
            mounts: Mounts::default(),
            pack_sources: BTreeMap::new(),
            packs: BTreeMap::new(),
            range: Rc::new(host_pack_store()),
            #[cfg(test)]
            memory: Rc::new(MemoryPackStore::default()),
            cinematics: Cinematics::new(),
            cin_frames: BTreeMap::new(),
            cin_audio: Vec::new(),
            cin_alter: Vec::new(),
        }
    }
}

impl CompositionHost {
    /// srand(seed) in the musl stream above: state is
    /// seed - 1. Com_Init seeds from harness_seed before
    /// the renderer opens; the raw set leg mirrors it.
    pub fn seed_rng(&mut self, seed: u32) {
        self.rng = u64::from(seed.wrapping_sub(1));
    }

    /// Loose cache first, then mounted packs in search
    /// order. Pack reads settle through `PackedFile`
    /// supply requests against the cache-resident pack
    /// bytes, so stored and deflated entries both read.
    pub fn read_named(&mut self, path: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.files.get(path) {
            return Some(bytes.clone());
        }
        let lower = path.to_ascii_lowercase();
        if let Some((_, bytes)) = self
            .files
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
        {
            return Some(bytes.clone());
        }
        // Game paths inside packs carry no game directory;
        // try the path as spelled and with the first
        // component stripped.
        let stripped = path.split_once('/').map(|(_, rest)| rest);
        for name in [Some(path), stripped].into_iter().flatten() {
            for (id, extent) in self.pack_candidates(name) {
                let Some(source) = self.pack_sources.get(&id.0).cloned() else {
                    continue;
                };
                // Mounts::open marks the pack referenced
                // (general, cgame, ui), the FS_ReferencedPak
                // bookkeeping the pure report reads.
                let mut file = self.mounts.open(id, extent, name.as_bytes());
                let mut out = alloc::vec![0u8; extent.size as usize];
                let mut written_total = 0usize;
                #[allow(clippy::while_let_loop)]
                loop {
                    match file.read(&mut out[written_total..]) {
                        Ok(Progress { written, needs }) => {
                            written_total += written;
                            match needs {
                                None => break,
                                Some(request) => {
                                    let Ok(chunk) = runtime::vfs::read_vec(
                                        &*source.store,
                                        source.handle,
                                        request.offset.into(),
                                        request.length as usize,
                                    ) else {
                                        break;
                                    };
                                    file.supply(&chunk);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                if written_total == extent.size as usize {
                    return Some(out);
                }
            }
        }
        None
    }

    /// Packs holding `name`, in search order. Directory
    /// only: no pack byte is read.
    fn pack_candidates(&self, name: &str) -> Vec<(MountId, Extent)> {
        let query = Query {
            name: name.as_bytes(),
            restricted: false,
            packs: true,
            directories: false,
            demo: false,
        };
        self.mounts
            .candidates(query)
            .filter_map(|(_, candidate)| match candidate {
                Candidate::Packed(id, extent) => Some((id, extent)),
                Candidate::Directory(_) => None,
            })
            .collect()
    }

    /// Whether a file exists, from the loose cache and the
    /// central directories alone. A hit in a pack marks the
    /// pack referenced, as a read did.
    pub fn exists_named(&mut self, path: &str) -> bool {
        if self.files.contains_key(path) {
            return true;
        }
        let lower = path.to_ascii_lowercase();
        if self.files.keys().any(|k| k.to_ascii_lowercase() == lower) {
            return true;
        }
        let stripped = path.split_once('/').map(|(_, rest)| rest);
        for name in [Some(path), stripped].into_iter().flatten() {
            let candidates = self.pack_candidates(name);
            if let Some(&(id, extent)) = candidates
                .iter()
                .find(|(id, _)| self.pack_sources.contains_key(&id.0))
            {
                drop(self.mounts.open(id, extent, name.as_bytes()));
                return true;
            }
        }
        false
    }

    pub fn write_named(&mut self, path: &str, bytes: &[u8]) {
        self.files.insert(String::from(path), bytes.to_vec());
        self.requests.push(HostRequest::Storage(StorageRequest {
            id: 0,
            kind: StorageKind::Write,
            class: StorageClass::UserState,
            durability: StorageDurability::Flush,
            path: String::from(path),
            bytes: bytes.to_vec(),
            expected_checksum: None,
        }));
    }

    pub fn list_named(&self, directory: &str, extension: &str) -> Vec<String> {
        let prefix = if directory.is_empty() || directory.ends_with('/') {
            String::from(directory)
        } else {
            alloc::format!("{directory}/")
        };
        let ext = extension.to_ascii_lowercase();
        let mut out: Vec<String> = self
            .files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix))
            .filter(|rest| {
                !rest.contains('/') && (ext.is_empty() || rest.to_ascii_lowercase().ends_with(&ext))
            })
            .map(String::from)
            .collect();
        // Pack entries through the VFS listing collector:
        // shader scripts and menu files live inside packs,
        // not the loose cache.
        let mut listing = Listing::of_directory(
            directory.trim_end_matches('/').as_bytes(),
            extension.as_bytes(),
            true,
            true,
        );
        while self.mounts.collect(&mut listing).is_some() {}
        for name in listing.names() {
            let name = String::from_utf8_lossy(name).into_owned();
            if !name.contains('/') {
                out.push(name);
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Puts bytes in the test memory store and mounts them as
    /// a pack. Returns the mount id, or None when the bytes are
    /// not a pack.
    #[cfg(test)]
    pub fn mount_pack_bytes(&mut self, path: &str, bytes: &[u8]) -> Option<MountId> {
        let handle = self.memory.insert(bytes.to_vec());
        let store: Rc<dyn PackStore> = self.memory.clone();
        let mounted = self.mount_pack(path, store, handle);
        if mounted.is_none() {
            self.memory.release(handle);
        }
        mounted
    }

    /// Mounts a pack the host opened: `handle` and `size_bytes`
    /// are the host's `Pack` answer, and the directory is read
    /// through `storage.read_range`. On a file that is not a
    /// pack the host's handle is forgotten and None comes back,
    /// for the caller to release.
    pub fn mount_host_pack(&mut self, path: &str, handle: u32, size_bytes: u64) -> Option<MountId> {
        let pack = self.range.open(handle, size_bytes);
        let store: Rc<dyn PackStore> = self.range.clone();
        let mounted = self.mount_pack(path, store, pack);
        if mounted.is_none() {
            self.range.release(pack);
        }
        mounted
    }

    /// Reads the central directory of a pack in `store`
    /// (the end of the file, then the directory, nothing
    /// else) and mounts it in search order.
    pub fn mount_pack(
        &mut self,
        path: &str,
        store: Rc<dyn PackStore>,
        handle: PackHandle,
    ) -> Option<MountId> {
        let pack = runtime::vfs::open_pack(&*store, handle, self.mounts.feed())?;
        Some(self.mount_source(
            path,
            PackSource {
                store,
                handle,
                pack: Rc::new(pack),
            },
        ))
    }

    /// Mounts a pack whose directory is already read.
    fn mount_source(&mut self, path: &str, source: PackSource) -> MountId {
        let id = MountId(self.pack_sources.len() as u32 + 1);
        let (game, file) = match path.rsplit_once('/') {
            Some((game, file)) => (game, file),
            None => ("", path),
        };
        self.mounts
            .mount_pack(id, game.as_bytes(), file.as_bytes(), source.pack.clone());
        self.pack_sources.insert(id.0, source.clone());
        self.packs.insert(String::from(path), source);
        id
    }

    /// FS_Restart(feed): remount every pack under the new
    /// checksum feed, so pure checksums are the ones this
    /// server generation expects. References clear with the
    /// mounts, as FS_ClearPakReferences. The directories are
    /// not read again: pure checksums are made from them
    /// under the table's feed.
    pub fn restart_packs(&mut self, feed: i32) {
        let packs = core::mem::take(&mut self.packs);
        self.mounts.clear(feed as u32);
        self.pack_sources.clear();
        for (name, source) in packs {
            self.mount_source(&name, source);
        }
    }

    /// A fresh host with this host's loose files and every
    /// pack mounted again over the same stores and
    /// directories, for a guest that reads files while the
    /// composition holds this host mutably (UI calls, the
    /// server).
    pub fn pack_snapshot(&self, feed: u32) -> CompositionHost {
        let mut snapshot = CompositionHost {
            files: self.files.clone(),
            range: self.range.clone(),
            #[cfg(test)]
            memory: self.memory.clone(),
            ..CompositionHost::default()
        };
        snapshot.mounts.clear(feed);
        for (name, source) in &self.packs {
            snapshot.mount_source(name, source.clone());
        }
        snapshot
    }

    /// PakChecksums from the mount table: loaded and
    /// referenced lists publish_info and the cp judge read.
    pub fn pak_checksums(&self) -> runtime::engine::server::PakChecksums {
        runtime::engine::server::PakChecksums {
            loaded: self.mounts.loaded_checksums(),
            referenced: self.mounts.needed_checksums(b"baseoa"),
            loaded_names: self.mounts.loaded_names(),
            referenced_names: self.mounts.needed_names(b"baseoa"),
            loaded_pure: self.mounts.loaded_pure_checksums(),
        }
    }

    /// Referenced-pack pure report from the mount table: cgame
    /// and ui pure checksums, general referenced pure
    /// checksums, and the proof text, all under the feed the
    /// packs were mounted with. The server id is the client
    /// core's to add.
    pub fn pak_facts(&self) -> runtime::client::PakFacts {
        let checksums = self.pak_checksums();
        let pure_checksum_of = |name: &[u8]| self.mounts.pure_checksum_of(name).map(|n| n as i32);
        runtime::client::PakFacts {
            checksum_feed: self.mounts.feed() as i32,
            cgame_pure_checksum: pure_checksum_of(b"vm/cgame.qvm"),
            ui_pure_checksum: pure_checksum_of(b"vm/ui.qvm"),
            general_pure_checksums: self
                .mounts
                .referenced_pure_checksums()
                .into_iter()
                .map(|sum| sum as i32)
                .collect(),
            referenced_names: checksums
                .referenced_names
                .split(|b| *b == b' ')
                .filter(|name| !name.is_empty())
                .map(|name| name.to_vec())
                .collect(),
            referenced_checksums: checksums.referenced,
            referenced_pure_report: self.mounts.proof(),
            base_dir: b"baseoa".to_vec(),
            base_paks: 1,
            current_game_dir: b"baseoa".to_vec(),
            ..runtime::client::PakFacts::default()
        }
    }

    /// Mark the pack that `name` comes from as used, without
    /// reading the file: C's SV_TouchFile.
    pub fn touch_packed(&mut self, name: &str) {
        let query = Query {
            name: name.as_bytes(),
            restricted: false,
            packs: true,
            directories: false,
            demo: false,
        };
        let found = self.mounts.candidates(query).next();
        if let Some((_, Candidate::Packed(id, extent))) = found {
            self.mounts.open(id, extent, name.as_bytes());
        }
    }

    pub fn settle_cin_requests_pub(&mut self, requests: Vec<CinRequest>) {
        self.settle_cin_requests(requests);
    }

    fn settle_cin_requests(&mut self, requests: Vec<CinRequest>) {
        for request in requests {
            match request {
                CinRequest::UploadFrame { handle, frame } => {
                    self.cin_frames
                        .insert(handle, (frame.width, frame.height, frame.rgba));
                }
                CinRequest::SubmitAudio {
                    handle,
                    pcm,
                    channels,
                    sample_rate,
                } => self.cin_audio.push((handle, pcm, channels, sample_rate)),
                CinRequest::AlterGameState { active } => self.cin_alter.push(active),
            }
        }
    }

    /// CIN_PlayCinematic with extents and bits.
    pub fn play_cinematic_named(
        &mut self,
        name: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        bits: i32,
    ) -> i32 {
        let normalized = Cinematics::normalized_name(name);
        let bytes = self
            .read_named(&normalized)
            .or_else(|| self.read_named(name))
            .unwrap_or_default();
        let handle = self.cinematics.play(name, bits, bytes);
        if handle >= 0 {
            self.cinematics.set_extents(handle, x, y, w, h);
        }
        handle
    }

    pub fn stop_cinematic(&mut self, handle: i32) -> i32 {
        let (status, requests) = self.cinematics.stop(handle);
        self.settle_cin_requests(requests);
        status as i32
    }

    pub fn run_cinematic_now(&mut self, handle: i32) -> i32 {
        let (status, requests) = self.cinematics.run(handle, self.clock_ms);
        self.settle_cin_requests(requests);
        status as i32
    }

    pub fn draw_cinematic(&mut self, handle: i32) {
        let _ = self.run_cinematic_now(handle);
    }

    pub fn set_cinematic_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32) {
        self.cinematics.set_extents(handle, x, y, w, h);
    }

    pub fn run_cinematics(&mut self, now_ms: i32) {
        for handle in 0..16 {
            if self.cinematics.status(handle) == CinStatus::Play {
                let (_, requests) = self.cinematics.run(handle, now_ms);
                self.settle_cin_requests(requests);
            }
        }
    }

    /// AVI legs become storage requests in leg order:
    /// create and append are appends to the user-state
    /// blob, header rewrite is a whole-blob write of the
    /// header leg the session settled, close is a flush,
    /// print is a log. The demo-download rule does not
    /// apply: AVI is a user file, not a demo stream.
    pub fn settle_avi_legs(&mut self, legs: Vec<AviLeg>, next_id: &mut u64) {
        for leg in legs {
            let mut request = |kind, path: String, bytes: Vec<u8>| {
                *next_id += 1;
                HostRequest::Storage(StorageRequest {
                    id: *next_id,
                    kind,
                    class: StorageClass::UserState,
                    durability: StorageDurability::Flush,
                    path,
                    bytes,
                    expected_checksum: None,
                })
            };
            match leg {
                AviLeg::Create { path, header } => {
                    let r = request(StorageKind::Write, path, header);
                    self.requests.push(r);
                }
                AviLeg::Append { path, bytes } => {
                    let r = request(StorageKind::Append, path, bytes);
                    self.requests.push(r);
                }
                AviLeg::RewriteHeader { path, header } => {
                    // Header rewrite seeks to zero in C. The
                    // storage contract is whole-blob; the
                    // composition keeps the file bytes in
                    // cache so the rewrite splices the header
                    // over the cached prefix and writes whole.
                    let mut bytes = self.files.get(&path).cloned().unwrap_or_default();
                    if bytes.len() < header.len() {
                        bytes.resize(header.len(), 0);
                    }
                    bytes[..header.len()].copy_from_slice(&header);
                    self.files.insert(path.clone(), bytes.clone());
                    let r = request(StorageKind::Write, path, bytes);
                    self.requests.push(r);
                }
                AviLeg::Close { path } => {
                    let r = request(StorageKind::Flush, path, Vec::new());
                    self.requests.push(r);
                }
                AviLeg::Print { line } => {
                    self.requests.push(HostRequest::Log { text: line });
                }
            }
        }
    }
}

impl RenderHost for CompositionHost {
    fn log(&mut self, _level: LogLevel, message: &str) {
        self.requests.push(HostRequest::Log {
            text: String::from(message),
        });
    }
    fn milliseconds(&mut self) -> i32 {
        self.clock_ms
    }
    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        self.read_named(path)
    }
    fn file_exists(&mut self, path: &str) -> bool {
        self.exists_named(path)
    }
    fn list_files(&mut self, directory: &str, extension: &str) -> Vec<String> {
        self.list_named(directory, extension)
    }
    fn write_file(&mut self, path: &str, bytes: &[u8]) {
        self.files.insert(String::from(path), bytes.to_vec());
        self.requests.push(HostRequest::Storage(StorageRequest {
            id: 0,
            kind: StorageKind::Write,
            class: StorageClass::UserState,
            durability: StorageDurability::Flush,
            path: String::from(path),
            bytes: bytes.to_vec(),
            expected_checksum: None,
        }));
    }
    fn play_cinematic(&mut self, name: &str) -> i32 {
        self.play_cinematic_named(name, 0, 0, 0, 0, 16)
    }
    fn run_cinematic(&mut self, handle: i32) {
        let _ = self.run_cinematic_now(handle);
    }
    fn upload_cinematic(&mut self, handle: i32) {
        let _ = self.run_cinematic_now(handle);
    }
    fn save_jpeg(&mut self, path: &str, q: i32, w: i32, h: i32, rgb: &[u8]) {
        let encoded = self.encode_jpeg(q, w, h, rgb);
        if !encoded.is_empty() {
            self.write_file(path, &encoded);
        }
    }
    fn encode_jpeg(&mut self, q: i32, w: i32, h: i32, rgb: &[u8]) -> Vec<u8> {
        // Renderer capture is bottom-up packed RGB; the
        // formats encoder flips explicitly (E3.1 leg).
        if w <= 0 || h <= 0 {
            return Vec::new();
        }
        runtime::formats::image::encode::encode_rgb(
            rgb,
            w as u32,
            h as u32,
            w as usize * 3,
            q,
            runtime::formats::image::encode::RowOrder::BottomUp,
        )
        .unwrap_or_default()
    }
    fn write_avi_frame(&mut self, bytes: &[u8]) {
        if let Some(handle) = self.avi_handle {
            let legs = self.avi.write_video(handle, bytes);
            let mut id = 0;
            self.settle_avi_legs(legs, &mut id);
        }
    }
    fn swap_buffers(&mut self) {
        self.swaps += 1;
        self.requests.push(HostRequest::Present);
    }
    fn set_gamma_ramp(&mut self, _ramp: &[u8; 256]) {
        self.gamma_ramps += 1;
    }
    fn low_physical_memory(&mut self) -> bool {
        false
    }
    fn rand_next(&mut self) -> i32 {
        // The product answers rand() from the Emscripten
        // libc (musl): seed = 6364136223846793005*seed + 1,
        // return seed >> 33, RAND_MAX 0x7fffffff. The raw
        // host carries the same stream so renderer noise
        // (512 draws at open) matches under harness_seed.
        self.rng = self
            .rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.rng >> 33) as i32
    }
    fn rand_max(&self) -> i32 {
        0x7fff_ffff
    }
    fn sin(&self, x: f64) -> f64 {
        runtime::render::host::sin_f64(x)
    }
    fn cos(&self, x: f64) -> f64 {
        runtime::render::host::cos_f64(x)
    }
    fn tan(&self, x: f64) -> f64 {
        runtime::render::host::tan_f64(x)
    }
    fn acos(&self, x: f64) -> f64 {
        runtime::render::host::acos_f64(x)
    }
    fn sqrt(&self, x: f64) -> f64 {
        runtime::render::host::sqrt_f64(x)
    }
    fn pow(&self, base: f64, exp: f64) -> f64 {
        runtime::render::host::pow_f64(base, exp)
    }
    fn powf(&self, base: f32, exp: f32) -> f32 {
        runtime::render::host::powf_f32(base, exp)
    }
    fn log2(&self, x: f64) -> f64 {
        runtime::render::host::log2_f64(x)
    }
}

/// What the open chat field is given: an engine key number or a
/// typed character.
#[derive(Clone, Copy)]
enum ChatInput {
    Key(i32),
    Char(char),
}

/// The composed raw engine. `G` is the GPU leg: imported
/// `gl.*` functions in the wasm module, a recording stub
/// in native tests.
pub struct EngineComposition<G: Gpu + 'static> {
    pub wiring: EngineWiring,
    pub render_config: RenderConfig,
    pub dma_ring: Vec<u8>,
    pub dma_pos_samples: i32,
    pub audio_open: Option<AudioOutputConfig>,
    /// Client guest host: cgame and UI QVMs, trap
    /// dispatch, console, cinematics, script set, and
    /// the retained services that own renderer, host
    /// files and packs, and mixer.
    pub client_host: Box<ClientHost>,
    /// Server guest host: game QVM trap dispatch and bot
    /// dispatch over the composition engine services.
    pub server_host: Box<ServerHost>,
    pub voip_capture: Option<Box<VoipCapture>>,
    pub voip_settings: VoipSettings,
    pub voip_packets: Vec<VoipPacket>,
    pub capture_enabled: bool,
    pub botlib: BotlibSelection,
    pub mumble: MumbleLink,
    pub canvas: Option<CanvasSize>,
    pub gl_capabilities: Option<GlCapabilities>,
    pub gl_lost: bool,
    pub initialized: bool,
    pub server_msec_total: i64,
    pub client_msec_total: i64,
    pub storage_next_id: u64,
    pub pending_storage: BTreeMap<u64, StorageRequest>,
    /// Flip-page menu leg state: packs requested through
    /// storage fetch, UI guest loaded and main menu active,
    /// or load failed loudly once.
    pub packs_requested: bool,
    /// The saved config as last read or written.
    saved_config: Vec<u8>,
    /// default.cfg has had its one run.
    default_config_run: bool,
    pub ui_menu_active: bool,
    pub ui_menu_failed: bool,
    renderer_stale: bool,
    ui_snapshot: Option<Box<CompositionHost>>,
    ui_snapshot_stamp: (usize, usize, usize),
    server_files_stamp: u64,
    pub pending_commands: Vec<String>,
    pub demo_feed: Option<(Vec<u8>, usize)>,
    pub demo_frames: u64,
    pub fixedtime_ms: i32,
    pub harness_scene: Option<(String, i32)>,
    pub harness_seed: u32,
    /// Every `set` value in set order (product state: the
    /// userinfo, lifecycle facts, `vstr`, and the server
    /// console replay read it).
    pub settings: Settings,
    /// Startup `set` commands scanned once, before the first
    /// guest loads (Com_Init order).
    startup_scanned: bool,
    pending_qkey_draws: bool,
    pub cmd_wait: i32,
    pub command_pack_deferred: bool,
    pub loopback_connected: bool,
    /// Client datagrams for the loopback server seat,
    /// queued by the transport send callback and drained
    /// into the server packet leg each step.
    pub loopback_client_outbox: Rc<RefCell<VecDeque<Vec<u8>>>>,
    /// Loopback queues by reader, one FIFO each. This is
    /// the C loopbacks[2] ordering: NET_SendLoopPacket
    /// appends at send time and each reader drains in send
    /// order, client reader first, then server reader,
    /// twice per Com_Frame. Phase timing comes from when
    /// event_loop runs, never from a second queue: a
    /// phase queue lets a later snapshot overtake an
    /// earlier gamestate and netchan drops it as stale.
    loopback_to_client: VecDeque<Vec<u8>>,
    loopback_to_server: VecDeque<Vec<u8>>,
    real_now_ms: u32,
    pub server_initialized: bool,
    pub server_running: bool,
    pub voip_receive: VoipReceive,
    /// First-snapshot reseed latch: CL_FirstSnapshot pins
    /// the harness seed at first active play, per map and
    /// per demo. The map leg carried it until the loopback
    /// snapshot leg landed; now the seat snapshot does.
    pub snapshot_reseeded: bool,
    pub loopback_datagrams: u64,
    pub loopback_snapshots: u64,
    pub instruments: instrument::Shared,
    pub vclock_started: bool,
    /// Mouse grab last asked of the host (IN_Frame's
    /// activate/deactivate), None before the first decision.
    pub mouse_grabbed: Option<(bool, bool)>,
    /// Storage completions handed over by `step_owned`.
    incoming_storage: Vec<crate::contract::StorageCompletion>,
    pub demo_first_snapshot: bool,
    pub console_partial: String,
    pub server_console_partial: String,
    /// Registered gfx/2d/bigchars handle for the console
    /// draw leg; reset whenever the renderer is reopened,
    /// since handles belong to one renderer.
    console_charset: Option<i32>,
    /// Registered `console` background shader handle.
    console_shader: Option<i32>,
    /// Registered `white` solid fill shader handle.
    console_white: Option<i32>,
    /// Current drop-down console height fraction (0.0..=1.0).
    console_display_frac: f32,
    pub view_origin: [f32; 3],
    pub view_angles: [f32; 3],
    /// Cbot test instrument, profiling feature only.
    /// Distribution builds carry none of these fields.
    #[cfg(feature = "cbot")]
    cbot_host: runtime::CbotHost,
    #[cfg(feature = "cbot")]
    cbot_was_enabled: bool,
    #[cfg(feature = "cbot")]
    cbot_nav_map: Vec<u8>,
    #[cfg(feature = "cbot")]
    cbot_nav_server_id: i32,
    #[cfg(feature = "cbot")]
    cbot_nav_offered: bool,
    make_gpu: fn() -> G,
}

/// `qtime_t` fields for an epoch second count, in UTC
/// (q_shared.h:1367 field order). `Com_RealTime` answers
/// local time in C; the raw host has no timezone service,
/// and the harness virtual clock epoch is judged in UTC,
/// so the fields derive from the same epoch second count
/// the trap answers. Zero fields here made the game's
/// `g_timestamp` serverinfo cvar constant across a
/// `map_restart`, so the serverinfo configstring never
/// reposted and the post-restart snapshot stayed under
/// the fragment size where the reference fragments it.
fn qtime_fields(epoch_secs: i32) -> [i32; 9] {
    let secs = i64::from(epoch_secs);
    let days = secs.div_euclid(86_400);
    let day_secs = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Hinnant's
    // algorithm, shifted to a March-based year).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = doy - (153 * mp + 2) / 5 + 1;
    let mon = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if mon <= 2 { y + 1 } else { y };
    // Day of year from the civil date.
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let yday: i64 = month_days[..(mon - 1) as usize].iter().sum::<i64>() + mday - 1;
    [
        (day_secs % 60) as i32,
        ((day_secs / 60) % 60) as i32,
        (day_secs / 3600) as i32,
        mday as i32,
        (mon - 1) as i32,
        (year - 1900) as i32,
        // 1970-01-01 was a Thursday.
        (days + 4).rem_euclid(7) as i32,
        yday as i32,
        0,
    ]
}

fn split_commands(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            ';' | '\n' | '\r' if !quoted => {
                let part = cur.trim();
                if !part.is_empty() {
                    out.push(String::from(part));
                }
                cur.clear();
            }
            '/' if !quoted && chars.peek() == Some(&'/') => {
                // Line comment to end of line.
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
                let part = cur.trim();
                if !part.is_empty() {
                    out.push(String::from(part));
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    let part = cur.trim();
    if !part.is_empty() {
        out.push(String::from(part));
    }
    out
}

fn tokenize(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has {
                    out.push(core::mem::take(&mut cur));
                    has = false;
                }
            }
            _ => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

fn rest_after(line: &str, tokens: usize) -> String {
    // Raw remainder after N whitespace-separated tokens,
    // preserving quotes for reliable command forwarding.
    let mut rest = line.trim_start();
    for _ in 0..tokens {
        let mut quoted = false;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            if c == '"' {
                quoted = !quoted;
            }
            if c.is_whitespace() && !quoted {
                end = i;
                break;
            }
        }
        rest = rest[end..].trim_start();
    }
    String::from(rest)
}

impl<G: Gpu + 'static> EngineComposition<G> {
    pub fn new(make_gpu: fn() -> G) -> Self {
        let output = OutputSpec {
            sample_rate: 48_000,
            channels: DMA_CHANNELS,
            format: SampleFormat::Signed16,
            ring_frames: DMA_RING_FRAMES,
            // As SDL reports: the mixer then leads the play
            // position by s_mixPreStep (50 ms). The position
            // it has is about a frame old; a shorter lead
            // cuts the start off new sounds.
            submission_chunk: 1,
        };
        let mut mixer = Mixer::new(output, MixerConfig::default());
        mixer.enable_session();
        let instruments = instrument::shared();
        let services: GuestServices<G> = GuestServices::with_instruments(
            CompositionHost::default(),
            mixer,
            alloc::rc::Rc::clone(&instruments),
        );
        let loopback_client_outbox: Rc<RefCell<VecDeque<Vec<u8>>>> =
            Rc::new(RefCell::new(VecDeque::new()));
        let outbox = Rc::clone(&loopback_client_outbox);
        let transport = CallbackTransport::new(
            runtime::transport::Capabilities {
                max_datagram: 16384,
                broadcast: false,
                multicast: false,
                discovery: false,
                master_server: false,
                authorize_server: false,
                resolve: false,
            },
            Vec::new(),
            Box::new(move |to, bytes| match to {
                runtime::transport::Destination::Endpoint(id) if id.0 == 1 => {
                    outbox.borrow_mut().push_back(bytes.to_vec());
                    runtime::transport::SendOutcome::Sent
                }
                _ => runtime::transport::SendOutcome::UnknownEndpoint,
            }),
        );
        Self {
            wiring: EngineWiring::new(48, 128, false),
            render_config: RenderConfig {
                // Screenshot readback bypasses the JS gamma
                // final pass, so capture applies the
                // brightness correction table, as the
                // product does with a display ramp.
                device_supports_gamma: true,
                ..RenderConfig::default()
            },
            dma_ring: alloc::vec![0u8; output.ring_bytes()],
            dma_pos_samples: 0,
            audio_open: None,
            client_host: Box::new(ClientHost::new(
                game_composition(),
                runtime::ClientCore::new(ClientSettings::default()),
                Box::new(transport),
                Box::new(services),
                Box::new(NoInput),
            )),
            server_host: Box::new(ServerHost::new(
                game_composition(),
                Box::new(CompositionEngine::with_instruments(alloc::rc::Rc::clone(
                    &instruments,
                ))),
            )),
            voip_capture: VoipCapture::new().ok().map(Box::new),
            voip_settings: VoipSettings::default(),
            voip_packets: Vec::new(),
            capture_enabled: false,
            botlib: BotlibSelection::Rust,
            mumble: MumbleLink::default(),
            canvas: None,
            gl_capabilities: None,
            gl_lost: false,
            initialized: false,
            server_msec_total: 0,
            client_msec_total: 0,
            storage_next_id: 0,
            pending_storage: BTreeMap::new(),
            packs_requested: false,
            saved_config: Vec::new(),
            default_config_run: false,
            ui_menu_active: false,
            ui_menu_failed: false,
            renderer_stale: false,
            ui_snapshot: None,
            ui_snapshot_stamp: (0, 0, 0),
            server_files_stamp: 0,
            pending_commands: Vec::new(),
            demo_feed: None,
            demo_frames: 0,
            fixedtime_ms: 0,
            harness_scene: None,
            harness_seed: 0,
            settings: Settings::default(),
            startup_scanned: false,
            pending_qkey_draws: false,
            cmd_wait: 0,
            command_pack_deferred: false,
            loopback_connected: false,
            loopback_client_outbox,
            loopback_to_client: VecDeque::new(),
            loopback_to_server: VecDeque::new(),
            real_now_ms: 0,
            server_initialized: false,
            server_running: false,
            voip_receive: VoipReceive::new(-1),
            snapshot_reseeded: false,
            loopback_datagrams: 0,
            loopback_snapshots: 0,
            instruments,
            vclock_started: false,
            mouse_grabbed: None,
            incoming_storage: Vec::new(),
            demo_first_snapshot: false,
            console_partial: String::new(),
            server_console_partial: String::new(),
            console_charset: None,
            console_shader: None,
            console_white: None,
            console_display_frac: 0.0,
            view_origin: [0.0; 3],
            view_angles: [0.0; 3],
            #[cfg(feature = "cbot")]
            cbot_host: runtime::CbotHost::new(),
            #[cfg(feature = "cbot")]
            cbot_was_enabled: false,
            #[cfg(feature = "cbot")]
            cbot_nav_map: Vec::new(),
            #[cfg(feature = "cbot")]
            cbot_nav_server_id: 0,
            #[cfg(feature = "cbot")]
            cbot_nav_offered: false,
            make_gpu,
        }
    }

    /// Guest glconfig_t bytes from canvas and capability
    /// facts. Layout mirrors tr_types.h: three 1024-byte
    /// strings, an 8192-byte extensions string, then the
    /// int block with vidWidth/vidHeight at 11304/11308
    /// and windowAspect at 11312. Without this the UI
    /// guest draws its menu at 0x0.
    fn sync_glconfig(&mut self) {
        let (w, h) = self
            .canvas
            .map(|c| (c.width as i32, c.height as i32))
            .unwrap_or((640, 480));
        let mut buf = alloc::vec![0u8; 11332];
        let put = |buf: &mut [u8], at: usize, v: i32| {
            buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };
        let caps = self.gl_capabilities.clone();
        put(
            &mut buf,
            11264,
            caps.as_ref()
                .map(|c| c.max_texture_size as i32)
                .unwrap_or(8192),
        );
        put(
            &mut buf,
            11268,
            caps.as_ref()
                .map(|c| c.max_texture_units as i32)
                .unwrap_or(8),
        );
        put(&mut buf, 11272, 32);
        put(&mut buf, 11276, 24);
        put(&mut buf, 11280, 8);
        put(&mut buf, 11304, w);
        put(&mut buf, 11308, h);
        let aspect = if h > 0 {
            w as f32 / h as f32
        } else {
            4.0 / 3.0
        };
        buf[11312..11316].copy_from_slice(&aspect.to_le_bytes());
        self.client_host.state.core.glconfig = buf;
        self.client_host.state.screen_facts.vid_width = w;
        self.client_host.state.screen_facts.vid_height = h;
    }

    fn storage_request(&mut self, mut request: StorageRequest) -> HostRequest {
        self.storage_next_id += 1;
        request.id = self.storage_next_id;
        self.pending_storage.insert(request.id, request.clone());
        HostRequest::Storage(request)
    }

    /// A pack fetch is still in flight. A failed fetch is
    /// settled, so a missing pack does not count.
    fn packs_pending(&self) -> bool {
        self.pending_storage
            .values()
            .any(|r| r.class == StorageClass::PackCache)
    }

    /// Settle storage completions live: bytes land in the
    /// file cache the renderer and VFS read, pack handles
    /// mount by name, listings feed completion candidates,
    /// writes update the cache optimistically only on
    /// completion so a quota refusal cannot fake a config.
    fn settle_storage(&mut self, frame: &FrameInput) {
        // Completions handed over by step_owned are consumed
        // uncopied; a borrowed frame (step) clones.
        let owned = core::mem::take(&mut self.incoming_storage);
        let completions = owned.into_iter().chain(frame.storage.iter().cloned());
        for completion in completions {
            let Some(request) = self.pending_storage.remove(&completion.id) else {
                continue;
            };
            if let Ok(value) = completion.result {
                match value {
                    StorageValue::Bytes(bytes) => {
                        if request.class == StorageClass::PackCache {
                            // A pack is never answered with its
                            // bytes: archives stay at rest in the
                            // host and arrive as a handle. Say so
                            // and hold nothing.
                            client_services::<G>(&mut self.client_host)
                                .host
                                .requests
                                .push(HostRequest::Log {
                                    text: alloc::format!(
                                        "raw page: pack {} answered with {} bytes instead of a pack handle; not held",
                                        request.path,
                                        bytes.len()
                                    ),
                                });
                        } else {
                            client_services::<G>(&mut self.client_host)
                                .host
                                .files
                                .insert(request.path.clone(), bytes);
                        }
                    }
                    StorageValue::Written { .. } => {
                        if matches!(request.kind, StorageKind::Write | StorageKind::Append) {
                            let entry = client_services::<G>(&mut self.client_host)
                                .host
                                .files
                                .entry(request.path.clone())
                                .or_default();
                            if request.kind == StorageKind::Write {
                                *entry = request.bytes.clone();
                            } else {
                                entry.extend_from_slice(&request.bytes);
                            }
                        }
                    }
                    StorageValue::Pack {
                        handle, size_bytes, ..
                    } => {
                        // The pack rests whole in the host. Its
                        // end and central directory are read by
                        // range and mounted in search order; the
                        // archive itself is never read here.
                        let host = &mut client_services::<G>(&mut self.client_host).host;
                        let mounted = host.mount_host_pack(&request.path, handle, size_bytes);
                        let text = alloc::format!(
                            "raw page: pack {} {} ({size_bytes} bytes)",
                            request.path,
                            if mounted.is_some() {
                                "mounted"
                            } else {
                                "not a pack"
                            },
                        );
                        host.requests.push(HostRequest::Log { text });
                        if mounted.is_some() {
                            // Shader scripts load at renderer
                            // open; a pack landing after open
                            // makes the renderer stale until the
                            // menu leg reopens it.
                            self.renderer_stale = true;
                        } else {
                            // The host keeps nothing open for a
                            // file the engine cannot use.
                            let release = self.storage_request(StorageRequest {
                                id: 0,
                                kind: StorageKind::ReleasePack,
                                class: StorageClass::PackCache,
                                durability: StorageDurability::BestEffort,
                                path: request.path.clone(),
                                bytes: Vec::new(),
                                expected_checksum: request.expected_checksum.clone(),
                            });
                            client_services::<G>(&mut self.client_host)
                                .host
                                .requests
                                .push(release);
                        }
                    }
                    StorageValue::Names(_) | StorageValue::Quota { .. } | StorageValue::Done => {}
                }
            } else if let Err(error) = completion.result {
                // A first visit has no saved config.
                if request.path == SAVED_CONFIG && request.kind == StorageKind::Read {
                    continue;
                }
                client_services::<G>(&mut self.client_host)
                    .host
                    .requests
                    .push(HostRequest::Log {
                        text: alloc::format!(
                            "raw page: storage {} failed: {error:?}",
                            request.path
                        ),
                    });
            }
        }
    }

    fn settle_effects(&mut self, effects: Effects, requests: &mut Vec<HostRequest>) {
        self.settle_effects_performed(effects, requests, false, false);
    }

    fn settle_effects_performed(
        &mut self,
        effects: Effects,
        requests: &mut Vec<HostRequest>,
        sends_performed: bool,
        mut after_load: bool,
    ) {
        for effect in effects.effects {
            match effect {
                Effect::Console { line, .. } => {
                    self.console_partial
                        .push_str(&String::from_utf8_lossy(&line));
                    while let Some(at) = self.console_partial.find('\n') {
                        let text: String = self.console_partial.drain(..=at).collect();
                        self.console_print(&text);
                        requests.push(HostRequest::Log {
                            text: text.trim_end_matches(['\n', '\r']).to_owned(),
                        });
                    }
                }
                Effect::Command { line } => self.queue_command(&String::from_utf8_lossy(&line)),
                Effect::FileCreate { path } => {
                    let r = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Write,
                        class: StorageClass::UserState,
                        durability: StorageDurability::BestEffort,
                        path: String::from_utf8_lossy(&path).into_owned(),
                        bytes: Vec::new(),
                        expected_checksum: None,
                    });
                    requests.push(r);
                }
                Effect::FileAppend { path, bytes } => {
                    let r = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Append,
                        class: StorageClass::UserState,
                        durability: StorageDurability::BestEffort,
                        path: String::from_utf8_lossy(&path).into_owned(),
                        bytes,
                        expected_checksum: None,
                    });
                    requests.push(r);
                }
                Effect::FileRename { from, to } => {
                    // Downloads rename temp to final: move the
                    // cache entry and write the final blob
                    // through storage; the temp delete rides
                    // the same request order.
                    let from = String::from_utf8_lossy(&from).into_owned();
                    let to = String::from_utf8_lossy(&to).into_owned();
                    let bytes = client_services::<G>(&mut self.client_host)
                        .host
                        .files
                        .remove(&from)
                        .unwrap_or_default();
                    client_services::<G>(&mut self.client_host)
                        .host
                        .files
                        .insert(to.clone(), bytes.clone());
                    let write = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Write,
                        class: StorageClass::UserState,
                        durability: StorageDurability::Flush,
                        path: to,
                        bytes,
                        expected_checksum: None,
                    });
                    requests.push(write);
                    let delete = self.storage_request(StorageRequest {
                        id: 0,
                        kind: StorageKind::Delete,
                        class: StorageClass::UserState,
                        durability: StorageDurability::BestEffort,
                        path: from,
                        bytes: Vec::new(),
                        expected_checksum: None,
                    });
                    requests.push(delete);
                }
                Effect::FileClose { path } => {
                    // Close is the flush point: rewrite the
                    // file with flush durability. The cache
                    // only learns of a write when it completes,
                    // so replay the ones still pending.
                    let path = String::from_utf8_lossy(&path).into_owned();
                    let mut bytes = client_services::<G>(&mut self.client_host)
                        .host
                        .files
                        .get(&path)
                        .cloned();
                    // Ids ascend in request order.
                    for pending in self.pending_storage.values() {
                        if pending.path != path {
                            continue;
                        }
                        match pending.kind {
                            StorageKind::Write => bytes = Some(pending.bytes.clone()),
                            StorageKind::Append => bytes
                                .get_or_insert_default()
                                .extend_from_slice(&pending.bytes),
                            _ => {}
                        }
                    }
                    if let Some(bytes) = bytes {
                        let r = self.storage_request(StorageRequest {
                            id: 0,
                            kind: StorageKind::Write,
                            class: StorageClass::UserState,
                            durability: StorageDurability::Flush,
                            path,
                            bytes,
                            expected_checksum: None,
                        });
                        requests.push(r);
                    }
                }
                Effect::RedirectOutput { bytes, .. } => requests.push(HostRequest::Log {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                }),
                Effect::Error { code, reason } => {
                    // Fault value, never a longjmp across a
                    // Rust frame: code 0 is the non-raising
                    // refusal line, the rest drop the demo
                    // and loopback legs and log the reason.
                    let text = String::from_utf8_lossy(&reason).into_owned();
                    if code != 0 {
                        self.demo_feed = None;
                        self.loopback_connected = false;
                        self.snapshot_reseeded = false;
                    }
                    requests.push(HostRequest::Log {
                        text: alloc::format!("raw client error {code}: {text}"),
                    });
                }
                Effect::RestartFilesystem { checksum_feed, .. } => {
                    // FS_ConditionalRestart(feed) at
                    // gamestate: remount under the feed (the
                    // spawn restart already did, so this is
                    // the same generation), re-sync server.
                    client_services::<G>(&mut self.client_host)
                        .host
                        .restart_packs(checksum_feed);
                    self.sync_server_files();
                    requests.push(HostRequest::Log {
                        text: alloc::format!("raw: filesystem restart feed {checksum_feed}"),
                    });
                }
                Effect::Voice {
                    sender,
                    generation,
                    sequence,
                    frames,
                    flags,
                    data,
                } => {
                    self.voip_receive
                        .set_demo_playing(self.client_host.state.core.demo_playing);
                    let legs = self
                        .voip_receive
                        .receive(sender, generation, sequence, frames, flags, &data);
                    for leg in legs {
                        let mut bytes = Vec::with_capacity(leg.samples.len() * 2);
                        for sample in &leg.samples {
                            bytes.extend_from_slice(&sample.to_le_bytes());
                        }
                        client_services::<G>(&mut self.client_host)
                            .mixer
                            .push_raw_samples(
                                leg.stream,
                                leg.samples.len(),
                                leg.sample_rate,
                                2,
                                1,
                                &bytes,
                                leg.gain,
                                leg.entity,
                                &MixSettings::default(),
                            );
                    }
                }
                Effect::Send { to, bytes } => {
                    // ClientHost::perform already sent these
                    // through the transport callback into the
                    // loopback outbox. Queueing the effect
                    // again duplicated every client packet:
                    // connect twice, usercmd twice, cp twice.
                    // Sends after LoadLevel are the exception:
                    // perform skips them for the binder order
                    // LoadLevel, fresh cp, then the writes, so
                    // composition queues those itself.
                    if sends_performed && !after_load {
                        continue;
                    }
                    match to {
                        runtime::transport::Destination::Endpoint(id) if id.0 == 1 => {
                            self.loopback_client_outbox.borrow_mut().push_back(bytes);
                        }
                        other => requests.push(HostRequest::Log {
                            text: alloc::format!(
                                "raw: send to {other:?} unresolved (no remote endpoint leg)"
                            ),
                        }),
                    }
                }
                // LoadLevel settles in settle_host_step with
                // the cgame init leg; Lifecycle settles in
                // perform into requests plus service calls.
                Effect::LoadLevel { .. } => after_load = true,
                Effect::Lifecycle { .. } => {}
            }
        }
    }

    /// Queue a console command line for the next step.
    /// Raw entry config/command leg: the page passes
    /// ?exec= lines and embedders call queueCommand;
    /// execution settles here, never in JS.
    pub fn queue_command(&mut self, text: &str) {
        for part in split_commands(text) {
            self.pending_commands.push(part);
        }
    }

    /// Settle a server outcome step. Guest console commands
    /// (G_SEND_CONSOLE_COMMAND, EXEC_APPEND) append to the
    /// command buffer: ExitLevel's `vstr nextmap` and vote
    /// `clientkick` ride this leg. Dropping it strands the
    /// match in intermission forever.
    fn settle_server_step(&mut self, step: ServerStep, requests: &mut Vec<HostRequest>) {
        match step {
            ServerStep::Done => {}
            ServerStep::Request(EngineRequest::RunCommand { command, .. }) => {
                self.queue_command(&String::from_utf8_lossy(&command));
            }
            ServerStep::Request(other) => {
                Self::log_req(
                    requests,
                    alloc::format!("raw server: unhandled request {other:?}"),
                );
            }
        }
    }

    fn record_cvar(&mut self, name: &str, value: &str) {
        self.settings.record(name, value);
        self.instruments.borrow_mut().setting(name, value);
    }

    fn scan_startup_cvars(&mut self) {
        if self.startup_scanned || self.pending_commands.is_empty() {
            return;
        }
        let pending = self.pending_commands.clone();
        for line in &pending {
            for part in split_commands(line) {
                let part = part.trim().trim_start_matches('+').trim();
                let toks = tokenize(part);
                if toks.len() >= 2
                    && matches!(
                        toks[0].to_ascii_lowercase().as_str(),
                        "set" | "seta" | "sets" | "setu"
                    )
                {
                    let value = if toks.len() > 2 {
                        toks[2..].join(" ")
                    } else {
                        String::new()
                    };
                    self.record_cvar(&toks[1], &value);
                }
            }
        }
        self.configure_startup();
        // Com_Init order: startup +set variables, srand
        // from harness_seed, qport random bytes, renderer
        // noise at CL_Init, then qkey random bytes. Scan
        // runs before storage, UI load, and the GL host
        // event that opens the renderer, so seed and qport
        // settle here and qkey draws pend until after host
        // events. Seeding in the later set command put
        // renderer noise on the unseeded stream and left
        // spawn checksum draws 512 positions early.
        // Seeding is a harness control: the product draws
        // from its default stream whatever the settings say.
        let seed = if instrument::Instruments::ON {
            self.settings.parse::<u32>("harness_seed").unwrap_or(0)
        } else {
            0
        };
        if seed != 0 && self.harness_seed != seed {
            self.harness_seed = seed;
            let host = &mut client_services::<G>(&mut self.client_host).host;
            host.seed_rng(seed);
            // Com_Init qport: Com_RandomBytes into an int,
            // then Netchan_Init(qport & 0xffff) registers
            // net_qport with the masked value (common.c,
            // net_chan.c). The connect userinfo and the
            // packet qport short both carry the mask; the
            // full int never matches the server route.
            let mut qport = 0i32;
            for i in 0..4 {
                qport |= (host.rand_next() % 256) << (i * 8);
            }
            self.client_host.state.core.settings.qport = qport & 0xffff;
            self.pending_qkey_draws = true;
        }
    }

    fn configure_startup(&mut self) {
        if self.startup_scanned {
            return;
        }
        self.startup_scanned = true;
        self.instruments.borrow_mut().configure(&self.settings);
    }

    /// Match ledger and network schedule latch on first
    /// loopback traffic, as the C harness configured them.
    fn ensure_net_configured(&mut self, requests: &mut Vec<HostRequest>) {
        let error = {
            let mut instruments = self.instruments.borrow_mut();
            instruments.configure_match(&self.settings);
            instruments.configure_net(&self.settings, self.real_now_ms)
        };
        if let Some(line) = error {
            Self::log_req(requests, line);
        }
    }

    fn drain_harness(&mut self, requests: &mut Vec<HostRequest>) {
        if !self.console_partial.is_empty() {
            let text = core::mem::take(&mut self.console_partial);
            Self::log_req(requests, text);
        }
        if !self.server_console_partial.is_empty() {
            let text = core::mem::take(&mut self.server_console_partial);
            let text = text.trim();
            if !text.is_empty() {
                Self::log_req(requests, alloc::format!("raw server: {text}"));
            }
        }
        // File legs first, then console DONE markers, so a
        // runner stopping on DONE already holds the file.
        let mut drained = Drained::default();
        self.instruments.borrow_mut().drain(&mut drained);
        let Drained { files, mut lines } = drained;
        for instrument::FileChunk { path, text, first } in files {
            if path.is_empty() {
                continue;
            }
            // Delta appends: rewriting the whole ledger
            // every frame is quadratic in match length and
            // dominated the raw bot-match wall time. The
            // first chunk truncates, later chunks append,
            // in request order before DONE markers.
            let files = &mut client_services::<G>(&mut self.client_host).host.files;
            if first {
                files.insert(path.clone(), text.clone().into_bytes());
            } else {
                files
                    .entry(path.clone())
                    .or_default()
                    .extend_from_slice(text.as_bytes());
            }
            let r = self.storage_request(StorageRequest {
                id: 0,
                kind: if first {
                    StorageKind::Write
                } else {
                    StorageKind::Append
                },
                class: StorageClass::UserState,
                durability: StorageDurability::BestEffort,
                path,
                bytes: text.into_bytes(),
                expected_checksum: None,
            });
            requests.push(r);
        }
        for line in lines.drain(..) {
            Self::log_req(requests, line);
        }
    }

    fn refresh_client_net(&mut self) {
        self.instruments
            .borrow_mut()
            .observe_client(&self.client_host.state.core);
    }

    fn sync_server_cvars(&mut self) {
        let order = self.settings.order().to_vec();
        let console = self.server_host.console_mut();
        for (name, value) in order {
            let _ =
                console
                    .cvars
                    .set_safe(name.as_bytes(), Some(value.as_bytes()), &mut console.out);
        }
        console.out.take();
    }

    fn log_req(requests: &mut Vec<HostRequest>, text: String) {
        requests.push(HostRequest::Log { text });
    }

    fn log_server_console(&mut self, text: &str, requests: &mut Vec<HostRequest>) {
        self.server_console_partial.push_str(text);
        while let Some(at) = self.server_console_partial.find('\n') {
            let line: String = self.server_console_partial.drain(..=at).collect();
            let line = line.trim();
            if !line.is_empty() {
                Self::log_req(requests, alloc::format!("raw server: {line}"));
            }
        }
    }

    fn log_server_line(&mut self, text: &str, requests: &mut Vec<HostRequest>) {
        // Operator/status lines are complete records, not
        // guest print fragments. Flush any guest partial
        // first so order stays honest, then log the record.
        if !self.server_console_partial.is_empty() {
            let partial = core::mem::take(&mut self.server_console_partial);
            let partial = partial.trim();
            if !partial.is_empty() {
                Self::log_req(requests, alloc::format!("raw server: {partial}"));
            }
        }
        let text = text.trim();
        if !text.is_empty() {
            Self::log_req(requests, alloc::format!("raw server: {text}"));
        }
    }

    /// CL_ConsolePrint sink: console text enters the
    /// ConsoleUi scrollback for the notify draw leg,
    /// gated by cl_noprint exactly as cl_console.c:462
    /// gates it. The log leg stays beside this; print
    /// here is the in-game console, not the host log.
    fn console_print(&mut self, text: &str) {
        let services = client_services_ref::<G>(&self.client_host);
        if services.cvars.integer(b"cl_noprint") != 0 {
            return;
        }
        let now_ms = services.host.clock_ms;
        let width = (self.render_config.vid_width / 8 - 2).max(1) as usize;
        self.client_host.state.console.print(text, now_ms, width);
    }

    /// One line a console command prints: the in-game console
    /// and the host log.
    fn console_reply(&mut self, text: &str, requests: &mut Vec<HostRequest>) {
        self.console_print(&alloc::format!("{text}\n"));
        Self::log_req(requests, String::from(text));
    }

    /// Com_ExecuteCfg: the key bindings and settings a game
    /// ships with, then the ones the player saved. C runs them
    /// before the startup +set variables, which win; here those
    /// already ran, so a config's own `set` of one is skipped.
    /// The variables the C engine registers itself that menus
    /// and cgame read by name. An earlier `set` keeps its
    /// value.
    fn register_engine_cvars(&mut self) {
        use runtime::flag::{ARCHIVE, LATCH, ROM, USERINFO};
        let userinfo = USERINFO_DEFAULTS.map(|(name, value)| {
            let archived = !matches!(name, "cl_voipProtocol" | "password" | "teamtask");
            let flags = USERINFO | if archived { ARCHIVE } else { 0 };
            (name, value, flags)
        });
        let engine = [
            ("protocol", "68", ROM),
            ("bot_enable", "1", LATCH),
            ("r_dynamiclight", "1", ARCHIVE),
            ("con_notifytime", "3", ARCHIVE),
        ];
        let services = client_services::<G>(&mut self.client_host);
        for (name, value, flags) in userinfo.into_iter().chain(engine) {
            // Cvar_Get refuses only a bad name or a full
            // table, neither possible for these at startup.
            let _ = services
                .cvars
                .get(name.as_bytes(), value.as_bytes(), flags, &mut services.out);
        }
        services.out.take();
    }

    fn exec_configs(&mut self, requests: &mut Vec<HostRequest>) {
        self.register_engine_cvars();
        let startup = self.settings.clone();
        match client_services::<G>(&mut self.client_host)
            .host
            .read_named("default.cfg")
        {
            Some(bytes) => self.exec_config(&bytes, &startup, requests),
            None => Self::log_req(requests, String::from("Couldn't load default.cfg")),
        }
        if let Some(bytes) = client_services::<G>(&mut self.client_host)
            .host
            .files
            .get(SAVED_CONFIG)
        {
            let bytes = bytes.clone();
            self.exec_config(&bytes, &startup, requests);
        }
        // Running them is not a change to save.
        client_services::<G>(&mut self.client_host)
            .cvars
            .modified_flags &= !runtime::flag::ARCHIVE;
        self.client_host.state.core.input.bindings_modified = false;
        self.saved_config = self.config_text();
    }

    fn exec_config(&mut self, bytes: &[u8], startup: &Settings, requests: &mut Vec<HostRequest>) {
        let now_ms = client_services::<G>(&mut self.client_host).host.clock_ms;
        for line in split_commands(&String::from_utf8_lossy(bytes)) {
            let toks = tokenize(&line);
            let is_set = toks.first().is_some_and(|cmd| {
                ["set", "seta", "sets", "setu"]
                    .iter()
                    .any(|set| cmd.eq_ignore_ascii_case(set))
            });
            if is_set && toks.len() > 1 && startup.contains(&toks[1]) {
                continue;
            }
            self.exec_command(&line, now_ms, requests);
        }
    }

    fn config_text(&mut self) -> Vec<u8> {
        let mut text = self.client_host.write_bindings();
        let services = client_services::<G>(&mut self.client_host);
        text.extend(services.cvars.archive(&mut services.out));
        services.out.take();
        text
    }

    /// Com_WriteConfiguration: save when an archived variable or
    /// a binding changed.
    fn save_config(&mut self, requests: &mut Vec<HostRequest>) {
        let cvars_changed = client_services::<G>(&mut self.client_host)
            .cvars
            .modified_flags
            & runtime::flag::ARCHIVE
            != 0;
        if !self.default_config_run
            || !(cvars_changed || self.client_host.state.core.input.bindings_modified)
        {
            return;
        }
        client_services::<G>(&mut self.client_host)
            .cvars
            .modified_flags &= !runtime::flag::ARCHIVE;
        self.client_host.state.core.input.bindings_modified = false;
        let text = self.config_text();
        if text == self.saved_config {
            return;
        }
        self.saved_config = text.clone();
        let write = self.storage_request(StorageRequest {
            id: 0,
            kind: StorageKind::Write,
            class: StorageClass::UserState,
            durability: StorageDurability::Flush,
            path: String::from(SAVED_CONFIG),
            bytes: text,
            expected_checksum: None,
        });
        requests.push(write);
    }

    /// Con_RunConsole + Con_DrawConsole leg (cl_console.c)
    /// in the present settlement, after cgame/UI/harness
    /// scene and before end_frame. Advances the drop-down
    /// fraction, draws the solid console when open (or
    /// disconnected without UI/cgame), and otherwise draws
    /// notify lines and the chat field.
    fn draw_console_notify(&mut self, now_ms: i32, msec: i32) {
        // Refresh config from cvars, binder refresh shape.
        let (notify_ms, notify_lines, autoclear, autochat, conspeed) = {
            let cvars = &client_services::<G>(&mut self.client_host).cvars;
            (
                (cvars.value(b"con_notifytime") * 1000.0) as i32,
                {
                    let n = cvars.integer(b"con_notifylines");
                    if n > 0 { n as usize } else { 3 }
                },
                cvars.integer(b"con_autoclear") != 0,
                cvars.integer(b"con_autochat") != 0,
                {
                    let v = cvars.value(b"scr_conspeed");
                    if v > 0.0 { v } else { 3.0 }
                },
            )
        };
        self.client_host
            .state
            .console
            .set_config(runtime::console_ui::ConsoleConfig {
                autoclear,
                autochat,
                notify_ms,
                notify_lines,
            });
        // Con_RunConsole: scroll toward 0.5 while KEYCATCH_CONSOLE
        // is set, else 0.0.
        let catcher = self.client_host.state.core.input.catcher;
        let final_frac = if catcher & KEYCATCH_CONSOLE != 0 {
            0.5f32
        } else {
            0.0f32
        };
        let step = conspeed * (msec.max(0) as f32) * 0.001;
        if self.console_display_frac < final_frac {
            self.console_display_frac = (self.console_display_frac + step).min(final_frac);
        } else if self.console_display_frac > final_frac {
            self.console_display_frac = (self.console_display_frac - step).max(final_frac);
        }
        let disconnected =
            self.client_host.state.core.state == runtime::client::SessionState::Disconnected;
        let solid_frac = if disconnected && catcher & (KEYCATCH_UI | KEYCATCH_CGAME) == 0 {
            Some(1.0f32)
        } else if self.console_display_frac > 0.0 {
            Some(self.console_display_frac)
        } else {
            None
        };
        if let Some(frac) = solid_frac {
            self.draw_solid_console(frac, now_ms);
            return;
        }
        // Con_DrawConsole draws them over a running game only,
        // and Con_DrawNotify leaves them and the chat field off
        // a menu; the intermission scoreboard keeps the lines.
        let core = &self.client_host.state.core;
        let in_game = matches!(
            core.state,
            runtime::client::SessionState::Active | runtime::client::SessionState::Demo
        );
        let covered = core.input.catcher & (KEYCATCH_UI | KEYCATCH_CGAME) != 0;
        let intermission = core.snap.player[1].as_i32() == PM_INTERMISSION;
        let lines = if in_game && notify_ms > 0 && (!covered || intermission) {
            self.client_host.state.console.notify_lines(now_ms)
        } else {
            Vec::new()
        };
        let chat = (in_game && !covered && core.input.catcher & KEYCATCH_MESSAGE != 0)
            .then(|| self.client_host.state.console.draw(0, now_ms));
        if (lines.is_empty() && chat.is_none())
            || client_services::<G>(&mut self.client_host)
                .renderer
                .is_none()
        {
            return;
        }
        if self.console_charset.is_none() {
            let services = client_services::<G>(&mut self.client_host);
            let renderer = services.renderer.as_mut().expect("checked");
            self.console_charset = renderer
                .register_shader("gfx/2d/bigchars", false, &mut services.host)
                .ok();
        }
        let Some(charset) = self.console_charset else {
            return;
        };
        // g_color_table (q_math.c), index by ^X digit.
        const COLORS: [[f32; 4]; 8] = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 1.0, 1.0, 1.0],
            [1.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        ];
        let services = client_services::<G>(&mut self.client_host);
        let renderer = services.renderer.as_mut().expect("checked");
        let mut v = 0.0f32;
        for line in &lines {
            let mut color = 7usize;
            renderer.set_color(Some(COLORS[color]));
            let mut x = 8.0f32;
            let mut chars = line.text.chars().peekable();
            let mut drew = false;
            while let Some(c) = chars.next() {
                if c == '^'
                    && let Some(&next) = chars.peek()
                    && next.is_ascii_alphanumeric()
                {
                    chars.next();
                    color = (next as u8).wrapping_sub(b'0') as usize & 7;
                    renderer.set_color(Some(COLORS[color]));
                    continue;
                }
                if c != ' ' {
                    let ch = c as u32 & 255;
                    let row = (ch >> 4) as f32;
                    let col = (ch & 15) as f32;
                    renderer.draw_stretch_pic(
                        x,
                        v,
                        8.0,
                        16.0,
                        col * 0.0625,
                        row * 0.0625,
                        col * 0.0625 + 0.0625,
                        row * 0.0625 + 0.0625,
                        charset,
                        &mut services.host,
                    );
                    drew = true;
                }
                x += 8.0;
            }
            if drew {
                v += 16.0;
            }
        }
        // The chat field below the notify lines, in the big
        // characters of the 640x480 screen (Con_DrawNotify,
        // Field_BigDraw).
        if let Some(chat) = chat {
            let xscale = self.render_config.vid_width as f32 / 640.0;
            let yscale = self.render_config.vid_height as f32 / 480.0;
            let (prompt, width) = if chat.chat_team {
                ("say_team:", 25)
            } else {
                ("say:", 30)
            };
            let skip = prompt.len() + 1;
            // The window follows the cursor.
            let first = chat.chat_cursor.saturating_sub(width - 1);
            let visible = chat.chat.chars().skip(first).take(width);
            let blink = (now_ms >> 8) & 1 != 0;
            let cursor = blink.then(|| (skip + chat.chat_cursor - first, '\u{b}'));
            let glyphs = prompt
                .chars()
                .enumerate()
                .chain((skip..).zip(visible))
                .chain(cursor);
            renderer.set_color(Some(COLORS[7]));
            for (column, c) in glyphs {
                if c == ' ' {
                    continue;
                }
                let ch = c as u32 & 255;
                let row = (ch >> 4) as f32;
                let col = (ch & 15) as f32;
                renderer.draw_stretch_pic(
                    (8.0 + column as f32 * 16.0) * xscale,
                    v * yscale,
                    16.0 * xscale,
                    16.0 * yscale,
                    col * 0.0625,
                    row * 0.0625,
                    col * 0.0625 + 0.0625,
                    row * 0.0625 + 0.0625,
                    charset,
                    &mut services.host,
                );
            }
        }
        renderer.set_color(None);
    }

    /// Con_DrawSolidConsole (cl_console.c:663-772): background
    /// shader, red bottom border, version string, scrollback
    /// rows bottom-up, and the `]` input field.
    fn draw_solid_console(&mut self, frac: f32, now_ms: i32) {
        const SMALLCHAR_W: f32 = 8.0;
        const SMALLCHAR_H: f32 = 16.0;
        const VERSION: &str = "ioq3 1.36";
        const COLORS: [[f32; 4]; 8] = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 1.0, 1.0, 1.0],
            [1.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        ];
        if client_services::<G>(&mut self.client_host)
            .renderer
            .is_none()
        {
            return;
        }
        let vid_w = self.render_config.vid_width as f32;
        let vid_h = self.render_config.vid_height as f32;
        let lines_px = ((vid_h * frac) as i32).clamp(0, vid_h as i32);
        if lines_px <= 0 {
            return;
        }
        let lines_f = lines_px as f32;
        if self.console_charset.is_none() {
            let services = client_services::<G>(&mut self.client_host);
            let renderer = services.renderer.as_mut().expect("checked");
            self.console_charset = renderer
                .register_shader("gfx/2d/bigchars", false, &mut services.host)
                .ok();
        }
        if self.console_shader.is_none() {
            let services = client_services::<G>(&mut self.client_host);
            let renderer = services.renderer.as_mut().expect("checked");
            self.console_shader = renderer
                .register_shader("console", false, &mut services.host)
                .ok();
        }
        if self.console_white.is_none() {
            let services = client_services::<G>(&mut self.client_host);
            let renderer = services.renderer.as_mut().expect("checked");
            self.console_white = renderer
                .register_shader("white", false, &mut services.host)
                .ok();
        }
        let Some(charset) = self.console_charset else {
            return;
        };
        let rows = ((lines_px - SMALLCHAR_H as i32) / SMALLCHAR_H as i32).max(0) as usize;
        let draw = self.client_host.state.console.draw(rows + 4, now_ms);
        let draw_input = self.client_host.state.core.state
            == runtime::client::SessionState::Disconnected
            || self.client_host.state.core.input.catcher & KEYCATCH_CONSOLE != 0;
        let services = client_services::<G>(&mut self.client_host);
        let renderer = services.renderer.as_mut().expect("checked");
        // Background shader over the console region.
        let yscale = vid_h / 480.0;
        let bg_y = (frac * 480.0) as i32;
        if bg_y >= 1 {
            if let Some(bg) = self.console_shader {
                renderer.set_color(None);
                renderer.draw_stretch_pic(
                    0.0,
                    0.0,
                    vid_w,
                    bg_y as f32 * yscale,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    bg,
                    &mut services.host,
                );
            } else if let Some(white) = self.console_white {
                renderer.set_color(Some([0.0, 0.0, 0.0, 1.0]));
                renderer.draw_stretch_pic(
                    0.0,
                    0.0,
                    vid_w,
                    bg_y as f32 * yscale,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    white,
                    &mut services.host,
                );
            }
        }
        // Red 2-unit border bar along the bottom edge.
        if let Some(white) = self.console_white {
            renderer.set_color(Some(COLORS[1]));
            renderer.draw_stretch_pic(
                0.0,
                bg_y.max(0) as f32 * yscale,
                vid_w,
                2.0 * yscale,
                0.0,
                0.0,
                0.0,
                0.0,
                white,
                &mut services.host,
            );
        }
        let draw_char = |renderer: &mut Renderer<G>, host: &mut CompositionHost, x: f32, y: f32, c: char| {
            if c == ' ' {
                return;
            }
            let ch = c as u32 & 255;
            let row = (ch >> 4) as f32;
            let col = (ch & 15) as f32;
            renderer.draw_stretch_pic(
                x,
                y,
                SMALLCHAR_W,
                SMALLCHAR_H,
                col * 0.0625,
                row * 0.0625,
                col * 0.0625 + 0.0625,
                row * 0.0625 + 0.0625,
                charset,
                host,
            );
        };
        // Red version string at bottom-right.
        renderer.set_color(Some(COLORS[1]));
        let vlen = VERSION.len();
        for (i, c) in VERSION.chars().enumerate() {
            let x = vid_w - (vlen - i + 1) as f32 * SMALLCHAR_W;
            draw_char(renderer, &mut services.host, x, lines_f - SMALLCHAR_H, c);
        }
        // Scrollback rows drawn bottom-up.
        let mut y = lines_f - SMALLCHAR_H * 3.0;
        let mut avail = rows;
        if draw.backscrolled {
            renderer.set_color(Some(COLORS[1]));
            let mut x = 0usize;
            while x < draw.width {
                draw_char(
                    renderer,
                    &mut services.host,
                    (x + 1) as f32 * SMALLCHAR_W,
                    y,
                    '^',
                );
                x += 4;
            }
            y -= SMALLCHAR_H;
            avail = avail.saturating_sub(1);
        }
        let mut color = 7usize;
        renderer.set_color(Some(COLORS[color]));
        for line in draw.lines.iter().rev().take(avail) {
            if y < -SMALLCHAR_H {
                break;
            }
            color = 7;
            renderer.set_color(Some(COLORS[color]));
            let mut x = SMALLCHAR_W;
            let mut chars = line.text.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '^'
                    && let Some(&next) = chars.peek()
                    && next.is_ascii_alphanumeric()
                {
                    chars.next();
                    color = (next as u8).wrapping_sub(b'0') as usize & 7;
                    renderer.set_color(Some(COLORS[color]));
                    continue;
                }
                draw_char(renderer, &mut services.host, x, y, c);
                x += SMALLCHAR_W;
            }
            y -= SMALLCHAR_H;
        }
        // Con_DrawInput: `]` prompt, visible field window, blinking cursor.
        if draw_input {
            let iy = lines_f - SMALLCHAR_H * 2.0;
            renderer.set_color(Some(COLORS[7]));
            draw_char(renderer, &mut services.host, SMALLCHAR_W, iy, ']');
            let field_cols = ((vid_w / SMALLCHAR_W) as usize).saturating_sub(3);
            let first = draw.field_cursor.saturating_sub(field_cols.saturating_sub(1));
            for (i, c) in draw.field.chars().skip(first).take(field_cols).enumerate() {
                draw_char(
                    renderer,
                    &mut services.host,
                    (2 + i) as f32 * SMALLCHAR_W,
                    iy,
                    c,
                );
            }
            if (now_ms >> 8) & 1 != 0 {
                let cursor_col = 2 + draw.field_cursor.saturating_sub(first);
                draw_char(
                    renderer,
                    &mut services.host,
                    cursor_col as f32 * SMALLCHAR_W,
                    iy,
                    '_',
                );
            }
        }
        renderer.set_color(None);
    }

    /// Execute one command line. Returns false when the
    /// leg must wait for packs/menu (demo/map/connect
    /// queued from the URL before packs land).
    fn exec_command(&mut self, line: &str, now_ms: i32, requests: &mut Vec<HostRequest>) -> bool {
        for raw_part in split_commands(line) {
            let mut part = raw_part.trim().to_owned();
            if part.is_empty() {
                continue;
            }
            // Startup +set/+exec style: plus is the argv
            // separator. Input +forward keeps its plus.
            if part.starts_with('+') {
                let bare = part[1..].trim_start();
                let name = tokenize(bare)
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    "set"
                        | "seta"
                        | "sets"
                        | "setu"
                        | "exec"
                        | "execq"
                        | "demo"
                        | "map"
                        | "devmap"
                        | "spmap"
                        | "connect"
                        | "disconnect"
                        | "wait"
                        | "echo"
                        | "screenshot"
                        | "screenshotjpeg"
                        | "vstr"
                        | "harness_transcript_flush"
                        | "configstrings"
                        | "toggleconsole"
                        | "messagemode"
                        | "messagemode2"
                        | "messagemode3"
                        | "messagemode4"
                        | "bind"
                        | "unbind"
                        | "unbindall"
                        | "bindlist"
                        | "map_restart"
                        | "status"
                        | "addbot"
                ) {
                    part = String::from(bare);
                }
            }
            let toks = tokenize(&part);
            if toks.is_empty() {
                continue;
            }
            let cmd = toks[0].to_ascii_lowercase();
            let arg = toks.get(1).cloned().unwrap_or_default();
            let rest = rest_after(&part, 1);
            match cmd.as_str() {
                "wait" => {
                    let n = arg.parse::<i32>().unwrap_or(1);
                    self.cmd_wait = if n < 0 { 1 } else { n };
                }
                "screenshotjpeg" | "screenshot" => {
                    client_services::<G>(&mut self.client_host).queue_screenshot(&arg);
                    Self::log_req(
                        requests,
                        alloc::format!(
                            "raw exec: screenshot {arg} queued scene_frame {}",
                            self.harness_scene.as_ref().map(|(_, f)| *f).unwrap_or(-1)
                        ),
                    );
                }
                "echo" => {
                    let text = if rest.starts_with('"') && rest.ends_with('"') && rest.len() >= 2 {
                        String::from(&rest[1..rest.len() - 1])
                    } else {
                        rest.clone()
                    };
                    self.console_print(&alloc::format!("{text}\n"));
                    Self::log_req(requests, text);
                }
                "set" | "seta" | "sets" | "setu" => {
                    if toks.len() < 2 {
                        continue;
                    }
                    let name = toks[1].clone();
                    let mut value = rest_after(&part, 2);
                    if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
                        value = String::from(&value[1..value.len() - 1]);
                    }
                    self.record_cvar(&name, &value);
                    if name == "timedemo" {
                        self.client_host.state.core.settings.timedemo = value != "0";
                    }
                    if instrument::Instruments::ON
                        && name == "harness_seed"
                        && let Ok(seed) = value.parse::<u32>()
                        && seed != 0
                        && self.harness_seed == 0
                    {
                        // Fallback for a seed that was not in
                        // the startup batch scan_startup_cvars
                        // saw. A later change does not reseed:
                        // C reads harness_seed once in
                        // Com_Init, before startup commands.
                        self.harness_seed = seed;
                        let host = &mut client_services::<G>(&mut self.client_host).host;
                        host.seed_rng(seed);
                        for _ in 0..(4 + 2048) {
                            let _ = host.rand_next();
                        }
                    }
                    if name == "fixedtime" {
                        self.fixedtime_ms = value.parse().unwrap_or(0);
                    }
                    if instrument::Instruments::ON && name == "harness_scene" {
                        self.harness_scene = if value.is_empty() {
                            None
                        } else {
                            Some((value.clone(), 0))
                        };
                    }
                    if name == "r_customwidth" {
                        self.render_config.vid_width = value.parse().unwrap_or(640);
                    }
                    if name == "r_customheight" {
                        self.render_config.vid_height = value.parse().unwrap_or(480);
                    }
                    let flag = value != "0";
                    match name.as_str() {
                        "r_normalMapping" => self.render_config.normal_mapping = flag,
                        "r_specularMapping" => self.render_config.specular_mapping = flag,
                        "r_deluxeMapping" => self.render_config.deluxe_mapping = flag,
                        "r_picmip" => self.render_config.picmip = value.parse().unwrap_or(1),
                        "r_shadows" => self.render_config.shadows = value.parse().unwrap_or(0),
                        "r_gamma" => self.render_config.gamma = value.parse().unwrap_or(1.0),
                        "r_intensity" => {
                            self.render_config.intensity = value.parse().unwrap_or(1.0)
                        }
                        "r_overBrightBits" => {
                            self.render_config.overbright_bits = value.parse().unwrap_or(1)
                        }
                        "r_mapOverBrightBits" => {
                            self.render_config.map_overbright_bits = value.parse().unwrap_or(2)
                        }
                        "r_vertexLight" => self.render_config.vertex_light = flag,
                        "r_fastsky" => self.render_config.fastsky = flag,
                        _ => {}
                    }
                    {
                        let config = self.render_config.clone();
                        let services = client_services::<G>(&mut self.client_host);
                        if let Some(renderer) = services.renderer.as_mut() {
                            renderer.sync_runtime_config(config, &mut services.host);
                        }
                    }
                    {
                        let services = client_services::<G>(&mut self.client_host);
                        let _ = services.cvars.set_safe(
                            name.as_bytes(),
                            Some(value.as_bytes()),
                            &mut services.out,
                        );
                        services.out.take();
                        if cmd == "seta"
                            && let Some(handle) = services.cvars.find(name.as_bytes())
                        {
                            services.cvars.add_flag(handle, runtime::flag::ARCHIVE);
                        }
                    }
                    {
                        let console = self.server_host.console_mut();
                        let _ = console.cvars.set_safe(
                            name.as_bytes(),
                            Some(value.as_bytes()),
                            &mut console.out,
                        );
                        console.out.take();
                    }
                    Self::log_req(requests, alloc::format!("raw exec: set {name} {value}"));
                }
                "exec" | "execq" => {
                    match client_services::<G>(&mut self.client_host)
                        .host
                        .read_named(&arg)
                        .or_else(|| {
                            client_services::<G>(&mut self.client_host)
                                .host
                                .read_named(&alloc::format!("{arg}.cfg"))
                        }) {
                        Some(bytes) => {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            // exec inserts ahead of remaining
                            // script in C; our pending queue is
                            // appended by settle_commands deferral
                            // order, and cfg lines must run before
                            // later startup lines. Prepend.
                            let mut lines = split_commands(&text);
                            lines.append(&mut self.pending_commands);
                            self.pending_commands = lines;
                            Self::log_req(requests, alloc::format!("raw exec: exec {arg} queued"));
                        }
                        None if !self.ui_menu_active => return false,
                        None => Self::log_req(
                            requests,
                            alloc::format!("raw exec: exec {arg} not found"),
                        ),
                    }
                }
                "vstr" => {
                    let value = self
                        .settings
                        .get(&arg)
                        .map(String::from)
                        .or_else(|| {
                            let v = client_services::<G>(&mut self.client_host)
                                .cvars
                                .string(arg.as_bytes());
                            if v.is_empty() {
                                None
                            } else {
                                Some(String::from_utf8_lossy(v).into_owned())
                            }
                        })
                        .or_else(|| {
                            let v = self.server_host.console().cvars.string(arg.as_bytes());
                            if v.is_empty() {
                                None
                            } else {
                                Some(String::from_utf8_lossy(v).into_owned())
                            }
                        })
                        .unwrap_or_default();
                    if !value.is_empty() {
                        let mut lines = split_commands(&value);
                        lines.append(&mut self.pending_commands);
                        self.pending_commands = lines;
                    }
                }
                "harness_transcript_flush" if instrument::Instruments::ON => {
                    self.instruments.borrow_mut().flush_transcript();
                    self.drain_harness(requests);
                }
                // Key bindings (cl_keys.c Key_Bind_f and friends)
                // are the client's own, never the server's.
                "bind" => {
                    let text = match toks.get(1).map(|name| key_for_name(name.as_bytes())) {
                        None => String::from("bind <key> [command] : attach a command to a key"),
                        Some(None) => alloc::format!("\"{arg}\" isn't a valid key"),
                        Some(Some(key)) if toks.len() > 2 => {
                            self.client_host
                                .set_binding(key, toks[2..].join(" ").as_bytes());
                            continue;
                        }
                        Some(Some(key)) => {
                            let name = String::from_utf8_lossy(&keynum_to_string(key)).into_owned();
                            match self.client_host.binding(key) {
                                b"" => alloc::format!("\"{name}\" is not bound"),
                                bound => alloc::format!(
                                    "\"{name}\" = \"{}\"",
                                    String::from_utf8_lossy(bound)
                                ),
                            }
                        }
                    };
                    self.console_reply(&text, requests);
                }
                "unbind" => {
                    let text = match key_for_name(arg.as_bytes()) {
                        _ if toks.len() != 2 => {
                            String::from("unbind <key> : remove commands from a key")
                        }
                        None => alloc::format!("\"{arg}\" isn't a valid key"),
                        Some(key) => {
                            self.client_host.set_binding(key, b"");
                            continue;
                        }
                    };
                    self.console_reply(&text, requests);
                }
                "unbindall" => self.client_host.unbind_all(),
                "bindlist" => {
                    let list = self.client_host.bind_list();
                    for line in String::from_utf8_lossy(&list).lines() {
                        self.console_reply(line, requests);
                    }
                }
                mode @ ("messagemode" | "messagemode2" | "messagemode3" | "messagemode4") => {
                    if let Err(fault) = self.message_mode(mode, now_ms, requests) {
                        Self::log_req(requests, alloc::format!("{mode}: {fault:?}"));
                    }
                }
                "toggleconsole" => {
                    self.toggle_console(now_ms as u32, requests);
                }
                "record" => {
                    let paks = self.pak_facts();
                    let name = (!arg.is_empty()).then_some(arg.as_bytes());
                    let step = self.client_host.start_record(name, &paks);
                    self.settle_host_step(step, requests);
                }
                "stoprecord" => {
                    let step = self.client_host.stop_record();
                    self.settle_host_step(step, requests);
                }
                "configstrings" => {
                    if self.client_host.state.core.state != runtime::client::SessionState::Active {
                        Self::log_req(requests, String::from("Not connected to a server."));
                    } else {
                        for i in 0..1024 {
                            if let Some(cs) = self.client_host.state.core.configstrings.get(i)
                                && !cs.is_empty()
                            {
                                Self::log_req(
                                    requests,
                                    alloc::format!("{i:4}: {}", String::from_utf8_lossy(cs)),
                                );
                            }
                        }
                    }
                }
                "demo" => {
                    if !self.ui_menu_active
                        && client_services::<G>(&mut self.client_host)
                            .host
                            .read_named(&alloc::format!("demos/{arg}.dm_68"))
                            .is_none()
                        && client_services::<G>(&mut self.client_host)
                            .host
                            .read_named(&alloc::format!("demos/{arg}"))
                            .is_none()
                    {
                        return false;
                    }
                    let bytes = ["dm_71", "dm_68", "dm_67", "dm_66"]
                        .iter()
                        .find_map(|ext| {
                            client_services::<G>(&mut self.client_host)
                                .host
                                .read_named(&alloc::format!("demos/{arg}.{ext}"))
                        })
                        .or_else(|| {
                            client_services::<G>(&mut self.client_host)
                                .host
                                .read_named(&alloc::format!("demos/{arg}"))
                        });
                    match bytes {
                        Some(bytes) => {
                            if !self.client_host.state.core.lifecycle.running {
                                let e = self.client_host.state.core.client_init();
                                self.settle_effects(e, requests);
                            }
                            let e = self.client_host.state.core.start_demo_playback(
                                arg.as_bytes(),
                                true,
                                71,
                            );
                            self.settle_effects(e, requests);
                            Self::log_req(
                                requests,
                                alloc::format!(
                                    "raw exec: demo {arg} playing {} bytes",
                                    bytes.len()
                                ),
                            );
                            self.demo_feed = Some((bytes, 0));
                            self.demo_frames = 0;
                            self.snapshot_reseeded = false;
                            self.demo_first_snapshot = false;
                        }
                        None => Self::log_req(
                            requests,
                            alloc::format!("raw exec: demo {arg} not found"),
                        ),
                    }
                }
                "disconnect" => {
                    // ERR_DISCONNECT also runs SV_Shutdown, so
                    // leaving a local game ends its server.
                    if self.server_running {
                        let facts = self.lifecycle_facts(now_ms, false);
                        let outcome = self.server_host.shutdown(b"Server disconnected\n", &facts);
                        if let Err(e) = self.settle_lifecycle(outcome, requests) {
                            Self::log_req(requests, alloc::format!("ERROR: {e}"));
                        }
                        self.server_running = false;
                    }
                    let in_session = self.client_host.state.core.state
                        != runtime::client::SessionState::Disconnected;
                    self.demo_feed = None;
                    self.loopback_connected = false;
                    self.snapshot_reseeded = false;
                    let step = self.client_host.disconnect(b"");
                    self.settle_effects_performed(step.effects, requests, true, false);
                    Self::log_req(requests, String::from("raw exec: disconnected"));
                    // CL_Disconnect closes the session's menus
                    // (Leave Arena leaves its own open), then
                    // SCR_DrawScreenField shows the main one,
                    // as it does whenever no menu is up.
                    let menu_up = self.client_host.state.core.input.catcher & KEYCATCH_UI != 0;
                    if self.ui_menu_active && (in_session || !menu_up) {
                        // UIMENU_NONE is 0, UIMENU_MAIN 1
                        // (ui_public.h).
                        self.set_active_menu(Menu::None);
                        self.set_active_menu(Menu::Main);
                    }
                }
                "connect" => {
                    if !self.ui_menu_active {
                        return false;
                    }
                    if arg == "localhost" || arg == "127.0.0.1" || arg.is_empty() {
                        let facts = runtime::transport::EndpointFacts {
                            id: runtime::transport::EndpointId(1),
                            display: b"localhost".to_vec(),
                            locality: runtime::transport::Locality::Local,
                            ip: None,
                        };
                        if !self.client_host.state.core.lifecycle.running {
                            let e = self.client_host.state.core.client_init();
                            self.settle_effects(e, requests);
                        }
                        self.seed_userinfo(now_ms, requests);
                        self.client_host.state.transport.set_endpoint(facts.clone());
                        self.snapshot_reseeded = false;
                        let step = self.client_host.connect_to(facts, now_ms);
                        self.settle_effects_performed(step.effects, requests, true, false);
                        self.loopback_connected = true;
                        Self::log_req(
                            requests,
                            String::from(
                                "raw exec: connect localhost loopback datagram exchange settled",
                            ),
                        );
                    } else {
                        let step = self.client_host.connect_failed();
                        self.settle_effects_performed(step.effects, requests, true, false);
                        Self::log_req(
                            requests,
                            alloc::format!(
                                "raw exec: connect {arg} unresolved in raw page (transport endpoint leg pending)"
                            ),
                        );
                    }
                }
                "map" | "devmap" | "spmap" | "spdevmap" => {
                    if !self.ui_menu_active || self.packs_pending() {
                        return false;
                    }
                    let bsp = client_services::<G>(&mut self.client_host)
                        .host
                        .read_named(&alloc::format!("maps/{arg}.bsp"));
                    match bsp {
                        Some(bytes) => match self.spawn_server(&cmd, &arg, now_ms, requests) {
                            Ok(()) => {
                                // cgame reads it as it starts,
                                // which may be in this step.
                                self.settle_local_server();
                                // SV_SpawnServer clears the pause
                                // the menu it was started from set.
                                let mut out = runtime::Output::default();
                                client_services::<G>(&mut self.client_host).cvars.set(
                                    b"cl_paused",
                                    Some(b"0"),
                                    true,
                                    &mut out,
                                );
                                self.reopen_renderer(requests, false);
                                let _ = client_services::<G>(&mut self.client_host)
                                    .load_collision(&bytes);
                                let world = client_services::<G>(&mut self.client_host)
                                    .load_world(&alloc::format!("maps/{arg}.bsp"));
                                Self::log_req(
                                    requests,
                                    alloc::format!(
                                        "raw exec: map {arg} world {}",
                                        if world.is_ok() {
                                            "loaded"
                                        } else {
                                            "load failed"
                                        }
                                    ),
                                );
                                Self::log_req(
                                    requests,
                                    alloc::format!(
                                        "raw exec: map {arg} loaded ({} bsp bytes, server spawned)",
                                        bytes.len()
                                    ),
                                );
                                if self.loopback_connected {
                                    self.snapshot_reseeded = false;
                                    Self::log_req(
                                        requests,
                                        alloc::format!("raw exec: map {arg} seat stays connected"),
                                    );
                                } else {
                                    let _ =
                                        self.exec_command("connect localhost", now_ms, requests);
                                }
                            }
                            Err(reason) => Self::log_req(
                                requests,
                                alloc::format!("raw exec: map {arg} spawn failed {reason}"),
                            ),
                        },
                        None => Self::log_req(
                            requests,
                            alloc::format!("raw exec: map {arg} bsp not found"),
                        ),
                    }
                }
                _ => {
                    if !self.route_command(&part, &toks, now_ms, requests) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn route_command(
        &mut self,
        part: &str,
        toks: &[String],
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
    ) -> bool {
        let cmd = toks[0].to_ascii_lowercase();
        // Operator commands, non-dedicated set. say/tell
        // are client reliable here, not operator.
        if !matches!(cmd.as_str(), "say" | "tell" | "sayto")
            && let Some(op) = runtime::engine::server::OPERATOR_COMMANDS
                .iter()
                .position(|n| *n == cmd.as_bytes())
        {
            if !self.server_initialized {
                // SV_Init registers operators at Com_Init;
                // initialize on first operator use.
                self.sync_server_files();
                self.server_initialized = true;
                let facts = self.lifecycle_facts(now_ms, false);
                let outcome = self.server_host.init(&facts);
                if let Err(e) = self.settle_lifecycle(outcome, requests) {
                    Self::log_req(requests, alloc::format!("ERROR: {e}"));
                    return true;
                }
                self.sync_server_cvars();
            }
            self.server_host
                .console_mut()
                .tokens
                .split(part.as_bytes(), false);
            let ext = runtime::engine::server::OperatorExternal {
                same_frame: false,
                changed: false,
                authorize: runtime::engine::server::AuthorizeAddress::Bad,
            };
            match self.server_host.operator_entry(op, &ext) {
                Ok(done) => {
                    for line in done.console {
                        let text = String::from_utf8_lossy(&line.text).into_owned();
                        self.log_server_line(&text, requests);
                    }
                    match done.step {
                        ServerStep::Done => {}
                        ServerStep::Request(EngineRequest::MapRestart { delay }) => {
                            let facts = self.lifecycle_facts(now_ms, false);
                            let outcome = self.server_host.map_restart(delay, &facts);
                            self.snapshot_reseeded = false;
                            if let Err(e) = self.settle_lifecycle(outcome, requests) {
                                Self::log_req(requests, alloc::format!("ERROR: {e}"));
                            }
                        }
                        ServerStep::Request(EngineRequest::Spawn { map, .. }) => {
                            let name = String::from_utf8_lossy(&map).into_owned();
                            let _ =
                                self.exec_command(&alloc::format!("map {name}"), now_ms, requests);
                        }
                        ServerStep::Request(EngineRequest::Shutdown(_)) => {
                            self.server_running = false;
                            self.loopback_connected = false;
                        }
                        ServerStep::Request(EngineRequest::RunCommand { command, .. }) => {
                            self.queue_command(&String::from_utf8_lossy(&command));
                        }
                        ServerStep::Request(other) => {
                            Self::log_req(
                                requests,
                                alloc::format!("raw server: operator request {other:?}"),
                            );
                        }
                    }
                }
                Err(fault) => {
                    Self::log_req(requests, alloc::format!("ERROR: operator fault {fault:?}"))
                }
            }
            return true;
        }
        // Input buttons; the rest (+scores, +zoom) are cgame's.
        if cmd.starts_with('+') || cmd.starts_with('-') {
            let bare = &cmd[1..];
            if bare == "scores" || self.client_host.state.core.is_cgame_command(cmd.as_bytes()) {
                let argv: Vec<Vec<u8>> = toks.iter().map(|t| t.clone().into_bytes()).collect();
                match self.client_host.session_console_command(argv) {
                    Ok((_, step)) => self.settle_host_step(step, requests),
                    Err(f) => {
                        Self::log_req(requests, alloc::format!("raw cgame command fault {f:?}"))
                    }
                }
                return true;
            }
            let e = self
                .client_host
                .state
                .core
                .input_command(cmd.as_bytes(), None, now_ms as u32);
            self.settle_effects(e, requests);
            return true;
        }
        if cmd == "centerview" {
            let e = self
                .client_host
                .state
                .core
                .input_command(cmd.as_bytes(), None, now_ms as u32);
            self.settle_effects(e, requests);
            return true;
        }
        // Cgame registered commands.
        if self.client_host.state.core.is_cgame_command(cmd.as_bytes()) {
            let argv: Vec<Vec<u8>> = toks.iter().map(|t| t.clone().into_bytes()).collect();
            match self.client_host.session_console_command(argv) {
                Ok((claimed, step)) => {
                    self.settle_host_step(step, requests);
                    if claimed {
                        return true;
                    }
                }
                Err(f) => Self::log_req(requests, alloc::format!("raw cgame command fault {f:?}")),
            }
        }
        // Server game commands (addbot and friends).
        if self.server_running {
            self.sync_server_files();
            composition_engine(&mut self.server_host).clock_ms = now_ms;
            match self.server_host.game_command(part.as_bytes()) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(f) => {
                    Self::log_req(requests, alloc::format!("ERROR: game command fault {f:?}"))
                }
            }
        }
        // UI console command.
        if self.ui_menu_active {
            // UI argv traps read current console tokens in
            // C; runtime UI dispatch reads core argv.
            let argv: Vec<Vec<u8>> = toks.iter().map(|t| t.clone().into_bytes()).collect();
            self.stage_ui_loader();
            match self.client_host.shell_console_command(argv) {
                Ok((true, step)) => {
                    self.settle_shell_step(step, requests);
                    return true;
                }
                Ok((false, step)) => self.settle_shell_step(step, requests),
                Err(fault) => {
                    let text = match fault {
                        Fault::Drop(text) | Fault::Fatal(text) => text,
                    };
                    Self::log_req(
                        requests,
                        alloc::format!(
                            "ERROR: {}",
                            text.replace("DivideByZero", "division by zero")
                        ),
                    );
                    return true;
                }
            }
        } else if matches!(cmd.as_str(), "fv" | "f1" | "f2" | "f3" | "f4" | "f5" | "fr") {
            return false;
        }
        // Forward to server as reliable client command.
        let connected = matches!(
            self.client_host.state.core.state,
            runtime::client::SessionState::Connected
                | runtime::client::SessionState::Loading
                | runtime::client::SessionState::Primed
                | runtime::client::SessionState::Active
        );
        if connected && !self.client_host.state.core.demo_playing {
            let text = if toks.len() > 1 { part } else { &toks[0] };
            let e = self
                .client_host
                .state
                .core
                .add_reliable_command(text.as_bytes(), false);
            self.settle_effects(e, requests);
        } else {
            Self::log_req(requests, alloc::format!("Unknown command \"{}\"", toks[0]));
        }
        true
    }

    fn settle_commands_pass(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        // One Cbuf_Execute pass (cmd.c): a pass that sees
        // cmd_wait above zero decrements it and stops, and
        // the pass that executes a wait command decrements
        // once more at the loop top before stopping.
        // Com_Frame runs this twice, before SV_Frame and
        // before CL_Frame (common.c); composition splits
        // the passes around the loopback server frame so
        // addbot, team, and input commands land on the
        // same tick as the product.
        if self.cmd_wait > 0 {
            self.cmd_wait -= 1;
            return;
        }
        self.command_pack_deferred = false;
        // The pass drains the live queue, as Cbuf_Execute
        // drains the live buffer: text an exec or vstr
        // inserts at the front, and text a command appends
        // at the back, runs in this same pass. Taking a
        // snapshot of the queue first deferred inserted
        // text to the next pass, which put ExitLevel's
        // `vstr nextmap` spawn a frame late: the gamestate
        // then missed the client packet that triggers it
        // before the next server frame, and local movement
        // after the map change ran a frame ahead of the
        // reference.
        while !self.pending_commands.is_empty() {
            let line = self.pending_commands.remove(0);
            if !self.exec_command(&line, now_ms, requests) {
                self.command_pack_deferred = true;
                self.pending_commands.insert(0, line);
                break;
            }
            if self.cmd_wait > 0 {
                self.cmd_wait -= 1;
                break;
            }
        }
    }

    /// Settle client-host raising requests: LoadMap loads
    /// BSP into collision and inits the cgame guest (the
    /// CL_InitCGame leg), RunCommand queues, local server
    /// and restarts log as named remainders.
    fn settle_host_step(&mut self, step: HostStep, requests: &mut Vec<HostRequest>) {
        // C CL_DownloadsComplete order: effects before
        // LoadLevel, CL_InitCGame with fresh cp and three
        // writes, then sends the gamestate step carried
        // after LoadLevel. Settling all effects first
        // queued those writes before cp.
        let mut effects = step.effects;
        let load_at = effects
            .effects
            .iter()
            .position(|e| matches!(e, Effect::LoadLevel { .. }));
        let (load_maps, after_load_effects) = match load_at {
            Some(at) => {
                let after = effects.effects.split_off(at + 1);
                let mapname = match &effects.effects[at] {
                    Effect::LoadLevel { mapname, .. } => mapname.clone(),
                    _ => unreachable!(),
                };
                (alloc::vec![mapname], after)
            }
            None => (Vec::new(), Vec::new()),
        };
        self.settle_effects_performed(effects, requests, true, false);
        for mapname in load_maps {
            let map = String::from_utf8_lossy(&mapname).into_owned();
            if let Some(bytes) = client_services::<G>(&mut self.client_host)
                .host
                .read_named(&alloc::format!("maps/{map}.bsp"))
            {
                let _ = client_services::<G>(&mut self.client_host).load_collision(&bytes);
            }
            match self.init_cgame_requests(requests) {
                Ok(_) => Self::log_req(
                    requests,
                    alloc::format!("raw: map {map} loaded, cgame guest initialized"),
                ),
                Err(f) => Self::log_req(requests, alloc::format!("raw: cgame init failed {f:?}")),
            }
        }
        if !after_load_effects.is_empty() {
            self.settle_effects_performed(
                Effects {
                    effects: after_load_effects,
                    step: None,
                },
                requests,
                true,
                true,
            );
        }
        for request in step.requests {
            match request {
                ClientRequest::LoadMap { mapname } => {
                    let map = String::from_utf8_lossy(&mapname).into_owned();
                    if let Some(bytes) = client_services::<G>(&mut self.client_host)
                        .host
                        .read_named(&alloc::format!("maps/{map}.bsp"))
                    {
                        let _ = client_services::<G>(&mut self.client_host).load_collision(&bytes);
                    }
                    match self.init_cgame_requests(requests) {
                        Ok(_) => Self::log_req(
                            requests,
                            alloc::format!("raw: map {map} loaded, cgame guest initialized"),
                        ),
                        Err(f) => {
                            Self::log_req(requests, alloc::format!("raw: cgame init failed {f:?}"))
                        }
                    }
                }
                ClientRequest::RunCommand { command, .. } => {
                    self.queue_command(&String::from_utf8_lossy(&command));
                }
                ClientRequest::DropToMenu { reason } => {
                    Self::log_req(
                        requests,
                        alloc::format!("raw: drop to menu {}", String::from_utf8_lossy(&reason)),
                    );
                    self.demo_feed = None;
                }
                ClientRequest::RestartRenderer => {
                    self.reopen_renderer(requests, true);
                }
                ClientRequest::RestartSound => {
                    client_services::<G>(&mut self.client_host)
                        .mixer
                        .flush_playback();
                    client_services::<G>(&mut self.client_host)
                        .mixer
                        .enable_session();
                }
                ClientRequest::LocalServer { start, mapname } => {
                    if start {
                        let map = String::from_utf8_lossy(&mapname).into_owned();
                        self.queue_command(&alloc::format!("map {map}"));
                    } else {
                        self.server_running = false;
                        self.loopback_connected = false;
                        Self::log_req(requests, String::from("raw: local server stopped"));
                    }
                }
            }
        }
    }

    /// Userinfo the binder console supplies in the
    /// product (Cvar_InfoString over USERINFO cvars):
    /// name, rate, snaps, and cl_guid as the MD5 of the
    /// qkey file. The raw page generates and persists a
    /// qkey through storage on first connect, as
    /// CL_GenerateQKey does on a fresh home; without a
    /// GUID the game rejects the seat.
    fn seed_userinfo(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        if !self.client_host.state.core.settings.userinfo.is_empty() {
            return;
        }
        let qkey = match client_services::<G>(&mut self.client_host)
            .host
            .read_named("qkey")
        {
            Some(bytes) if bytes.len() == 2048 => bytes,
            _ => {
                // QKey bytes come off the host stream:
                // Com_Init already modeled the fresh-home
                // qkey draws before the first renderer
                // open, and drawing 2048 more here would
                // shift the renderer noise stream.
                let mut state = (now_ms as u32 as u64) ^ 0x9e37_79b9_7f4a_7c15;
                let bytes: Vec<u8> = (0..2048)
                    .map(|_| {
                        state = state
                            .wrapping_mul(6_364_136_223_846_793_005)
                            .wrapping_add(1);
                        (state >> 33) as u8
                    })
                    .collect();
                client_services::<G>(&mut self.client_host)
                    .host
                    .files
                    .insert(String::from("qkey"), bytes.clone());
                let write = self.storage_request(StorageRequest {
                    id: 0,
                    kind: StorageKind::Write,
                    class: StorageClass::UserState,
                    durability: StorageDurability::Flush,
                    path: String::from("qkey"),
                    bytes: bytes.clone(),
                    expected_checksum: None,
                });
                requests.push(write);
                bytes
            }
        };
        let guid = runtime::vfs::md5_hex(qkey.iter().copied());
        let guid = String::from_utf8_lossy(&guid).into_owned();
        let mut info = Vec::new();
        let guid = ("cl_guid", guid.as_ref());
        for (key, default) in core::iter::once(guid).chain(USERINFO_DEFAULTS) {
            let value = if key == "cl_guid" {
                default
            } else {
                self.settings.get(key).unwrap_or(default)
            };
            if value.is_empty() {
                continue;
            }
            info.push(b'\\');
            info.extend_from_slice(key.as_bytes());
            info.push(b'\\');
            info.extend_from_slice(value.as_bytes());
        }
        self.client_host.state.core.settings.userinfo = info;
    }

    /// What the client and cgame know of a server of their own
    /// (com_sv_running): the client stops its clock for its
    /// pause, and cgame draws no network lag graph.
    fn settle_local_server(&mut self) {
        let local = self.server_running;
        self.client_host.state.core.settings.local_server = local;
        let mut out = runtime::Output::default();
        client_services::<G>(&mut self.client_host).cvars.set(
            b"sv_running",
            Some(if local { b"1" } else { b"0" }),
            true,
            &mut out,
        );
    }

    /// SV_CheckPaused's client half: the menu asks for a pause
    /// (cl_paused), the server grants it to a lone player
    /// (sv_paused), and only then does the client stop its own
    /// clock and commands.
    fn settle_pause(&mut self) {
        let paused = self.server_running
            && client_services::<G>(&mut self.client_host)
                .cvars
                .integer(b"cl_paused")
                != 0
            && self.server_host.console_mut().cvars.integer(b"sv_paused") != 0;
        self.client_host.state.core.input.paused = paused;
        self.client_host.state.core.settings.paused = paused;
    }

    /// Puts an open menu's cursor under an unlocked pointer.
    /// UI_MouseEvent takes only deltas, so the cursor goes into
    /// its top-left clamp first. OpenArena, unlike ioquake3's
    /// q3_ui, clamps at minus the side bar of a wide screen in
    /// pixels, not menu units; a UI with the other clamp would
    /// sit off to the side on such a screen.
    fn point_menu_at(&mut self, x: i32, y: i32) {
        if !self.ui_menu_active || self.client_host.state.core.input.catcher & KEYCATCH_UI == 0 {
            return;
        }
        let width = self.render_config.vid_width as f32;
        let height = self.render_config.vid_height as f32;
        let y_scale = height / 480.0;
        let bar = (0.5 * (width - height * 640.0 / 480.0)).max(0.0);
        let x_scale = if bar > 0.0 { y_scale } else { width / 640.0 };
        // Menu place from the clamp, which is `bar` left of 0.
        let right = (x as f32 - bar) / x_scale + bar;
        self.pointer_event(-10000, -10000);
        self.pointer_event((right + 0.5) as i32, (y as f32 / y_scale + 0.5) as i32);
    }

    /// Key_SetCatcher: the UI traps read the console's copy of
    /// the catcher and the client core judges input by its own,
    /// so both are written.
    fn set_catcher(&mut self, catcher: i32, time_ms: u32, requests: &mut Vec<HostRequest>) {
        self.client_host.state.console.set_catcher(catcher);
        let effects = self
            .client_host
            .state
            .core
            .set_key_catcher(catcher, time_ms);
        self.settle_effects(effects, requests);
    }

    /// Con_MessageMode*_f (cl_console.c): open or close the
    /// chat field, for all, the team, or one client.
    fn message_mode(
        &mut self,
        mode: &str,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
    ) -> Result<(), Fault> {
        let asked = match mode {
            "messagemode3" => Some(self.client_host.query(ClientQuery::CrosshairPlayer)?),
            "messagemode4" => Some(self.client_host.query(ClientQuery::LastAttacker)?),
            _ => None,
        };
        let target = match asked {
            Some((client, step)) => {
                self.settle_host_step(step, requests);
                client
            }
            None => None,
        };
        let catcher = self.client_host.state.core.input.catcher;
        self.client_host.state.console.set_catcher(catcher);
        self.client_host
            .state
            .console
            .toggle_chat(mode == "messagemode2", target);
        let catcher = self.client_host.state.console.catcher();
        self.set_catcher(catcher, now_ms as u32, requests);
        Ok(())
    }

    /// Message_Key (cl_keys.c): a key or a typed character for
    /// the open chat field. Enter sends the line to the server.
    fn chat_input(&mut self, input: ChatInput, time_ms: u32, requests: &mut Vec<HostRequest>) {
        use runtime::console_ui::{ConsoleEffect, ConsoleFacts};
        let facts = ConsoleFacts {
            active: self.client_host.state.core.state == runtime::client::SessionState::Active,
            ..ConsoleFacts::default()
        };
        let catcher = self.client_host.state.core.input.catcher;
        let console = &mut self.client_host.state.console;
        console.set_catcher(catcher);
        let effects = match input {
            ChatInput::Key(key) => console.key_facts(key, None, true, &facts),
            ChatInput::Char(ch) => console.char_event(ch, &facts),
        };
        let after = console.catcher();
        for effect in effects {
            if let ConsoleEffect::Chat { team, target, text } = effect {
                let line = match target {
                    Some(client) => alloc::format!("tell {client} \"{text}\""),
                    None if team => alloc::format!("say_team \"{text}\""),
                    None => alloc::format!("say \"{text}\""),
                };
                let sent = self
                    .client_host
                    .state
                    .core
                    .add_reliable_command(line.as_bytes(), false);
                self.settle_effects(sent, requests);
            }
        }
        if after != catcher {
            self.set_catcher(after, time_ms, requests);
        }
    }

    /// Escape is the engine's own key (CL_KeyDownEvent): it
    /// closes the chat field or cgame's event handling, opens
    /// the in-game menu, or leaves a session that is not yet
    /// playable. With a menu up it is the menu's.
    fn escape_key(&mut self, time_ms: u32, requests: &mut Vec<HostRequest>) {
        const K_ESCAPE: i32 = 27;
        let catcher = self.client_host.state.core.input.catcher;
        if catcher & KEYCATCH_MESSAGE != 0 {
            self.chat_input(ChatInput::Key(K_ESCAPE), time_ms, requests);
        } else if catcher & KEYCATCH_CGAME != 0 {
            self.set_catcher(catcher & !KEYCATCH_CGAME, time_ms, requests);
            match self
                .client_host
                .query(ClientQuery::EventHandling { kind: 0 })
            {
                Ok((_, step)) => self.settle_host_step(step, requests),
                Err(fault) => Self::log_req(requests, alloc::format!("cgame: {fault:?}")),
            }
        } else if self.ui_menu_active {
            self.escape_with_ui(catcher);
        }
    }

    /// The legs of Escape that need the UI guest.
    fn escape_with_ui(&mut self, catcher: i32) {
        use runtime::client::SessionState;
        const K_ESCAPE: i32 = 27;
        if catcher & KEYCATCH_UI != 0 {
            self.shell_key_event(K_ESCAPE, true);
        } else if self.client_host.state.core.state == SessionState::Active
            && self.demo_feed.is_none()
        {
            self.set_active_menu(Menu::InGame);
        } else if self.client_host.state.core.state != SessionState::Disconnected {
            self.queue_command("disconnect");
        }
    }

    /// Con_ToggleConsole_f (cl_console.c:73-89): syncs
    /// `state.console` and `core.input.catcher` together.
    fn toggle_console(&mut self, time_ms: u32, requests: &mut Vec<HostRequest>) {
        let catcher = self.client_host.state.core.input.catcher;
        let disconnected =
            self.client_host.state.core.state == runtime::client::SessionState::Disconnected;
        self.client_host.state.console.set_catcher(catcher);
        let effect = self.client_host.state.console.toggle_console(disconnected);
        if let runtime::console_ui::ConsoleEffect::CatcherChanged(after) = effect {
            self.set_catcher(after, time_ms, requests);
        }
    }

    /// Console_Key / CL_CharEvent (cl_keys.c): route a key
    /// or typed character to the drop-down console field.
    fn console_input(
        &mut self,
        input: ChatInput,
        down: bool,
        time_ms: u32,
        requests: &mut Vec<HostRequest>,
    ) {
        use runtime::console_ui::{ConsoleEffect, ConsoleFacts};
        const K_CTRL: i32 = 137;
        const K_SHIFT: i32 = 138;
        let keys = &self.client_host.state.core.input.keys_down;
        let facts = ConsoleFacts {
            ctrl: keys[K_CTRL as usize],
            shift: keys[K_SHIFT as usize],
            active: self.client_host.state.core.state == runtime::client::SessionState::Active,
            disconnected: self.client_host.state.core.state
                == runtime::client::SessionState::Disconnected,
            now_ms: time_ms as i32,
            clipboard: None,
        };
        let catcher = self.client_host.state.core.input.catcher;
        let console = &mut self.client_host.state.console;
        console.set_catcher(catcher);
        let effects = match input {
            ChatInput::Key(key) => console.key_facts(key, None, down, &facts),
            ChatInput::Char(ch) => console.char_event(ch, &facts),
        };
        let after = console.catcher();
        let mut echo_lines = Vec::new();
        let mut exec_lines = Vec::new();
        for effect in effects {
            match effect {
                ConsoleEffect::Echo(text) => echo_lines.push(text),
                ConsoleEffect::Execute(cmd) => exec_lines.push(cmd),
                ConsoleEffect::CatcherChanged(_)
                | ConsoleEffect::Chat { .. }
                | ConsoleEffect::None => {}
            }
        }
        for text in echo_lines {
            self.console_print(&text);
            Self::log_req(requests, text);
        }
        for cmd in exec_lines {
            self.queue_command(&cmd);
        }
        if after != catcher {
            self.set_catcher(after, time_ms, requests);
        }
    }

    /// One key transition (keyboard key, mouse button or wheel
    /// notch: all are keys in cl_keys.c). As in CL_KeyDownEvent
    /// and CL_KeyUpEvent the client core judges bindings first,
    /// under the catcher the key arrived with, so a click that
    /// closes the menu does not also fire. The UI guest then
    /// gets the key as UI_KEY_EVENT.
    fn key_transition(
        &mut self,
        key: i32,
        down: bool,
        time_ms: u32,
        requests: &mut Vec<HostRequest>,
    ) {
        const K_ESCAPE: i32 = 27;
        const K_BACKSPACE: i32 = 127;
        const K_SHIFT: i32 = 138;
        const K_CONSOLE: i32 = 371;
        let shift = self.client_host.state.core.input.keys_down[K_SHIFT as usize];
        // The console key is hardcoded (cl_keys.c:1261, 1349):
        // toggle on down, ignore on up, never run bindings or
        // deliver to the UI/chat.
        if key == K_CONSOLE || (shift && key == K_ESCAPE) {
            if down {
                self.toggle_console(time_ms, requests);
            }
            return;
        }
        let catcher = self.client_host.state.core.input.catcher;
        let effects = self.client_host.state.core.key_event(key, down, time_ms);
        self.settle_effects(effects, requests);
        if down && key == K_ESCAPE {
            self.escape_key(time_ms, requests);
        } else if catcher & KEYCATCH_CONSOLE != 0 {
            // Backspace edits through its character, as in C.
            if down && key != K_BACKSPACE {
                self.console_input(ChatInput::Key(key), true, time_ms, requests);
            }
        } else if down && catcher & (KEYCATCH_MESSAGE | KEYCATCH_UI) == KEYCATCH_MESSAGE {
            // Backspace edits through its character, as in C.
            if key != K_BACKSPACE {
                self.chat_input(ChatInput::Key(key), time_ms, requests);
            }
        } else if self.ui_menu_active {
            self.shell_key_event(key, down);
        }
    }

    fn lifecycle_facts(&mut self, now_ms: i32, spawn: bool) -> LifecycleFacts {
        // SV_SpawnServer checksum feed draws two rand()
        // values (sv_init.c:589); they come from the host
        // stream in order, as the map leg drew them before.
        let host = &mut client_services::<G>(&mut self.client_host).host;
        let real_time = if self.instruments.borrow().clock_active() {
            1_700_000_000 + now_ms / 1000
        } else {
            0
        };
        let checksum_rand = if spawn {
            [host.rand_next() as u32, host.rand_next() as u32]
        } else {
            [0, 0]
        };
        LifecycleFacts {
            dedicated: false,
            standalone: false,
            running: self.server_running,
            max_clients: self.settings.parse("sv_maxclients").unwrap_or(8),
            max_clients_modified: false,
            frame_time: now_ms,
            milliseconds: now_ms,
            checksum_rand,
            // sv_pure cvar, product default 1: the scenes
            // harness sets 0, as it does for the product.
            pure: self.settings.flag("sv_pure").unwrap_or(true),
            bot_enable: self.settings.flag("bot_enable").unwrap_or(true),
            killserver: self.settings.parse("sv_killserver").unwrap_or(0),
            error_entered: false,
            trig: |x| {
                (
                    runtime::render::host::sin_f64(x),
                    runtime::render::host::cos_f64(x),
                )
            },
            atan2: runtime::render::host::atan2_f64,
            real_time,
            real_time_fields: qtime_fields(real_time),
            harness_seed: self.harness_seed as i32,
        }
    }

    /// Settle one lifecycle outcome: console lines log,
    /// requests perform here and resume, bounded so a
    /// sequence that never finishes faults loudly.
    fn settle_lifecycle(
        &mut self,
        mut outcome: LifecycleOutcome,
        requests: &mut Vec<HostRequest>,
    ) -> Result<(), String> {
        for _ in 0..64 {
            for line in outcome.console.drain(..) {
                let text = String::from_utf8_lossy(&line).into_owned();
                self.log_server_console(&text, requests);
            }
            match outcome.step {
                ServerStep::Done => return Ok(()),
                ServerStep::Request(EngineRequest::CmLoadMap { map }) => {
                    let name = String::from_utf8_lossy(&map).into_owned();
                    let bytes = client_services::<G>(&mut self.client_host)
                        .host
                        .read_named(&alloc::format!("maps/{name}.bsp"))
                        .ok_or_else(|| alloc::format!("CM_LoadMap: no maps/{name}.bsp"))?;
                    let mut space = runtime::collision::Space::default();
                    let mut scratch = runtime::collision::Scratch::default();
                    space
                        .load(&bytes, &mut scratch)
                        .map_err(|e| alloc::format!("CM_LoadMap failed: {e:?}"))?;
                    let entity_string = space.entity_bytes().unwrap_or(&[]).to_vec();
                    let checksum = runtime::vfs::block_checksum(bytes.iter().copied()) as i32;
                    self.server_host.set_space(space);
                    outcome = self.server_host.resume(ResumeResult::MapLoaded {
                        checksum,
                        entity_string,
                    });
                }
                ServerStep::Request(EngineRequest::FsRestart { checksum_feed }) => {
                    // FS_Restart(feed) in SV_SpawnServer:
                    // remount packs under the feed so pure
                    // checksums name this generation, then
                    // re-sync the server view and checksums.
                    client_services::<G>(&mut self.client_host)
                        .host
                        .restart_packs(checksum_feed);
                    self.sync_server_files();
                    outcome = self.server_host.resume(ResumeResult::Completed);
                }
                ServerStep::Request(EngineRequest::RunCommand { command, .. }) => {
                    // Operator commands settle on the server
                    // host (rehashbans at init); the rest are
                    // console lines for the composition.
                    let word = command
                        .split(|b| b.is_ascii_whitespace())
                        .next()
                        .unwrap_or(&[]);
                    if let Some(op) = runtime::engine::server::OPERATOR_COMMANDS
                        .iter()
                        .position(|name| *name == word)
                    {
                        self.server_host.console_mut().tokens.split(&command, false);
                        let ext = runtime::engine::server::OperatorExternal {
                            same_frame: false,
                            changed: false,
                            authorize: runtime::engine::server::AuthorizeAddress::Bad,
                        };
                        match self.server_host.operator_entry(op, &ext) {
                            Ok(done) => {
                                for line in done.console {
                                    let text = String::from_utf8_lossy(&line.text).into_owned();
                                    self.log_server_line(&text, requests);
                                }
                            }
                            Err(fault) => Self::log_req(
                                requests,
                                alloc::format!("raw server: operator fault {fault:?}"),
                            ),
                        }
                    } else {
                        self.queue_command(&String::from_utf8_lossy(&command));
                    }
                    outcome = self.server_host.resume(ResumeResult::Completed);
                }
                ServerStep::Request(EngineRequest::RaiseDrop(message))
                | ServerStep::Request(EngineRequest::RaiseFatal(message)) => {
                    return Err(message);
                }
                ServerStep::Request(other) => {
                    // ClientMapLoading, ClientShutdownAll,
                    // HunkClear/SetMark, FsRestart,
                    // ObserverSetup, multicast, master and
                    // disconnect legs: composition state
                    // already holds what they name, so they
                    // complete as values. Spawn/Shutdown/
                    // MapRestart re-entries never arrive
                    // here; the map command calls spawn.
                    let _ = other;
                    outcome = self.server_host.resume(ResumeResult::Completed);
                }
            }
        }
        Err(String::from("lifecycle sequence did not finish"))
    }

    /// Harness scene leg: draws the scene file
    /// `harness_scene` names instead of cgame or the UI.
    /// Frame-locked: scene time advances 50ms per step.
    /// Returns whether a scene was drawn this frame.
    #[cfg(feature = "harness")]
    fn draw_harness_scene_leg(&mut self, requests: &mut Vec<HostRequest>) -> bool {
        let Some((name, scene_frame)) = self.harness_scene.clone() else {
            return false;
        };
        match client_services::<G>(&mut self.client_host)
            .host
            .read_named(&name)
        {
            Some(bytes) => {
                match client_services::<G>(&mut self.client_host)
                    .draw_harness_scene(&bytes, scene_frame)
                {
                    Ok(pieces) => {
                        if scene_frame == 0 {
                            // cl_harness.c Com_Printf: the
                            // print refreshes notify each
                            // scene, which is what the
                            // cl_noprint negative judges.
                            self.console_print(&alloc::format!(
                                "HARNESS_SCENE {name} marks={pieces}\n"
                            ));
                            requests.push(HostRequest::Log {
                                text: alloc::format!("HARNESS_SCENE {name} marks={pieces}"),
                            });
                        }
                        self.harness_scene = Some((name, scene_frame + 1));
                    }
                    Err(e) => {
                        requests.push(HostRequest::Log { text: e });
                        self.harness_scene = None;
                    }
                }
            }
            None => {
                requests.push(HostRequest::Log {
                    text: alloc::format!("harness_scene: no file '{name}'"),
                });
                self.harness_scene = None;
            }
        }
        true
    }

    /// SV_Init once, then SV_SpawnServer for the map leg.
    fn spawn_server(
        &mut self,
        command: &str,
        map: &str,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
    ) -> Result<(), String> {
        self.instruments
            .borrow_mut()
            .configure_match(&self.settings);
        self.sync_server_files();
        self.sync_server_cvars();
        self.server_host.set_record_traps(false);
        if !self.server_initialized {
            self.server_initialized = true;
            let facts = self.lifecycle_facts(now_ms, false);
            let outcome = self.server_host.init(&facts);
            self.settle_lifecycle(outcome, requests)?;
            // Common cvars the binder console shares with
            // the server host in the product; the raw
            // server console is its own, so stamp the
            // protocol the client speaks.
            let console = self.server_host.console_mut();
            let _ = console
                .cvars
                .set_safe(b"com_protocol", Some(b"71"), &mut console.out);
            let _ = console
                .cvars
                .set_safe(b"com_gamename", Some(b"baseoa"), &mut console.out);
            self.sync_server_cvars();
            // sv_pure stays at its product default: the
            // referenced-pack report joins from the mount
            // table (pak_facts, pak_checksums).
        }
        let facts = self.lifecycle_facts(now_ms, true);
        // spmap makes the level single player, which is what
        // brings in the arena's bots; a plain map after it goes
        // back to free-for-all.
        let gametype = self.server_host.console_mut().cvars.integer(b"g_gametype");
        let order = runtime::server::map_order(command.as_bytes(), gametype);
        let outcome = self
            .server_host
            .spawn(map.as_bytes(), order, SpawnKind::Ordered, &facts);
        self.settle_lifecycle(outcome, requests)?;
        self.server_running = true;
        self.snapshot_reseeded = false;
        Ok(())
    }

    /// First-snapshot reseed: when the client first
    /// reaches Active play (loopback seat snapshot or demo
    /// snapshot), pin the harness seed, CL_FirstSnapshot.
    fn note_snapshot_seat(&mut self, requests: &mut Vec<HostRequest>) {
        if self.snapshot_reseeded
            || self.client_host.state.core.state != runtime::client::SessionState::Active
        {
            return;
        }
        self.snapshot_reseeded = true;
        self.loopback_snapshots += 1;
        if self.harness_seed != 0 {
            client_services::<G>(&mut self.client_host)
                .host
                .seed_rng(self.harness_seed);
        }
        Self::log_req(
            requests,
            alloc::format!(
                "raw: first snapshot seat active server_time {}",
                self.client_host.state.core.server_time_ms
            ),
        );
    }

    /// Loopback datagram exchange: client sends drain into
    /// the server packet leg, server sends drain into the
    /// client packet leg, server frame and queued sends
    /// settle between rounds, bounded per step. The seat
    /// snapshot arriving here is what activates play.
    fn pak_facts(&self) -> runtime::client::PakFacts {
        runtime::client::PakFacts {
            server_id: self.client_host.state.core.server_id,
            checksum_feed: self.client_host.state.core.checksum_feed,
            ..client_services_ref::<G>(&self.client_host).host.pak_facts()
        }
    }

    fn deliver_client_packet(
        &mut self,
        packet: Vec<u8>,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
        held: bool,
    ) {
        self.loopback_datagrams += 1;
        if self.loopback_datagrams <= 40 {
            Self::log_req(
                requests,
                alloc::format!(
                    "raw loopback: client datagram {} bytes client state {:?}",
                    packet.len(),
                    self.client_host.state.core.state
                ),
            );
        }
        if held && self.instruments.borrow().rewinds_held_sequence() && packet.len() >= 4 {
            let raw = i32::from_le_bytes(packet[0..4].try_into().unwrap());
            if raw != -1 {
                let seq = raw & 0x7fff_ffff;
                if let Some(chan) = composition_engine(&mut self.server_host)
                    .channels
                    .iter_mut()
                    .flatten()
                    .next()
                {
                    chan.receiving.sequence = seq - 1;
                }
            }
        }
        self.sync_server_files();
        composition_engine(&mut self.server_host).clock_ms = now_ms;
        let ext = PacketExternal {
            clock_ms: now_ms,
            from_text: b"localhost".to_vec(),
            from_lan: true,
            from_local: true,
            dedicated: 0,
            authorize: None,
            purity_game: {
                let packs = &composition_engine(&mut self.server_host).packs;
                match (
                    packs.mounts.pure_checksum_of(b"vm/cgame.qvm"),
                    packs.mounts.pure_checksum_of(b"vm/ui.qvm"),
                ) {
                    (Some(cgame), Some(ui)) => Some((cgame as i32, ui as i32)),
                    _ => None,
                }
            },
            // PacketExternal pak identity is BASEGAME and
            // BASETA (q_shared.h), not the content game
            // directory: baseq3 with NUM_ID_PAKS 9 and
            // missionpack with NUM_TA_PAKS 4.
            game_dir: b"baseq3",
            game_paks: 9,
            mission_paks: Some((b"missionpack", 4)),
        };
        let from = runtime::server::Peer {
            kind: runtime::server::peer_kind::LOOPBACK,
            address: [0; 16],
            port: 0,
            scope: 0,
        };
        let host = &mut client_services::<G>(&mut self.client_host).host;
        match self
            .server_host
            .packet_entry(from, &packet, &ext, &mut || host.rand_next())
        {
            Ok(outcome) => {
                for line in outcome.console {
                    let text = String::from_utf8_lossy(&line.text).into_owned();
                    self.log_server_console(&text, requests);
                }
                self.settle_server_step(outcome.step, requests);
            }
            Err(fault) => Self::log_req(
                requests,
                alloc::format!("raw server: packet fault {fault:?}"),
            ),
        }
    }

    /// NET_SendPacket loopback taps, at send observation:
    /// match ledger first, then impairment. Returns true
    /// for a bypass packet the caller queues for its
    /// reader; held and fault-dropped packets do not queue.
    fn tap_loopback_packet(
        &mut self,
        sock: i32,
        packet: &[u8],
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
    ) -> bool {
        self.ensure_net_configured(requests);
        self.instruments
            .borrow_mut()
            .loopback_send(&self.settings, sock, packet, now_ms)
    }

    fn collect_client_packets(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        let datagrams: Vec<Vec<u8>> = self.loopback_client_outbox.borrow_mut().drain(..).collect();
        for packet in datagrams {
            if self.tap_loopback_packet(NS_CLIENT, &packet, now_ms, requests) {
                self.loopback_to_server.push_back(packet);
            }
        }
    }

    fn collect_server_packets(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        let datagrams: Vec<Vec<u8>> =
            core::mem::take(&mut composition_engine(&mut self.server_host).loopback_outbox);
        for packet in datagrams {
            if self.tap_loopback_packet(NS_SERVER, &packet, now_ms, requests) {
                self.loopback_to_client.push_back(packet);
            }
        }
    }

    fn collect_loopback_packets(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        self.collect_client_packets(now_ms, requests);
        self.collect_server_packets(now_ms, requests);
    }

    /// One Com_EventLoop packet phase (common.c): client
    /// reader drains first, then server reader. Packets
    /// sent during client delivery queue for the server
    /// reader in this same loop; packets sent during
    /// server delivery queue for the next loop, except a
    /// client packet sent by nested client work, which
    /// the still-running server reader drains. Held
    /// impairment packets preempt bypass packets on every
    /// NET_GetLoopPacket call.
    fn event_loop(&mut self, now_ms: i32, requests: &mut Vec<HostRequest>) {
        loop {
            let held = self
                .instruments
                .borrow_mut()
                .loopback_due(NS_CLIENT, now_ms);
            if let Some(held) = held {
                self.deliver_server_packet(held, now_ms, requests);
            } else if let Some(packet) = self.loopback_to_client.pop_front() {
                self.deliver_server_packet(packet, now_ms, requests);
            } else {
                break;
            }
            self.collect_client_packets(now_ms, requests);
            self.collect_server_packets(now_ms, requests);
        }
        if !self.server_running {
            // Com_EventLoop flushes the server queue when
            // the server just shut down or never spawned.
            let mut flushed = false;
            while self
                .instruments
                .borrow_mut()
                .loopback_due(NS_SERVER, now_ms)
                .is_some()
            {
                flushed = true;
            }
            if !self.loopback_to_server.is_empty() {
                flushed = true;
                self.loopback_to_server.clear();
            }
            if flushed && self.loopback_connected {
                self.loopback_connected = false;
                Self::log_req(
                    requests,
                    String::from("raw: connect localhost with no local server running"),
                );
            }
            return;
        }
        loop {
            let held = self
                .instruments
                .borrow_mut()
                .loopback_due(NS_SERVER, now_ms);
            if let Some(held) = held {
                self.deliver_client_packet(held, now_ms, requests, true);
            } else if let Some(packet) = self.loopback_to_server.pop_front() {
                self.deliver_client_packet(packet, now_ms, requests, false);
            } else {
                break;
            }
            self.collect_server_packets(now_ms, requests);
            self.collect_client_packets(now_ms, requests);
        }
    }

    fn deliver_server_packet(
        &mut self,
        packet: Vec<u8>,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
    ) {
        self.loopback_datagrams += 1;
        let size = packet.len();
        let inbound = runtime::transport::Inbound {
            from: runtime::transport::EndpointFacts {
                id: runtime::transport::EndpointId(1),
                display: b"localhost".to_vec(),
                locality: runtime::transport::Locality::Local,
                ip: None,
            },
            bytes: packet,
        };
        let paks = self.pak_facts();
        let step = self.client_host.packet(inbound, now_ms, &paks);
        self.settle_host_step(step, requests);
        if self.loopback_datagrams <= 40 {
            Self::log_req(
                requests,
                alloc::format!(
                    "raw loopback: server datagram {size} bytes client state {:?}",
                    self.client_host.state.core.state
                ),
            );
        }
        self.note_snapshot_seat(requests);
        self.refresh_client_net();
    }

    /// Cbot decision for this client frame, profiling
    /// feature only. Mirrors the C shim in cl_cbot.c:
    /// controls read by name from recorded set cvars and
    /// never pre-registered, facts copied from the latest
    /// snapshot and gamestate configstrings only, AAS
    /// offered once per map/server identity, intent
    /// converted from absolute angles back to usercmd
    /// space and queued for the next generated usercmd.
    #[cfg(feature = "cbot")]
    fn decide_cbot(&mut self, requests: &mut Vec<HostRequest>) {
        use runtime::cbot_host::{
            CbotFault, CbotFrame, CbotSettings, ConfigFacts, EntityFacts, PlayerFacts,
            TrajectoryFacts,
        };
        let recorded = self.settings.clone();
        let get_i = |name: &str| recorded.parse::<i32>(name).unwrap_or(0);
        let enabled = get_i("cl_cbot") != 0;
        if !enabled && !self.cbot_was_enabled {
            return;
        }
        if !enabled {
            self.cbot_nav_offered = false;
            self.cbot_nav_map.clear();
        }
        self.cbot_was_enabled = enabled;
        let debug = get_i("cl_cbot_debug") != 0;
        let fault_name = recorded.get("harness_cbot_fault").unwrap_or("");
        let settings = CbotSettings {
            enabled,
            seed_setting: get_i("cl_cbot_seed"),
            harness_seed: get_i("harness_seed"),
            debug,
            fault: match fault_name {
                "inject" => CbotFault::Inject,
                "still" => CbotFault::Still,
                "blind" => CbotFault::Blind,
                "no-nav" => CbotFault::NoNav,
                _ => CbotFault::None,
            },
        };
        let core = &self.client_host.state.core;
        let active = enabled
            && core.state == runtime::SessionState::Active
            && core.snap.summary.valid
            && !core.demo_playing;
        let p = &core.snap.player;
        let w = |i: usize| p[i].as_i32();
        let f = |i: usize| p[i].as_f32();
        // OA/missionpack guests carry the shifted stat
        // layout (STAT_PERSISTANT_POWERUP inserted). The
        // raw product serves baseoa, so weapons/armor sit
        // one slot later than the baseq3 enum.
        let shifted = matches!(
            recorded.get("fs_game"),
            Some("baseoa") | Some("missionpack")
        ) || !matches!(recorded.get("com_basegame"), Some("baseq3"));
        let stat = |base: usize| w(46 + base + usize::from(shifted && base >= 2));
        let mut view_angles = core.input.view_angles;
        for i in 0..3 {
            view_angles[i] += w(14 + i) as f32 * (360.0 / 65536.0);
        }
        let mut ammo = [0i32; 16];
        let mut powerups = [0i32; 16];
        for i in 0..16 {
            ammo[i] = w(94 + i);
            powerups[i] = w(78 + i);
        }
        let me = PlayerFacts {
            client_num: w(35),
            command_time: w(0),
            origin: [f(5), f(6), f(7)],
            velocity: [f(8), f(9), f(10)],
            view_angles,
            health: stat(0),
            armor: stat(3),
            team: w(65),
            weapon: w(36),
            weapon_state: w(37),
            weapons: stat(2),
            ammo,
            powerups,
            pm_type: w(1),
            pm_flags: w(3),
            ground_entity: w(17),
            view_height: w(41),
        };
        let entities: Vec<EntityFacts> = core
            .snap
            .entities
            .iter()
            .take(256)
            .map(|e| {
                let ew = |i: usize| e[i].as_i32();
                let ef = |i: usize| e[i].as_f32();
                EntityFacts {
                    number: ew(0),
                    entity_type: ew(1),
                    flags: ew(2),
                    pos: TrajectoryFacts {
                        kind: ew(3),
                        time: ew(4),
                        duration: ew(5),
                        base: [ef(6), ef(7), ef(8)],
                        delta: [ef(9), ef(10), ef(11)],
                    },
                    apos: TrajectoryFacts {
                        kind: ew(12),
                        time: ew(13),
                        duration: ew(14),
                        base: [ef(15), ef(16), ef(17)],
                        delta: [ef(18), ef(19), ef(20)],
                    },
                    origin: [ef(23), ef(24), ef(25)],
                    angles: [ef(29), ef(30), ef(31)],
                    model_index: ew(40),
                    client_num: ew(42),
                    solid: ew(44),
                    event: ew(45),
                    event_parm: ew(46),
                    powerups: ew(47),
                    weapon: ew(48),
                    ground_entity: ew(37),
                }
            })
            .collect();
        let config = |index: usize| -> &[u8] {
            core.configstrings
                .get(index)
                .map(Vec::as_slice)
                .unwrap_or(&[])
        };
        let config_i = |index: usize| {
            core::str::from_utf8(config(index))
                .ok()
                .and_then(|v| v.trim().parse::<i32>().ok())
                .unwrap_or(0)
        };
        // ClientCore carries the bare map name; the C
        // shim's cl.mapname is maps/<name>.bsp, and the
        // check and AAS offer both use that shape.
        let map_name = if core.mapname.is_empty() {
            Vec::new()
        } else {
            let mut name = b"maps/".to_vec();
            name.extend_from_slice(&core.mapname);
            name.extend_from_slice(b".bsp");
            name
        };
        let server_id = core.server_id;
        // Owned copies: the services legs below borrow the
        // client host mutably, so nothing may hold core.
        let server_time = core.server_time_ms;
        let snapshot_time = core.snap.summary.server_time_ms;
        let delta_angles = [w(14), w(15), w(16)];
        let items_present = config(27).to_vec();
        let flag_status = config(23).to_vec();
        let scores = [config_i(6), config_i(7)];
        let warmup_time = config_i(5);
        let intermission = config_i(22) != 0;
        if enabled
            && active
            && !map_name.is_empty()
            && (!self.cbot_nav_offered
                || self.cbot_nav_map != map_name
                || self.cbot_nav_server_id != server_id)
        {
            let map_text = String::from_utf8_lossy(&map_name).into_owned();
            let aas_name = if let Some(stem) = map_text.strip_suffix(".bsp") {
                alloc::format!("{stem}.aas")
            } else {
                alloc::format!("{map_text}.aas")
            };
            let aas = client_services::<G>(&mut self.client_host)
                .host
                .read_named(&aas_name)
                .filter(|bytes| !bytes.is_empty());
            let expected = get_i("sv_mapChecksum");
            let mut host = core::mem::replace(&mut self.cbot_host, runtime::CbotHost::new());
            let load = client_services::<G>(&mut self.client_host).cbot_load_map(
                &mut host,
                aas.as_deref(),
                expected,
            );
            self.cbot_host = host;
            self.cbot_nav_map = map_name.clone();
            self.cbot_nav_server_id = server_id;
            self.cbot_nav_offered = true;
            if debug {
                Self::log_req(
                    requests,
                    alloc::format!(
                        "CBOT_NAV_LOAD map={} aas={} loaded={} areas={} goals={} checksum={}",
                        map_text,
                        aas_name,
                        i32::from(load.loaded),
                        load.areas,
                        load.goals,
                        i32::from(load.checksum_match.unwrap_or(false))
                    ),
                );
            }
        }
        let frame = CbotFrame {
            active,
            server_time,
            snapshot_time,
            map_name: &map_name,
            server_id,
            me: &me,
            entities: if active { &entities } else { &[] },
            config: ConfigFacts {
                items_present: &items_present,
                flag_status: &flag_status,
                scores,
                warmup_time,
                intermission,
            },
            rules: runtime::collision::Rules {
                record_debug: false,
                ..runtime::collision::Rules::default()
            },
            trig: |x| {
                (
                    runtime::render::host::sin_f64(x),
                    runtime::render::host::cos_f64(x),
                )
            },
        };
        let mut host = core::mem::replace(&mut self.cbot_host, runtime::CbotHost::new());
        let answer =
            client_services::<G>(&mut self.client_host).cbot_decide(&mut host, &settings, &frame);
        self.cbot_host = host;
        let diag = answer.diagnostics;
        if debug && enabled && diag.decides > 0 && diag.decides % 100 == 0 {
            Self::log_req(
                requests,
                alloc::format!(
                    "CBOT_NAV areas_visited={} areas_total={} travel_mask={} arrivals={} nav_state={} goal={:.0},{:.0},{:.0} waypoint={:.0},{:.0},{:.0} step={}/{}",
                    diag.nav.areas_visited,
                    diag.nav.areas_total,
                    diag.nav.travel_mask,
                    diag.nav.goal_arrivals,
                    i32::from(diag.nav.routing),
                    diag.nav.goal_origin[0],
                    diag.nav.goal_origin[1],
                    diag.nav.goal_origin[2],
                    diag.nav.waypoint[0],
                    diag.nav.waypoint[1],
                    diag.nav.waypoint[2],
                    diag.nav.route_step,
                    diag.nav.route_steps
                ),
            );
            Self::log_req(
                requests,
                alloc::format!(
                    "CBOT_COMBAT fire_cmds={} fire_los={} aim_le2={} aim_le5={} aim_gt5={} blocked_aim={} switches_completed={}",
                    diag.combat.fire_cmds,
                    diag.combat.fire_los_cmds,
                    diag.combat.aim_le2,
                    diag.combat.aim_le5,
                    diag.combat.aim_gt5,
                    diag.combat.blocked_aim,
                    diag.combat.switches_completed
                ),
            );
        }
        if debug && answer.reset {
            if diag.fault_bypasses > 0 && settings.fault != CbotFault::None {
                Self::log_req(
                    requests,
                    alloc::format!(
                        "CBOT_FAULT {} map={}",
                        fault_name,
                        String::from_utf8_lossy(&map_name)
                    ),
                );
            } else if enabled {
                Self::log_req(
                    requests,
                    alloc::format!(
                        "CBOT active map={} seed={:08x}{:08x}",
                        String::from_utf8_lossy(&map_name),
                        (diag.seed >> 32) as u32,
                        diag.seed as u32
                    ),
                );
            }
        }
        let injected = answer.intent.map(|intent| {
            let mut angles = intent.view_angles;
            for i in 0..3 {
                angles[i] -= delta_angles[i] as f32 * (360.0 / 65536.0);
            }
            runtime::client::InjectedCmd {
                view_angles: angles,
                buttons: intent.buttons as u32,
                weapon: intent.weapon as u8,
                forward: intent.forward,
                right: intent.right,
                up: intent.up,
            }
        });
        self.client_host.queue_injected_usercmd(injected);
    }

    fn settle_loopback(
        &mut self,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
        second_pass_done: bool,
        server_frame_eligible: bool,
        msec: i32,
    ) {
        if self.demo_feed.is_some() {
            return;
        }
        if self.server_running && server_frame_eligible {
            // SV_Frame once, between the two command
            // passes. EventLoop1 already delivered the
            // client usercmd before this tick; the snapshot
            // this frame sends delivers in EventLoop2.
            self.refresh_client_net();
            composition_engine(&mut self.server_host).clock_ms = now_ms;
            let ext = FrameExternal {
                dedicated: 0,
                cl_paused: client_services::<G>(&mut self.client_host)
                    .cvars
                    .integer(b"cl_paused")
                    != 0,
                heartbeat_public: false,
                masters: Vec::new(),
                master_names: Vec::new(),
                heartbeat_message: Vec::new(),
                serverinfo: None,
                systeminfo: None,
            };
            match self.server_host.frame_entry(msec, &ext) {
                Ok(outcome) => {
                    for line in outcome.console {
                        let text = String::from_utf8_lossy(&line.text).into_owned();
                        self.log_server_console(&text, requests);
                    }
                    self.settle_server_step(outcome.step, requests);
                }
                Err(fault) => Self::log_req(
                    requests,
                    alloc::format!("raw server: frame fault {fault:?}"),
                ),
            }
            if let Err(fault) = self.server_host.send_queued_entry() {
                Self::log_req(
                    requests,
                    alloc::format!("raw server: send queued fault {fault:?}"),
                );
            }
            self.collect_loopback_packets(now_ms, requests);
        }
        // EventLoop2: server-to-client packets without a
        // frame of latency, then client packets sent
        // during that delivery or the first command pass.
        // With no server running this flushes the server
        // queue, as Com_EventLoop does. A server spawned
        // in the second command pass has already missed
        // both SV_Frame and EventLoop2 this frame.
        if server_frame_eligible {
            self.event_loop(now_ms, requests);
        }
        // Second Cbuf_Execute pass, before CL_Frame.
        // Packets it sends wait for the next EventLoop1.
        if !second_pass_done && !self.command_pack_deferred {
            self.settle_commands_pass(now_ms, requests);
            self.collect_loopback_packets(now_ms, requests);
        }
        // Client frame for the loopback seat: usercmd,
        // snapshot ack, cgame draw. Its packets wait for
        // EventLoop1 of the next frame, so the server
        // thinks the usercmd before the next tick.
        if self.loopback_connected {
            #[cfg(feature = "cbot")]
            self.decide_cbot(requests);
            self.client_host.state.screen_suppressed = self.harness_scene.is_some();
            let paks = self.pak_facts();
            match self.client_host.frame(msec, now_ms, &paks) {
                Ok(step) => {
                    self.settle_host_step(step, requests);
                    self.note_snapshot_seat(requests);
                }
                Err(fault) => Self::log_req(
                    requests,
                    alloc::format!("raw loopback frame fault: {fault:?}"),
                ),
            }
            self.collect_loopback_packets(now_ms, requests);
        }
    }

    /// Demo feed + client frame leg. Feeds at most one
    /// record per step (whole records parse in the domain),
    /// runs the client frame so cgame time/screen settle,
    /// counts frames for seeded evidence.
    fn settle_demo(
        &mut self,
        now_ms: i32,
        requests: &mut Vec<HostRequest>,
        second_pass_done: bool,
        msec: i32,
    ) {
        if self.demo_feed.is_none() {
            return;
        }
        if !second_pass_done {
            self.settle_commands_pass(now_ms, requests);
            self.collect_loopback_packets(now_ms, requests);
        }
        let paks = runtime::client::PakFacts::default();
        self.refresh_client_net();
        // On real time, read on only once game time reaches
        // the newest snapshot (CL_SetCGameTime). timedemo and
        // fixedtime take a record every step.
        let core = &self.client_host.state.core;
        let due = self.fixedtime_ms > 0
            || core.settings.timedemo
            || core.state != runtime::client::SessionState::Active
            || core.server_time_ms >= core.snap.summary.server_time_ms;
        if due && let Some((bytes, at)) = self.demo_feed.as_mut() {
            // One demo record per step: feeding faster
            // parses the whole file in a few frames and
            // eof ends playback before cgame draws it.
            let record = if bytes.len() - *at >= 8 {
                let len = i32::from_le_bytes(bytes[*at + 4..*at + 8].try_into().unwrap());
                if len < 0 { 8 } else { 8 + len as usize }
            } else {
                bytes.len() - *at
            };
            let end = (*at + record).min(bytes.len());
            let chunk = bytes[*at..end].to_vec();
            let eof = end >= bytes.len();
            *at = end;
            let step = self.client_host.feed_demo(&chunk, eof, now_ms, &paks);
            self.settle_host_step(step, requests);
            if eof { /* keep feeding empty until domain ends */ }
        }
        match self.client_host.frame(msec, now_ms, &paks) {
            Ok(step) => self.settle_host_step(step, requests),
            Err(f) => Self::log_req(requests, alloc::format!("raw demo frame fault: {f:?}")),
        }
        self.note_snapshot_seat(requests);
        self.refresh_client_net();
        if self.client_host.state.core.demo_playing
            && self.client_host.state.core.snap.summary.valid
        {
            let first = !self.demo_first_snapshot;
            self.demo_first_snapshot = true;
            let sample = self
                .instruments
                .borrow_mut()
                .demo_snapshot(&self.client_host.state.core, first);
            if let Some(frame_no) = sample {
                client_services::<G>(&mut self.client_host)
                    .queue_screenshot(&alloc::format!("seeded-{frame_no:05}"));
            }
        }
        self.demo_frames += 1;
        if self.demo_frames.is_multiple_of(60) {
            Self::log_req(
                requests,
                alloc::format!(
                    "raw demo: frame {} server_time {}",
                    self.demo_frames,
                    self.client_host.state.core.server_time_ms
                ),
            );
        }
        if !self.client_host.state.core.demo_playing {
            Self::log_req(
                requests,
                alloc::format!("raw demo: playback ended after {} frames", self.demo_frames),
            );
            self.demo_feed = None;
        }
    }

    /// Flip-page legs before host events settle: pack
    /// fetch requests, renderer reopen after pack mount,
    /// UI guest load and main menu activation. Split from
    /// step so the debug frame stays small; the opus
    /// encode leg below is stack-hungry unoptimized.
    fn reopen_renderer(&mut self, requests: &mut Vec<HostRequest>, carry_noise: bool) {
        if client_services::<G>(&mut self.client_host)
            .renderer
            .is_none()
        {
            return;
        }
        self.renderer_stale = false;
        // A pack-arrival reopen exists only to load shader
        // scripts from a late pack; it is not a product
        // renderer restart, so it carries the noise table.
        // A map-load reopen mirrors CL_FlushMemory plus
        // CL_StartHunkUsers and redraws the table.
        let mut carried_noise = None;
        self.console_charset = None;
        self.console_shader = None;
        self.console_white = None;
        if let Some(mut renderer) = client_services::<G>(&mut self.client_host).renderer.take() {
            if carry_noise {
                carried_noise = Some(renderer.noise.clone());
            }
            renderer.shutdown();
        }
        match Renderer::open_with_noise(
            (self.make_gpu)(),
            self.render_config.clone(),
            &mut client_services::<G>(&mut self.client_host).host,
            carried_noise,
        ) {
            Ok(renderer) => {
                client_services::<G>(&mut self.client_host).renderer = Some(Box::new(renderer))
            }
            Err(fault) => requests.push(HostRequest::Log {
                text: alloc::format!("renderer reopen failed: {}", fault.message),
            }),
        }
        if self.ui_menu_active {
            self.restart_ui(requests);
        }
    }

    /// CL_FlushMemory's UI half: the client game holds shader
    /// and sound handles of the renderer just replaced. The host
    /// tells it so (`ClientGame::renderer_restarted`) and keeps
    /// the one application-lifetime instance: a native game
    /// re-registers its assets, the QVM adapter maps the notice
    /// to UI_SHUTDOWN then UI_INIT. No menu is left open in a
    /// session; the main one opens out of it.
    fn restart_ui(&mut self, requests: &mut Vec<HostRequest>) {
        let catcher = self.client_host.state.core.input.catcher;
        let now_ms = client_services::<G>(&mut self.client_host).host.clock_ms;
        self.set_catcher(catcher & !KEYCATCH_UI, now_ms as u32, requests);
        let in_game = self.server_running || self.loopback_connected || self.demo_feed.is_some();
        self.client_host.state.shell_in_game = in_game;
        self.stage_ui_loader();
        let restarted = self.client_host.renderer_restarted().and_then(|step| {
            self.settle_shell_step_collect(step);
            if in_game {
                return Ok(());
            }
            self.stage_ui_loader();
            let step = self.client_host.set_active_menu(Menu::Main)?;
            self.settle_shell_step_collect(step);
            Ok(())
        });
        if let Err(fault) = restarted {
            self.ui_menu_active = false;
            self.ui_menu_failed = true;
            Self::log_req(
                requests,
                alloc::format!("raw page: UI restart failed: {fault:?}"),
            );
        }
    }

    fn settle_flip_page(&mut self, requests: &mut Vec<HostRequest>) {
        // Flip-page pack leg: first step requests the
        // baseoa pack set through storage fetch (OPFS
        // cache-first, same-origin URL on miss). Paths
        // mirror web/ioquake3-config.json; the raw page is
        // served beside the packs, so fetch resolves.
        if !self.packs_requested {
            self.packs_requested = true;
            // The player's saved settings, run after default.cfg.
            let read = self.storage_request(StorageRequest {
                id: 0,
                kind: StorageKind::Read,
                class: StorageClass::UserState,
                durability: StorageDurability::BestEffort,
                path: String::from(SAVED_CONFIG),
                bytes: Vec::new(),
                expected_checksum: None,
            });
            requests.push(read);
            // Device legs: GL context and audio output are
            // requests; grants land as host events and
            // settle into renderer and mixer above. Audio
            // may stay suspended until a user gesture; the
            // grant still reports its shape.
            requests.push(HostRequest::CreateGlContext {
                attributes: GlContextAttributes {
                    alpha: false,
                    depth_bits: 24,
                    stencil_bits: 8,
                    antialias: false,
                    preserve_drawing_buffer: false,
                    power_preference: GlPowerPreference::Default,
                },
            });
            requests.push(HostRequest::OpenAudioOutput {
                config: AudioOutputConfig {
                    sample_rate: 48_000,
                    channels: DMA_CHANNELS as u8,
                },
            });
            for pak in boot_packs() {
                let request = self.storage_request(StorageRequest {
                    id: 0,
                    kind: StorageKind::Fetch,
                    class: StorageClass::PackCache,
                    durability: StorageDurability::BestEffort,
                    path: pak,
                    bytes: Vec::new(),
                    expected_checksum: None,
                });
                requests.push(request);
            }
        }
        // Late packs carry shader scripts: reopen once, when
        // the whole set has settled.
        if self.renderer_stale && !self.ui_menu_active && !self.packs_pending() {
            self.reopen_renderer(requests, true);
        }
        // Com_Init runs the configs before CL_Init loads the UI.
        let config_pending = self
            .pending_storage
            .values()
            .any(|r| r.kind == StorageKind::Read && r.path == SAVED_CONFIG);
        if !self.default_config_run && !self.packs_pending() && !config_pending {
            self.default_config_run = true;
            self.exec_configs(requests);
        }
        // No-game leg (S5, #213): legacy off and no native
        // game composed. Boot settles on the host console
        // fallback; say so once, in the words acceptance
        // checks, and never retry a menu load.
        if NO_GAME && !self.ui_menu_failed && !self.packs_pending() {
            self.ui_menu_failed = true;
            requests.push(HostRequest::Log {
                text: String::from("raw page: no game registered"),
            });
        }
        // Menu leg: once every pack fetch has settled and a
        // renderer exists, build the client game (once per
        // application; a session may have built it already)
        // and set the main menu, the CL_InitUI sequence. Shell
        // init registers the menu shaders, and a shader
        // registered before its texture pack mounts keeps a
        // missing image for the renderer's life. A game whose
        // shell cannot come up faults the menu request (the
        // QVM adapter: "VM_Create on UI failed"). Failure logs
        // once and does not retry every frame.
        if !self.ui_menu_active
            && !self.ui_menu_failed
            && !self.packs_pending()
            && !NO_GAME
            && client_services::<G>(&mut self.client_host)
                .renderer
                .is_some()
        {
            self.client_host.state.shell_in_game = false;
            self.stage_ui_loader();
            let loaded = self
                .client_host
                .build_game()
                .and_then(|step| {
                    self.settle_shell_step_collect(step);
                    self.stage_ui_loader();
                    self.client_host.set_active_menu(Menu::Main)
                })
                .map(|step| self.settle_shell_step_collect(step));
            match loaded {
                Ok(_) => {
                    self.ui_menu_active = true;
                    requests.push(HostRequest::Log {
                        text: alloc::format!(
                            "raw page: {} shell active, main menu active",
                            self.client_host.game_name()
                        ),
                    });
                }
                Err(fault) => {
                    self.ui_menu_failed = true;
                    requests.push(HostRequest::Log {
                        text: alloc::format!("raw page: UI load failed: {fault:?}"),
                    });
                }
            }
        }
    }

    /// `step` over an owned frame: storage completions are
    /// consumed instead of cloned, so completed reads move from
    /// the decoded frame into the file cache with no copy. The
    /// wasm entry points use this.
    pub fn step_owned(&mut self, mut frame: FrameInput) -> (usize, Vec<HostRequest>) {
        self.incoming_storage = core::mem::take(&mut frame.storage);
        self.step(&frame)
    }

    /// One composed step. Returns host requests in settle
    /// order and the settled leg count.
    pub fn step(&mut self, frame: &FrameInput) -> (usize, Vec<HostRequest>) {
        let mut requests = Vec::new();
        self.scan_startup_cvars();
        // Boot steps before the UI guest loads are the
        // Com_Init equivalent: pack fetches issue, storage
        // settles, the renderer opens, and startup commands
        // defer. The virtual clock ticks at Com_Frame, so
        // it starts on the step that loads the UI, not on
        // fetch-issuing steps. Ticking there put GAME_INIT
        // two frames late (seed 2487 against the product
        // 2387) and rotated every spawn selection.
        let advance = self.vclock_started || self.ui_menu_active;
        let mut now_ms = match self.instruments.borrow_mut().clock(advance) {
            Some(virtual_ms) => {
                self.vclock_started |= advance;
                virtual_ms
            }
            None => frame.now_ms as i32,
        };
        client_services::<G>(&mut self.client_host).host.clock_ms = now_ms;
        composition_engine(&mut self.server_host).clock_ms = now_ms;
        self.real_now_ms = frame.now_ms;
        self.settle_storage(frame);
        self.settle_flip_page(&mut requests);
        if !self.vclock_started && self.ui_menu_active {
            let virtual_ms = self.instruments.borrow_mut().clock(true);
            if let Some(virtual_ms) = virtual_ms {
                now_ms = virtual_ms;
                self.vclock_started = true;
                client_services::<G>(&mut self.client_host).host.clock_ms = now_ms;
                composition_engine(&mut self.server_host).clock_ms = now_ms;
            }
        }
        // Host events settle against owning subsystems
        // before the engine step legs run, mirroring the
        // drain order: context, canvas, audio device,
        // input, capture.
        let mut prev_controllers: BTreeMap<u32, crate::contract::ControllerSnapshot> =
            BTreeMap::new();
        for event in &frame.events {
            match event {
                HostEvent::Resize(size) => {
                    self.canvas = Some(*size);
                    self.render_config.vid_width = size.width as i32;
                    self.render_config.vid_height = size.height as i32;
                    let config = self.render_config.clone();
                    let services = client_services::<G>(&mut self.client_host);
                    if let Some(renderer) = services.renderer.as_mut() {
                        renderer.sync_runtime_config(config, &mut services.host);
                    }
                    self.sync_glconfig();
                }
                HostEvent::GlContextCreated {
                    capabilities,
                    canvas,
                } => {
                    self.gl_capabilities = Some(capabilities.clone());
                    self.canvas = Some(*canvas);
                    self.gl_lost = false;
                    self.render_config.vid_width = canvas.width as i32;
                    self.render_config.vid_height = canvas.height as i32;
                    self.sync_glconfig();
                    if client_services::<G>(&mut self.client_host)
                        .renderer
                        .is_none()
                    {
                        match Renderer::open(
                            (self.make_gpu)(),
                            self.render_config.clone(),
                            &mut client_services::<G>(&mut self.client_host).host,
                        ) {
                            Ok(renderer) => {
                                client_services::<G>(&mut self.client_host).renderer =
                                    Some(Box::new(renderer))
                            }
                            Err(fault) => requests.push(HostRequest::Log {
                                text: alloc::format!("renderer open failed: {}", fault.message),
                            }),
                        }
                    }
                }
                HostEvent::GlContextLost => {
                    self.gl_lost = true;
                    if let Some(mut renderer) =
                        client_services::<G>(&mut self.client_host).renderer.take()
                    {
                        renderer.shutdown();
                    }
                }
                HostEvent::AudioOutputOpened { config, .. } => {
                    self.audio_open = Some(*config);
                    client_services::<G>(&mut self.client_host)
                        .mixer
                        .enable_session();
                }
                HostEvent::AudioOutputClosed { .. } => {
                    self.audio_open = None;
                    client_services::<G>(&mut self.client_host)
                        .mixer
                        .suspend_playback();
                }
                HostEvent::AudioCaptureStarted { .. } => {
                    self.capture_enabled = true;
                    self.voip_settings.send = true;
                    self.voip_settings.mumble_active = self.mumble.suppresses_voip_capture();
                    if let Some(capture) = self.voip_capture.as_mut() {
                        capture.begin(&self.voip_settings, -1, -1);
                    }
                }
                HostEvent::AudioCaptureFrames {
                    samples, channels, ..
                } => {
                    // Capture into VoIP encode: mono
                    // downmix, opus packet values queued
                    // for the send leg in step order.
                    if self.capture_enabled
                        && let Some(capture) = self.voip_capture.as_mut()
                    {
                        let mono: Vec<i16> = if *channels >= 2 {
                            samples
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|pair| ((i32::from(pair[0]) + i32::from(pair[1])) / 2) as i16)
                                .collect()
                        } else {
                            samples.clone()
                        };
                        if let Ok(CaptureOutcome::Packet { packet, .. }) =
                            capture.capture(&self.voip_settings, &mono, false)
                        {
                            self.voip_packets.push(packet);
                        }
                    }
                }
                HostEvent::AudioCaptureEnded { .. } => {
                    self.capture_enabled = false;
                    if let Some(capture) = self.voip_capture.as_mut() {
                        if let Ok(CaptureOutcome::Packet { packet, .. }) =
                            capture.capture(&self.voip_settings, &[], true)
                        {
                            self.voip_packets.push(packet);
                        }
                        capture.end();
                    }
                }
                HostEvent::Key(key) => {
                    self.key_transition(i32::from(key.key), key.down, key.time_ms, &mut requests);
                }
                // Typed characters: console field first when
                // KEYCATCH_CONSOLE is up, else chat field.
                HostEvent::Text { text, time_ms } => {
                    for ch in text.chars() {
                        let catcher = self.client_host.state.core.input.catcher;
                        if catcher & KEYCATCH_CONSOLE != 0 {
                            self.console_input(ChatInput::Char(ch), true, *time_ms, &mut requests);
                        } else if catcher & KEYCATCH_MESSAGE != 0 {
                            self.chat_input(ChatInput::Char(ch), *time_ms, &mut requests);
                        }
                    }
                }
                HostEvent::MouseMotion { dx, dy, .. } => {
                    if self.ui_menu_active {
                        self.pointer_event(*dx, *dy);
                    }
                    self.client_host.state.core.mouse_event(*dx, *dy);
                }
                HostEvent::PointerAt { x, y, .. } => self.point_menu_at(*x, *y),
                HostEvent::MouseButton {
                    button,
                    down,
                    time_ms,
                } => {
                    // K_MOUSE1..K_MOUSE5 (keycodes.h).
                    if *button < 5 {
                        self.key_transition(
                            178 + i32::from(*button),
                            *down,
                            *time_ms,
                            &mut requests,
                        );
                    }
                }
                HostEvent::Wheel { dy, time_ms, .. } => {
                    // K_MWHEELUP 184 / K_MWHEELDOWN 183: a press and
                    // a release per notch, as the SDL input leg.
                    if *dy != 0 {
                        let key = if *dy > 0 { 184 } else { 183 };
                        self.key_transition(key, true, *time_ms, &mut requests);
                        self.key_transition(key, false, *time_ms, &mut requests);
                    }
                }
                HostEvent::DropFile { name, bytes } => {
                    client_services::<G>(&mut self.client_host)
                        .host
                        .files
                        .insert(name.clone(), bytes.clone());
                }
                HostEvent::StoragePersistence {
                    persistent,
                    usage_bytes,
                    quota_bytes,
                } => {
                    let line = persistence_line(*persistent, *usage_bytes, *quota_bytes);
                    self.console_reply(&line, &mut requests);
                }
                _ => {}
            }
        }
        for snapshot in &frame.controllers {
            if let Some(prev) = prev_controllers.get(&snapshot.id) {
                for key in controller_key_events(prev, snapshot, now_ms as u32) {
                    let effects = self.client_host.state.core.key_event(
                        i32::from(key.key),
                        key.down,
                        key.time_ms,
                    );
                    self.settle_effects(effects, &mut requests);
                }
            }
            prev_controllers.insert(snapshot.id, *snapshot);
            if snapshot.connected {
                for axis in 0..4 {
                    self.client_host
                        .state
                        .core
                        .joystick_event(axis, i32::from(snapshot.axes[axis as usize]));
                }
            }
        }

        if self.pending_qkey_draws {
            self.pending_qkey_draws = false;
            // CL_GenerateQKey after renderer init: a fresh
            // home draws 2048 Com_RandomBytes from the
            // seeded stream and persists them. An existing
            // valid qkey draws nothing.
            let existing = client_services::<G>(&mut self.client_host)
                .host
                .read_named("qkey")
                .is_some_and(|bytes| bytes.len() == 2048);
            if !existing {
                let host = &mut client_services::<G>(&mut self.client_host).host;
                let bytes: Vec<u8> = (0..2048).map(|_| (host.rand_next() % 256) as u8).collect();
                host.files.insert(String::from("qkey"), bytes.clone());
                let write = self.storage_request(StorageRequest {
                    id: 0,
                    kind: StorageKind::Write,
                    class: StorageClass::UserState,
                    durability: StorageDurability::Flush,
                    path: String::from("qkey"),
                    bytes,
                    expected_checksum: None,
                });
                requests.push(write);
            }
        }
        self.collect_loopback_packets(now_ms, &mut requests);
        if self.server_running {
            // SV_SendQueuedPackets in frame pacing, before
            // EventLoop1: rate-paced fragments queued by
            // the last tick send now and the client reader
            // drains them in this loop.
            composition_engine(&mut self.server_host).clock_ms = now_ms;
            if let Err(fault) = self.server_host.send_queued_entry() {
                Self::log_req(
                    &mut requests,
                    alloc::format!("raw server: send queued fault {fault:?}"),
                );
            }
            self.collect_server_packets(now_ms, &mut requests);
        }
        self.settle_local_server();
        self.settle_pause();
        // EventLoop1, then first Cbuf_Execute pass.
        self.event_loop(now_ms, &mut requests);
        self.settle_commands_pass(now_ms, &mut requests);
        self.collect_loopback_packets(now_ms, &mut requests);
        let mut second_pass_done = false;
        if self.demo_feed.is_none()
            && !self.server_running
            && !self.loopback_connected
            && !self.command_pack_deferred
        {
            self.settle_commands_pass(now_ms, &mut requests);
            self.collect_loopback_packets(now_ms, &mut requests);
            second_pass_done = true;
        }
        self.save_config(&mut requests);
        self.drain_harness(&mut requests);
        // Engine legs settle against live subsystems. The
        // closure borrows composition fields disjointly
        // through raw split: server and client clocks,
        // filesystem mount count, botlib selection fault.
        let botlib = self.botlib;
        let mut server_msec = 0i64;
        let mut client_msec = 0i64;
        let outcome = if !self.initialized {
            self.initialized = true;
            let mut subs = |leg: &StepLeg| -> Result<(), EngineFault> {
                if matches!(leg, StepLeg::InitServer) && botlib == BotlibSelection::C {
                    return Err(EngineFault::fatal(
                        "C botlib escape hatch cannot link into the raw module",
                    ));
                }
                Ok(())
            };
            self.wiring.init(now_ms, &mut subs)
        } else {
            let mut subs = |leg: &StepLeg| -> Result<(), EngineFault> {
                match leg {
                    StepLeg::StepServer { msec } => server_msec += i64::from(*msec),
                    StepLeg::StepClient { msec } => client_msec += i64::from(*msec),
                    _ => {}
                }
                Ok(())
            };
            let mut timed = frame.clone();
            timed.now_ms = now_ms as u32;
            // Com_ModifyMsec facts: the step's game time is
            // the time since the last one unless fixedtime
            // says otherwise.
            let facts = StepFacts {
                timing: TimingConfig {
                    server_running: self.server_running,
                    fixed_time_ms: self.fixedtime_ms,
                    ..TimingConfig::default()
                },
                ..StepFacts::default()
            };
            let (outcome, _rest, _req) = settle_frame(&mut self.wiring, &timed, facts, &mut subs);
            outcome
        };
        self.server_msec_total += server_msec;
        self.client_msec_total += client_msec;
        // Server clocks advance only in tick_clocks inside
        // frame_entry. Advancing them here too doubled
        // map time per tick (100 ms at sv_fps 20).
        requests.extend(wiring_requests(&outcome));

        // Audio DMA settlement: mixer paints the ring from
        // the host DMA position; painted frames submit as
        // interleaved i16. AVI audio legs ride the same
        // painted bytes when recording.
        if self.audio_open.is_some() {
            // Background track streams into raw stream 0
            // before the DMA paint, intro then loop.
            client_services::<G>(&mut self.client_host).feed_background(&MixSettings::default());
            let mut avi_pcm: Vec<u8> = Vec::new();
            let recording = client_services_ref::<G>(&self.client_host)
                .host
                .avi
                .recording();
            let report = client_services::<G>(&mut self.client_host).mixer.step_dma(
                now_ms,
                self.dma_pos_samples,
                None,
                &MixSettings::default(),
                &mut self.dma_ring,
                if recording { Some(&mut avi_pcm) } else { None },
                false,
            );
            if report.frames_mixed > 0 {
                // The whole repaint, at its place in the
                // ring: it overlaps the last one and must
                // replace it.
                let submit_frames = report.frames_mixed;
                let ring_frame = report.painted_from.max(0) as usize % DMA_RING_FRAMES;
                let frame_bytes = usize::from(DMA_CHANNELS) * 2;
                let start = ring_frame * frame_bytes;
                let mut samples = Vec::with_capacity(submit_frames * 2);
                for i in 0..submit_frames {
                    let at = (start + i * frame_bytes) % self.dma_ring.len();
                    for ch in 0..2 {
                        let lo = self.dma_ring[(at + ch * 2) % self.dma_ring.len()];
                        let hi = self.dma_ring[(at + ch * 2 + 1) % self.dma_ring.len()];
                        samples.push(i16::from_le_bytes([lo, hi]));
                    }
                }
                requests.push(HostRequest::SubmitAudio {
                    ring_frame: ring_frame as u32,
                    samples,
                });
            }
            if !avi_pcm.is_empty()
                && let Some(handle) = client_services::<G>(&mut self.client_host).host.avi_handle
            {
                let legs = client_services::<G>(&mut self.client_host)
                    .host
                    .avi
                    .write_audio(handle, &avi_pcm);
                let mut id = self.storage_next_id;
                client_services::<G>(&mut self.client_host)
                    .host
                    .settle_avi_legs(legs, &mut id);
                self.storage_next_id = id;
            }
        }

        if !second_pass_done {
            self.collect_loopback_packets(now_ms, &mut requests);
        }
        let msec = outcome.msec;
        self.settle_demo(now_ms, &mut requests, second_pass_done, msec);
        self.settle_loopback(
            now_ms,
            &mut requests,
            second_pass_done,
            !second_pass_done,
            msec,
        );
        self.drain_harness(&mut requests);
        // Renderer frame settlement: begin, gamma values,
        // present. Scene submission (cgame traps) is the
        // guest-host remainder named in the module doc.
        if !self.gl_lost
            && client_services::<G>(&mut self.client_host)
                .renderer
                .is_some()
        {
            {
                let services = client_services::<G>(&mut self.client_host);
                let renderer = services.renderer.as_mut().expect("checked");
                renderer.begin_frame(&mut services.host);
            }
            // Menu draw leg: UI_REFRESH between begin and
            // end frame, where CL_DrawScreen settles it in
            // the product. Trap settlement draws through
            // the composed renderer.
            // Harness scene drawn instead of cgame/UI, in
            // harness builds only (cl_harness.c contract).
            #[cfg(feature = "harness")]
            let scene_drawn = self.draw_harness_scene_leg(&mut requests);
            #[cfg(not(feature = "harness"))]
            let scene_drawn = false;
            // A menu the player opened in a session draws over
            // the game (SCR_DrawScreenField).
            let menu_over_game = self.client_host.state.core.input.catcher & KEYCATCH_UI != 0;
            if !scene_drawn
                && self.ui_menu_active
                && (menu_over_game || (self.demo_feed.is_none() && !self.loopback_connected))
            {
                self.stage_ui_loader();
                if let Ok(step) = self.client_host.shell_frame_step(now_ms) {
                    self.settle_shell_step_collect(step);
                }
            }
            self.draw_console_notify(now_ms, msec);
            let gamma = runtime::render::gamma_postprocess(
                self.render_config.gamma,
                self.render_config.intensity,
            );
            requests.push(HostRequest::Gamma {
                exponent: gamma.exponent,
                intensity: gamma.intensity,
                enabled: gamma.enabled,
            });
            let services = client_services::<G>(&mut self.client_host);
            if let Some(renderer) = services.renderer.as_mut() {
                renderer.end_frame(&mut services.host);
            }
        }

        // Mumble offer settlement.
        if let Some(values) = self.mumble.values(self.view_origin, self.view_angles) {
            requests.push(HostRequest::MumbleValues {
                version: values.version,
                avatar_position: values.avatar_position,
                avatar_front: values.avatar_front,
                avatar_top: values.avatar_top,
                camera_position: values.camera_position,
                camera_front: values.camera_front,
                camera_top: values.camera_top,
                suppress_voip_capture: self.mumble.suppresses_voip_capture(),
            });
        }

        // Host-side requests accumulated during settlement
        // (render logs, writes, AVI legs, Present) join in
        // order, with storage ids assigned here so pending
        // tracking sees every request.
        let host_requests: Vec<HostRequest> =
            core::mem::take(&mut client_services::<G>(&mut self.client_host).host.requests);
        for request in host_requests {
            match request {
                HostRequest::Storage(req) if req.id == 0 => {
                    let assigned = self.storage_request(req);
                    requests.push(assigned);
                }
                other => requests.push(other),
            }
        }
        self.settle_mouse_grab(&mut requests);
        (outcome.settled.len(), requests)
    }

    /// IN_Frame (sdl_input.c) in windowed mode: the cursor is
    /// hidden unless the console is down or a map is loading
    /// (neither disconnected nor active). Before the UI loads
    /// nothing takes input, so nothing changes. Unlike it, a
    /// menu does not take the mouse (pointer lock): the menu
    /// cursor follows the pointer, and a browser's Escape,
    /// which ends a lock, then reaches the menu at once. A
    /// change asks the host for both; the browser grants the
    /// lock only inside a user gesture, so the shell holds the
    /// request until the next press on the canvas.
    fn settle_mouse_grab(&mut self, requests: &mut Vec<HostRequest>) {
        use runtime::client::SessionState;
        const KEYCATCH_CONSOLE: i32 = 1;
        let core = &self.client_host.state.core;
        let loading = !matches!(
            core.state,
            SessionState::Disconnected | SessionState::Active | SessionState::Demo
        );
        let started = self.ui_menu_active || core.state != SessionState::Disconnected;
        let hide = started && core.input.catcher & KEYCATCH_CONSOLE == 0 && !loading;
        let lock = hide && core.input.catcher & KEYCATCH_UI == 0;
        if self.mouse_grabbed == Some((hide, lock)) {
            return;
        }
        self.mouse_grabbed = Some((hide, lock));
        requests.push(HostRequest::SetCursor {
            cursor: if hide {
                CursorShape::None
            } else {
                CursorShape::Default
            },
        });
        requests.push(HostRequest::SetPointerLock { locked: lock });
    }

    /// Host DMA position report (played frames folded by
    /// the shell): composition stores dma_pos in samples,
    /// the exact mixer clock shape.
    pub fn note_dma_position(&mut self, dma_pos_samples: i32) {
        self.dma_pos_samples = dma_pos_samples;
    }

    /// Sync the server engine file cache from the client
    /// host cache and packs, so game and bot file legs
    /// read the same bytes cgame and UI traps read.
    pub fn sync_server_files(&mut self) {
        // Stamp gate: this runs on every client datagram,
        // and cloning plus remounting every pack per
        // packet dominated raw match wall time. The stamp
        // covers pack names and lengths, the checksum
        // feed, and content of small loose files the
        // server reads. Ledger and screenshot outputs are
        // excluded; the server never reads them.
        let stamp = {
            let host = &client_services::<G>(&mut self.client_host).host;
            let mut h = 0xcbf29ce484222325u64;
            let mut mix = |bytes: &[u8]| {
                for b in bytes {
                    h ^= u64::from(*b);
                    h = h.wrapping_mul(0x100000001b3);
                }
            };
            mix(&host.mounts.feed().to_le_bytes());
            for (name, source) in &host.packs {
                mix(name.as_bytes());
                let size = source.store.size(source.handle).unwrap_or(0);
                mix(&size.to_le_bytes());
            }
            for (name, bytes) in &host.files {
                if name.ends_with(".jsonl") || name.starts_with("screenshots/") {
                    continue;
                }
                mix(name.as_bytes());
                mix(&bytes.len().to_le_bytes());
                if !name.ends_with(".pk3") && bytes.len() <= 65536 {
                    mix(bytes);
                }
            }
            h
        };
        if stamp == self.server_files_stamp && self.server_files_stamp != 0 {
            composition_engine(&mut self.server_host).clock_ms =
                client_services::<G>(&mut self.client_host).host.clock_ms;
            return;
        }
        self.server_files_stamp = stamp;
        let host = &client_services::<G>(&mut self.client_host).host;
        let files = host.files.clone();
        // Pack-only server reads: the server mounts the same
        // packs over the shared stores, so game reads of files
        // that exist only inside a pack resolve. Server packs
        // mount under the client's checksum feed, or pure
        // checksums differ across the loopback seat.
        let packs = host.pack_snapshot(host.mounts.feed());
        let checksums = packs.pak_checksums();
        let engine = composition_engine(&mut self.server_host);
        engine.c_backend.files = files
            .iter()
            .filter(|(name, bytes)| !name.ends_with(".pk3") && bytes.len() <= 1048576)
            .map(|(name, bytes)| (name.clone(), bytes.clone()))
            .collect();
        engine.files = files;
        *engine.packs = packs;
        engine.checksums = checksums;
        engine.clock_ms = client_services::<G>(&mut self.client_host).host.clock_ms;
    }

    /// Load and init the cgame guest from cache or pack
    /// bytes (`vm/cgame.qvm`).
    pub fn init_cgame(&mut self) -> Result<usize, Fault> {
        let mut requests = Vec::new();
        let count = self.init_cgame_requests(&mut requests)?;
        client_services::<G>(&mut self.client_host)
            .host
            .requests
            .extend(requests);
        Ok(count)
    }

    fn init_cgame_requests(&mut self, requests: &mut Vec<HostRequest>) -> Result<usize, Fault> {
        // The UI guest stays loaded across the filesystem
        // restart that forgot which pack it came from. C loads
        // it again here (CL_FlushMemory); the pure report after
        // cgame init has to name its pack.
        client_services::<G>(&mut self.client_host)
            .host
            .touch_packed("vm/ui.qvm");
        self.stage_ui_loader();
        let step = self.client_host.begin_session()?;
        let count = step.effects.effects.len();
        self.settle_host_step(step, requests);
        // CL_InitCGame leaves the menu: clear the UI key
        // catcher so usercmds do not carry BUTTON_TALK
        // and freeze local movement.
        let now_ms = client_services::<G>(&mut self.client_host).host.clock_ms;
        self.set_catcher(0, now_ms as u32, requests);
        Ok(count)
    }

    pub fn draw_cgame(&mut self) -> Result<usize, Fault> {
        let step = self.client_host.draw_session(StereoEye::Center)?;
        Ok(step.effects.effects.len())
    }

    /// Stage the UI file-loader snapshot the shell entry
    /// reads through. The snapshot is cached and rebuilt
    /// only when the file cache shape changes, because
    /// UI_REFRESH settles every frame and cloning pack
    /// bytes per frame would dwarf the frame. Packs mount
    /// over the shared stores and directories: the snapshot copies the
    /// loose files only.
    fn stage_ui_loader(&mut self) {
        let host = &client_services_ref::<G>(&self.client_host).host;
        let stamp = (
            host.files.len(),
            host.packs.len(),
            host.files.values().map(Vec::len).sum::<usize>(),
        );
        if self.ui_snapshot_stamp != stamp
            || (self.ui_snapshot.is_none() && self.client_host.state.file_loader.is_none())
        {
            let snapshot = host.pack_snapshot(Mounts::default().feed());
            self.client_host.state.file_loader = Some(Box::new(snapshot));
            self.ui_snapshot = None;
            self.ui_snapshot_stamp = stamp;
        } else if self.client_host.state.file_loader.is_none()
            && let Some(snapshot) = self.ui_snapshot.take()
        {
            self.client_host.state.file_loader = Some(snapshot);
        }
    }

    /// Settle one shell entry's step: cinematic legs, then
    /// effects, then requests with the UI insert rule (an
    /// inserted or execute-now command runs before queued
    /// ones), as the legacy UI settlement did.
    fn settle_shell_step(&mut self, step: HostStep, requests: &mut Vec<HostRequest>) {
        let cin_requests = core::mem::take(&mut self.client_host.state.pending_cin_requests);
        client_services::<G>(&mut self.client_host)
            .host
            .settle_cin_requests_pub(cin_requests);
        self.settle_effects(step.effects, requests);
        for request in step.requests {
            match request {
                ClientRequest::RunCommand {
                    command,
                    insert,
                    execute_now,
                    ..
                } => {
                    let text = String::from_utf8_lossy(&command).into_owned();
                    if insert || execute_now {
                        let mut lines = split_commands(&text);
                        lines.append(&mut self.pending_commands);
                        self.pending_commands = lines;
                    } else {
                        self.queue_command(&text);
                    }
                }
                ClientRequest::LoadMap { mapname } => {
                    let map = String::from_utf8_lossy(&mapname).into_owned();
                    self.queue_command(&alloc::format!("map {map}"));
                }
                ClientRequest::LocalServer { start, mapname } => {
                    if start {
                        let map = String::from_utf8_lossy(&mapname).into_owned();
                        self.queue_command(&alloc::format!("map {map}"));
                    } else {
                        self.server_running = false;
                        self.loopback_connected = false;
                    }
                }
                ClientRequest::DropToMenu { reason } => {
                    Self::log_req(
                        requests,
                        alloc::format!("raw: drop to menu {}", String::from_utf8_lossy(&reason)),
                    );
                    self.demo_feed = None;
                }
                ClientRequest::RestartRenderer => self.reopen_renderer(requests, true),
                ClientRequest::RestartSound => {
                    client_services::<G>(&mut self.client_host)
                        .mixer
                        .flush_playback();
                    client_services::<G>(&mut self.client_host)
                        .mixer
                        .enable_session();
                }
            }
        }
    }

    fn settle_shell_step_collect(&mut self, step: HostStep) {
        let mut requests = Vec::new();
        self.settle_shell_step(step, &mut requests);
        client_services::<G>(&mut self.client_host)
            .host
            .requests
            .extend(requests);
    }

    fn set_active_menu(&mut self, menu: Menu) {
        self.stage_ui_loader();
        if let Ok(step) = self.client_host.set_active_menu(menu) {
            self.settle_shell_step_collect(step);
        }
    }

    fn shell_key_event(&mut self, key: i32, down: bool) {
        self.stage_ui_loader();
        let time_ms = client_services::<G>(&mut self.client_host).host.clock_ms;
        if let Ok(step) = self.client_host.key_event(KeyEvent { key, down, time_ms }) {
            self.settle_shell_step_collect(step);
        }
    }

    fn pointer_event(&mut self, dx: i32, dy: i32) {
        self.stage_ui_loader();
        if let Ok(step) = self.client_host.pointer_event(PointerEvent { dx, dy }) {
            self.settle_shell_step_collect(step);
        }
    }
}

impl runtime::script::FileLoader for CompositionHost {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        self.read_named(name)
    }
}

impl<G: Gpu + 'static> Subsystems for EngineComposition<G> {
    fn settle(&mut self, leg: &StepLeg) -> Result<(), EngineFault> {
        match leg {
            StepLeg::StepServer { msec } => {
                self.server_msec_total += i64::from(*msec);
            }
            StepLeg::StepClient { msec } => {
                self.client_msec_total += i64::from(*msec);
            }
            StepLeg::InitServer if self.botlib == BotlibSelection::C => {
                return Err(EngineFault::fatal(
                    "C botlib escape hatch cannot link into the raw module",
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{
        AudioOutputConfig, CanvasSize, GlCapabilities, HostEvent, KeyEvent, StorageClass,
        StorageCompletion, StorageDurability, StorageKind, StorageRequest, StorageValue,
    };
    use runtime::render::gpu::{
        AttribType, BlendFactor, BufferHandle, BufferKind, BufferUsage, ClearMask, CullSide,
        DepthFunc, DrawMode, GpuLimits, IndexKind, PixelFormat, ProgramHandle, ShaderHandle,
        ShaderStage, TexFilter, TexTarget, TexWrap, TextureHandle, UniformLoc, VaoHandle,
    };

    #[derive(Default)]
    struct StubGpu {
        next: u32,
        draws: u32,
    }
    impl StubGpu {
        fn handle(&mut self) -> u32 {
            self.next += 1;
            self.next
        }
    }
    impl Gpu for StubGpu {
        fn limits(&mut self) -> GpuLimits {
            GpuLimits::default()
        }
        fn get_error(&mut self) -> u32 {
            0
        }
        fn finish(&mut self) {}
        fn viewport(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}
        fn scissor(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}
        fn set_scissor_test(&mut self, _e: bool) {}
        fn clear_color(&mut self, _r: f32, _g: f32, _b: f32, _a: f32) {}
        fn clear_depth(&mut self, _d: f32) {}
        fn clear(&mut self, _m: ClearMask) {}
        fn set_depth_test(&mut self, _e: bool) {}
        fn set_depth_mask(&mut self, _w: bool) {}
        fn set_depth_func(&mut self, _f: DepthFunc) {}
        fn set_depth_range(&mut self, _n: f32, _f: f32) {}
        fn set_cull_face(&mut self, _e: bool) {}
        fn cull_side(&mut self, _s: CullSide) {}
        fn set_blend(&mut self, _e: bool) {}
        fn blend_func(&mut self, _s: BlendFactor, _d: BlendFactor) {}
        fn set_polygon_offset_fill(&mut self, _e: bool) {}
        fn polygon_offset(&mut self, _f: f32, _u: f32) {}
        fn color_mask(&mut self, _r: bool, _g: bool, _b: bool, _a: bool) {}
        fn create_shader(&mut self, _s: ShaderStage, _src: &str) -> Option<ShaderHandle> {
            Some(ShaderHandle(self.handle()))
        }
        fn delete_shader(&mut self, _s: ShaderHandle) {}
        fn create_program(&mut self) -> ProgramHandle {
            ProgramHandle(self.handle())
        }
        fn attach_shader(&mut self, _p: ProgramHandle, _s: ShaderHandle) {}
        fn detach_shader(&mut self, _p: ProgramHandle, _s: ShaderHandle) {}
        fn bind_attrib_location(&mut self, _p: ProgramHandle, _i: u32, _n: &str) {}
        fn link_program(&mut self, _p: ProgramHandle) -> bool {
            true
        }
        fn delete_program(&mut self, _p: ProgramHandle) {}
        fn use_program(&mut self, _p: ProgramHandle) {}
        fn uniform_location(&mut self, _p: ProgramHandle, _n: &str) -> UniformLoc {
            UniformLoc(0)
        }
        fn uniform_1i(&mut self, _l: UniformLoc, _v: i32) {}
        fn uniform_1f(&mut self, _l: UniformLoc, _v: f32) {}
        fn uniform_2f(&mut self, _l: UniformLoc, _v: [f32; 2]) {}
        fn uniform_3f(&mut self, _l: UniformLoc, _v: [f32; 3]) {}
        fn uniform_4f(&mut self, _l: UniformLoc, _v: [f32; 4]) {}
        fn uniform_1fv(&mut self, _l: UniformLoc, _v: &[f32]) {}
        fn uniform_mat4(&mut self, _l: UniformLoc, _m: &[f32; 16]) {}
        fn create_buffer(&mut self) -> BufferHandle {
            BufferHandle(self.handle())
        }
        fn delete_buffer(&mut self, _b: BufferHandle) {}
        fn bind_buffer(&mut self, _k: BufferKind, _b: BufferHandle) {}
        fn buffer_data(&mut self, _k: BufferKind, _b: &[u8], _u: BufferUsage) {}
        fn buffer_sub_data(&mut self, _k: BufferKind, _o: usize, _b: &[u8]) {}
        fn buffer_alloc(&mut self, _k: BufferKind, _s: usize, _u: BufferUsage) {}
        fn create_vao(&mut self) -> VaoHandle {
            VaoHandle(self.handle())
        }
        fn delete_vao(&mut self, _v: VaoHandle) {}
        fn bind_vao(&mut self, _v: VaoHandle) {}
        fn enable_vertex_attrib(&mut self, _i: u32) {}
        fn disable_vertex_attrib(&mut self, _i: u32) {}
        fn vertex_attrib_pointer(
            &mut self,
            _i: u32,
            _c: i32,
            _k: AttribType,
            _n: bool,
            _s: i32,
            _o: usize,
        ) {
        }
        fn create_texture(&mut self) -> TextureHandle {
            TextureHandle(self.handle())
        }
        fn delete_texture(&mut self, _t: TextureHandle) {}
        fn active_texture(&mut self, _u: u32) {}
        fn bind_texture(&mut self, _t: TexTarget, _x: TextureHandle) {}
        fn tex_image_2d(
            &mut self,
            _t: TexTarget,
            _l: i32,
            _f: PixelFormat,
            _w: i32,
            _h: i32,
            _p: Option<&[u8]>,
        ) {
        }
        fn tex_sub_image_2d(
            &mut self,
            _t: TexTarget,
            _l: i32,
            _x: i32,
            _y: i32,
            _w: i32,
            _h: i32,
            _f: PixelFormat,
            _p: &[u8],
        ) {
        }
        fn tex_filters(&mut self, _t: TexTarget, _a: TexFilter, _b: TexFilter) {}
        fn tex_wrap(&mut self, _t: TexTarget, _a: TexWrap, _b: TexWrap) {}
        fn tex_anisotropy(&mut self, _t: TexTarget, _l: f32) {}
        fn pixel_pack_alignment(&mut self, _a: i32) {}
        fn pixel_unpack_alignment(&mut self, _a: i32) {}
        fn draw_elements(&mut self, _m: DrawMode, _c: i32, _k: IndexKind, _o: usize) {
            self.draws += 1;
        }
        fn read_pixels_rgba(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) -> Vec<u8> {
            alloc::vec![0u8; (_w.max(0) * _h.max(0) * 4) as usize]
        }
    }

    fn gl_event() -> HostEvent {
        HostEvent::GlContextCreated {
            capabilities: GlCapabilities {
                version_major: 3,
                version_minor: 0,
                max_texture_size: 8192,
                max_texture_units: 16,
                anisotropic_filtering: false,
                float_color_buffer: false,
                depth_texture: false,
                extensions: Vec::new(),
            },
            canvas: CanvasSize {
                width: 640,
                height: 480,
                scale_milli: 1000,
            },
        }
    }

    #[test]
    fn closing_a_file_keeps_appends_still_pending() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let path = b"demos/a.dm_71".to_vec();
        let effects = Effects {
            effects: alloc::vec![
                Effect::FileCreate { path: path.clone() },
                Effect::FileAppend {
                    path: path.clone(),
                    bytes: b"head".to_vec()
                },
                Effect::FileAppend {
                    path: path.clone(),
                    bytes: b"tail".to_vec()
                },
                Effect::FileClose { path },
            ],
            ..Effects::default()
        };
        let mut requests = Vec::new();
        engine.settle_effects(effects, &mut requests);
        let Some(HostRequest::Storage(last)) = requests.last() else {
            panic!("close writes the file: {requests:?}");
        };
        assert_eq!(last.kind, StorageKind::Write);
        assert_eq!(last.bytes, b"headtail");
    }

    #[test]
    fn composition_settles_subsystems_live() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let frame = FrameInput {
            now_ms: 0,
            events: alloc::vec![
                gl_event(),
                HostEvent::AudioOutputOpened {
                    config: AudioOutputConfig {
                        sample_rate: 48000,
                        channels: 2,
                    },
                    latency_ms: 10,
                },
            ],
            ..FrameInput::default()
        };
        let (legs, _requests) = engine.step(&frame);
        assert!(legs > 20, "init legs settled: {legs}");
        assert!(
            client_services::<StubGpu>(&mut engine.client_host)
                .renderer
                .is_some(),
            "renderer opened on GL grant"
        );
        assert!(engine.audio_open.is_some());

        engine.mumble.enabled = true;
        let frame = FrameInput {
            now_ms: 50,
            events: alloc::vec![HostEvent::Key(KeyEvent {
                key: 65,
                down: true,
                repeat: false,
                time_ms: 50,
            })],
            ..FrameInput::default()
        };
        let (_legs, requests) = engine.step(&frame);
        assert!(engine.client_host.state.core.input.keys_down[65]);
        assert!(
            requests
                .iter()
                .any(|r| matches!(r, HostRequest::Gamma { .. })),
            "gamma values settle per frame: {requests:?}"
        );
        assert!(
            requests
                .iter()
                .any(|r| matches!(r, HostRequest::MumbleValues { .. })),
            "mumble offer settles when enabled"
        );
        assert!(
            requests.iter().any(|r| matches!(r, HostRequest::Present)),
            "present settles from renderer end_frame"
        );
    }

    fn logged(requests: &[HostRequest]) -> Vec<&str> {
        requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn storage_persistence_facts_reach_the_console() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let fact = |persistent, usage_bytes, quota_bytes| FrameInput {
            now_ms: 0,
            events: alloc::vec![HostEvent::StoragePersistence {
                persistent,
                usage_bytes,
                quota_bytes,
            }],
            ..FrameInput::default()
        };
        let (_legs, requests) = engine.step(&fact(false, 10, Some(1000)));
        let lines = logged(&requests);
        assert!(
            lines.contains(
                &"raw page: storage persistence denied; the browser may evict saved settings and cached packs (10 of 1000 bytes used)"
            ),
            "denial is said, with the quota picture: {lines:?}"
        );
        let (_legs, requests) = engine.step(&fact(true, 7, None));
        let lines = logged(&requests);
        assert!(
            lines.contains(&"raw page: storage is persistent (7 bytes used, quota unknown)"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_handle_that_is_not_a_pack_is_reported_and_released() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let shell = FakeShell::install(&mut engine);
        let HostRequest::Storage(request) = engine.storage_request(StorageRequest {
            id: 0,
            kind: StorageKind::Fetch,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
            expected_checksum: Some(String::from("1234")),
        }) else {
            unreachable!()
        };
        assert!(engine.pending_storage.contains_key(&request.id));
        let frame = FrameInput {
            now_ms: 0,
            storage: alloc::vec![StorageCompletion {
                id: request.id,
                result: Ok(shell.open(9, alloc::vec![7; 123])),
            }],
            ..FrameInput::default()
        };
        let (_legs, requests) = engine.step(&frame);
        assert!(
            !engine.pending_storage.contains_key(&request.id),
            "the fetch is settled"
        );
        assert!(
            logged(&requests)
                .iter()
                .any(|l| l.contains("baseoa/pak0.pk3") && l.contains("not a pack")),
            "{:?}",
            logged(&requests)
        );
        // The host keeps nothing open for it: a release goes
        // out, naming the same pack and checksum.
        assert!(
            requests.iter().any(|r| matches!(
                r,
                HostRequest::Storage(r)
                    if r.kind == StorageKind::ReleasePack
                        && r.path == "baseoa/pak0.pk3"
                        && r.expected_checksum.as_deref() == Some("1234")
            )),
            "{requests:?}"
        );
        assert!(
            client_services::<StubGpu>(&mut engine.client_host)
                .host
                .packs
                .is_empty()
        );
    }

    #[test]
    fn a_pack_answered_with_bytes_is_refused_not_held() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let HostRequest::Storage(request) = engine.storage_request(StorageRequest {
            id: 0,
            kind: StorageKind::Fetch,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
            expected_checksum: None,
        }) else {
            unreachable!()
        };
        let (_legs, requests) = engine.step(&FrameInput {
            storage: alloc::vec![StorageCompletion {
                id: request.id,
                result: Ok(StorageValue::Bytes(alloc::vec![1, 2, 3])),
            }],
            ..FrameInput::default()
        });
        assert!(
            logged(&requests)
                .iter()
                .any(|l| l.contains("instead of a pack handle")),
            "{:?}",
            logged(&requests)
        );
        let host = &client_services::<StubGpu>(&mut engine.client_host).host;
        assert!(host.packs.is_empty());
        assert!(!host.files.contains_key("baseoa/pak0.pk3"));
    }

    #[test]
    fn mounting_a_big_pack_reads_its_directory_only() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let shell = FakeShell::install(&mut engine);
        let HostRequest::Storage(request) = engine.storage_request(StorageRequest {
            id: 0,
            kind: StorageKind::Fetch,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
            expected_checksum: None,
        }) else {
            unreachable!()
        };
        let pack = stored_pack("vm/cgame.qvm", &alloc::vec![5u8; 3 << 20]);
        let total = pack.len();
        let value = shell.open(2, pack);
        engine.step(&FrameInput {
            storage: alloc::vec![StorageCompletion {
                id: request.id,
                result: Ok(value),
            }],
            ..FrameInput::default()
        });
        let host = &mut client_services::<StubGpu>(&mut engine.client_host).host;
        assert_eq!(host.packs.len(), 1, "the pack mounted");
        let read: usize = shell.reads.borrow().iter().sum();
        assert!(
            // The tail window (TAIL + 22) and the directory.
            read <= 65_557 + 4096 && read < total / 20,
            "mount read {read} of {total} bytes: {:?}",
            shell.reads.borrow()
        );
        // One entry reads its own bytes and nothing more.
        shell.reads.borrow_mut().clear();
        assert_eq!(host.read_named("vm/cgame.qvm").unwrap().len(), 3 << 20);
        assert!(shell.reads.borrow().iter().sum::<usize>() <= total);
    }

    /// Stored (method 0) zip with one entry. PackedFile checks
    /// that the two headers agree, not the CRC itself, so any
    /// number that differs between packs will do.
    fn stored_pack(name: &str, data: &[u8]) -> Vec<u8> {
        let crc = runtime::vfs::block_checksum(data.iter().copied());
        let mut out = Vec::new();
        // Local header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // method stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        let central = out.len() as u32;
        // Central directory record.
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // local header offset
        out.extend_from_slice(name.as_bytes());
        let central_len = out.len() as u32 - central;
        // End record.
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&central_len.to_le_bytes());
        out.extend_from_slice(&central.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// A fake shell behind `storage.read_range`: packs by
    /// handle, with a log of every read the engine made.
    #[derive(Clone, Default)]
    struct FakeShell {
        packs: Rc<core::cell::RefCell<BTreeMap<u32, Vec<u8>>>>,
        reads: Rc<core::cell::RefCell<Vec<usize>>>,
    }

    impl crate::pack_imports::ReadRange for FakeShell {
        fn read_range(&self, handle: u32, offset: u64, dst: &mut [u8]) -> i32 {
            let packs = self.packs.borrow();
            let Some(bytes) = packs.get(&handle) else {
                return crate::pack_imports::READ_BAD_HANDLE;
            };
            let at = offset as usize;
            if at > bytes.len() {
                return crate::pack_imports::READ_OUT_OF_RANGE;
            }
            let n = dst.len().min(bytes.len() - at);
            dst[..n].copy_from_slice(&bytes[at..at + n]);
            self.reads.borrow_mut().push(n);
            n as i32
        }
    }

    impl FakeShell {
        /// The shell the engine's client host reads through.
        fn install(engine: &mut EngineComposition<StubGpu>) -> Self {
            let shell = Self::default();
            client_services::<StubGpu>(&mut engine.client_host)
                .host
                .range = Rc::new(crate::pack_imports::RangeStore::new(
                Box::new(shell.clone()) as Box<dyn crate::pack_imports::ReadRange>,
            ));
            shell
        }

        /// A pack the shell opened: the `Pack` answer for it.
        fn open(&self, handle: u32, bytes: Vec<u8>) -> StorageValue {
            let size_bytes = bytes.len() as u64;
            self.packs.borrow_mut().insert(handle, bytes);
            StorageValue::Pack {
                handle,
                size_bytes,
                persisted: true,
            }
        }
    }

    #[test]
    fn storage_completion_lands_in_cache_and_mounts_pack() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let shell = FakeShell::install(&mut engine);
        let request = engine.storage_request(StorageRequest {
            id: 0,
            kind: StorageKind::Fetch,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
            expected_checksum: None,
        });
        let id = match request {
            HostRequest::Storage(r) => r.id,
            _ => panic!("storage request"),
        };
        let pack = stored_pack("vm/cgame.qvm", b"guest-bytes");
        let frame = FrameInput {
            now_ms: 16,
            storage: alloc::vec![StorageCompletion {
                id,
                result: Ok(shell.open(3, pack.clone())),
            }],
            ..FrameInput::default()
        };
        engine.step(&frame);
        // Held once, in the pack store; not a loose entry.
        let host = &client_services::<StubGpu>(&mut engine.client_host).host;
        let source = &host.packs["baseoa/pak0.pk3"];
        assert_eq!(
            runtime::vfs::read_vec(&*source.store, source.handle, 0, pack.len()).unwrap(),
            pack
        );
        assert!(!host.files.contains_key("baseoa/pak0.pk3"));
        assert!(Rc::ptr_eq(
            &source.pack,
            &host.pack_sources.values().next().unwrap().pack
        ));
        assert_eq!(
            client_services::<StubGpu>(&mut engine.client_host)
                .host
                .mounts
                .summaries()
                .count(),
            1
        );
        // Real pack read through PackedFile supply.
        assert_eq!(
            client_services::<StubGpu>(&mut engine.client_host)
                .host
                .read_named("vm/cgame.qvm")
                .as_deref(),
            Some(&b"guest-bytes"[..])
        );
        // The completed fetch settled; the flip-page pack
        // leg's own fetches are the pending remainder.
        // And the saved config's read.
        assert_eq!(engine.pending_storage.len(), boot_packs().len() + 1);
        assert!(engine.packs_requested);
        assert!(!engine.ui_menu_active);
    }

    /// Smallest UI guest: `const 6; leave 0`, so every entry
    /// answers 6, the version `UI_GETAPIVERSION` must report.
    #[cfg(any(feature = "push-cube", feature = "legacy-qvm"))]
    fn ui_guest_image() -> Vec<u8> {
        let code: [u8; 10] = [8, 6, 0, 0, 0, 4, 0, 0, 0, 0];
        let code_len = code.len() as i32;
        let header = [0x1272_1444, 2, 64, code_len, 64 + code_len, 0, 0, 1 << 16];
        let mut image: Vec<u8> = header.iter().flat_map(|w: &i32| w.to_le_bytes()).collect();
        image.resize(64, 0);
        image.extend_from_slice(&code);
        image
    }

    // Needs a composed game with a menu leg; the no-game
    // build fetches no packs and loads no menu (S5, #213).
    #[cfg(any(feature = "push-cube", feature = "legacy-qvm"))]
    #[test]
    fn menu_waits_until_every_pack_fetch_settles() {
        use crate::contract::StorageError;
        // Menu shaders bind their images when the UI loads, so
        // a UI loaded before the texture packs stays white.
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let shell = FakeShell::install(&mut engine);
        let (_legs, requests) = engine.step(&FrameInput {
            events: alloc::vec![gl_event()],
            ..FrameInput::default()
        });
        let mut fetches: Vec<u64> = requests
            .iter()
            .filter_map(|request| match request {
                HostRequest::Storage(r) if r.kind == StorageKind::Fetch => Some(r.id),
                _ => None,
            })
            .collect();
        assert_eq!(fetches.len(), boot_packs().len());
        let settle = |engine: &mut EngineComposition<StubGpu>, id, result| {
            engine.step(&FrameInput {
                storage: alloc::vec![StorageCompletion { id, result }],
                ..FrameInput::default()
            });
        };
        let last = fetches.pop().unwrap();
        // The UI pack lands first, then a refused fetch, then
        // the rest: the UI is readable throughout, and waits.
        let ui_pack = stored_pack("vm/ui.qvm", &ui_guest_image());
        settle(&mut engine, fetches.remove(0), Ok(shell.open(1, ui_pack)));
        settle(
            &mut engine,
            fetches.remove(0),
            Err(StorageError::HttpStatus(404)),
        );
        for id in fetches {
            assert!(!engine.ui_menu_active && !engine.ui_menu_failed);
            let pack = stored_pack("textures/a.tga", &id.to_le_bytes());
            settle(&mut engine, id, Ok(shell.open(10 + id as u32, pack)));
        }
        assert!(
            client_services::<StubGpu>(&mut engine.client_host)
                .host
                .read_named("vm/ui.qvm")
                .is_some()
        );
        assert!(
            client_services::<StubGpu>(&mut engine.client_host)
                .renderer
                .is_some()
        );
        assert!(!engine.ui_menu_active && !engine.ui_menu_failed);
        // One reopen for the whole set, not one per pack: a
        // reopen in between warns of images still to come.
        assert!(engine.renderer_stale);
        // A failed fetch settles too: a missing pack must not
        // hold the menu back for good.
        settle(&mut engine, last, Err(StorageError::Network));
        assert!(engine.ui_menu_active && !engine.renderer_stale);
    }

    #[test]
    fn pack_snapshots_share_bytes() {
        // UI and server snapshots mount the same packs: one
        // store entry and one central directory per pack,
        // never a copy or a parse per mount table.
        let mut host = CompositionHost::default();
        let pack = stored_pack("vm/ui.qvm", b"ui-bytes");
        host.mount_pack_bytes("baseoa/pak0.pk3", &pack);
        host.restart_packs(7);
        let snapshot = host.pack_snapshot(host.mounts.feed());
        let mut snapshot = snapshot;
        assert_eq!(
            snapshot.read_named("vm/ui.qvm").as_deref(),
            Some(&b"ui-bytes"[..])
        );
        assert!(Rc::ptr_eq(
            &host.packs["baseoa/pak0.pk3"].pack,
            &snapshot.packs["baseoa/pak0.pk3"].pack
        ));
        // Host and snapshot each: path entry, mount entry, mount table.
        assert_eq!(Rc::strong_count(&host.packs["baseoa/pak0.pk3"].pack), 6);
    }

    /// A zip of stored entries, as large as its entries.
    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, data) in entries {
            let crc = runtime::vfs::block_checksum(data.iter().copied());
            let header = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            directory.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            directory.extend_from_slice(&crc.to_le_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&[0; 12]);
            directory.extend_from_slice(&header.to_le_bytes());
            directory.extend_from_slice(name.as_bytes());
        }
        let start = out.len() as u32;
        out.extend_from_slice(&directory);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out
    }

    /// Two 3 MiB fillers around three small entries: about
    /// 6 MiB, so a read of the whole shows in the counters.
    fn multi_megabyte_pack() -> Vec<u8> {
        let filler = alloc::vec![0xa5u8; 3 << 20];
        stored_zip(&[
            ("fill/first.bin", &filler),
            ("vm/ui.qvm", b"ui-bytes"),
            ("scripts/a.shader", b"white { }"),
            ("fill/second.bin", &filler),
            ("vm/cgame.qvm", b"cgame-bytes"),
        ])
    }

    /// Mounting, existence, pure checksums, restart, snapshots
    /// and entry reads never read a whole pack: the counters
    /// of the store answer, against a pack of several MiB.
    #[test]
    fn pack_operations_never_read_a_whole_pack() {
        use runtime::vfs::{Directory, TAIL};
        let pack = multi_megabyte_pack();
        assert!(pack.len() > 6 << 20);
        let mut host = CompositionHost::default();
        host.mounts.clear(11);
        host.memory.reset_stats();
        let handle_bytes = host.memory.stats();
        assert_eq!(handle_bytes.bytes, 0);
        // Mount: the end of the file and the directory only.
        assert!(host.mount_pack_bytes("baseoa/pak0.pk3", &pack).is_some());
        let mounted = host.memory.stats();
        let directory_length = {
            let at = pack.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
            let end = &pack[at..];
            u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64
        };
        assert_eq!(mounted.reads, 2);
        assert!(mounted.longest <= (TAIL + 22) as u64, "{mounted:?}");
        assert!(mounted.bytes <= (TAIL + 22) as u64 + directory_length);
        assert!(mounted.bytes < 128 << 10, "{mounted:?}");

        // file_exists: the directory alone, no read at all.
        assert!(host.exists_named("vm/ui.qvm"));
        assert!(host.exists_named("baseoa/scripts/A.shader"));
        assert!(!host.exists_named("vm/missing.qvm"));
        assert!(RenderHost::file_exists(&mut host, "vm/cgame.qvm"));
        assert_eq!(host.memory.stats(), mounted);

        // Pure checksums: the same numbers as a parse of the whole
        // file, from the directory read at mount.
        let reference = {
            let tail = &pack[pack.len() - (TAIL + 22)..];
            let directory = Directory::locate(tail, pack.len() as u32).unwrap();
            let records = &pack[directory.offset as usize..][..directory.length as usize];
            Pack::new(&directory, records, 11)
        };
        let mut expected = Mounts::default();
        expected.clear(11);
        expected.mount_pack(MountId(1), b"baseoa", b"pak0.pk3", reference);
        assert_eq!(host.mounts.loaded_checksums(), expected.loaded_checksums());
        assert_eq!(
            host.mounts.loaded_pure_checksums(),
            expected.loaded_pure_checksums()
        );
        assert_eq!(host.memory.stats(), mounted);

        // restart_packs: remount under a new feed, no read, and the
        // pure checksum follows the feed.
        host.restart_packs(222);
        assert_eq!(host.memory.stats(), mounted);
        assert_ne!(
            host.mounts.loaded_pure_checksums(),
            expected.loaded_pure_checksums()
        );
        expected.clear(222);
        let again = host.packs["baseoa/pak0.pk3"].pack.clone();
        expected.mount_pack(MountId(1), b"baseoa", b"pak0.pk3", again);
        assert_eq!(
            host.mounts.loaded_pure_checksums(),
            expected.loaded_pure_checksums()
        );
        assert_eq!(host.mounts.loaded_checksums(), expected.loaded_checksums());

        // pack_snapshot: no read, and the same directory.
        let mut snapshot = host.pack_snapshot(host.mounts.feed());
        assert_eq!(host.memory.stats(), mounted);
        assert!(Rc::ptr_eq(
            &host.packs["baseoa/pak0.pk3"].pack,
            &snapshot.packs["baseoa/pak0.pk3"].pack
        ));
        assert_eq!(
            snapshot.mounts.loaded_pure_checksums(),
            host.mounts.loaded_pure_checksums()
        );

        // Single-entry reads, from the host and from the snapshot:
        // the entry's header and data, never more than a part.
        host.memory.reset_stats();
        assert_eq!(
            host.read_named("vm/ui.qvm").as_deref(),
            Some(&b"ui-bytes"[..])
        );
        assert_eq!(
            snapshot.read_named("vm/cgame.qvm").as_deref(),
            Some(&b"cgame-bytes"[..])
        );
        let read = host.memory.stats();
        assert!(read.longest <= u64::from(runtime::vfs::PART), "{read:?}");
        assert!(read.bytes < 4096, "{read:?}");
    }

    /// The three failures of a range read, through the engine.
    #[test]
    fn pack_read_faults_fail_the_read_not_the_engine() {
        use runtime::vfs::PackReadError;
        let pack = multi_megabyte_pack();
        // Bad handle: a released pack cannot be read, and a handle
        // the store never issued does not mount.
        let mut host = CompositionHost::default();
        host.mount_pack_bytes("baseoa/pak0.pk3", &pack).unwrap();
        let handle = host.packs["baseoa/pak0.pk3"].handle;
        assert!(host.read_named("vm/ui.qvm").is_some());
        host.memory.release(handle);
        assert_eq!(host.read_named("vm/ui.qvm"), None);
        let store: Rc<dyn PackStore> = host.memory.clone();
        assert!(
            host.mount_pack("baseoa/pak9.pk3", store, PackHandle(77))
                .is_none()
        );
        // Out of range and I/O: the entry read fails once and the
        // next read works. Reads 0 and 1 are the mount's.
        for error in [PackReadError::OutOfRange, PackReadError::Io] {
            let mut host = CompositionHost::default();
            host.mount_pack_bytes("baseoa/pak0.pk3", &pack).unwrap();
            host.memory.fail_read(0, error);
            assert_eq!(host.read_named("vm/ui.qvm"), None, "{error:?}");
            assert_eq!(
                host.read_named("vm/ui.qvm").as_deref(),
                Some(&b"ui-bytes"[..])
            );
        }
        // A failure while the directory is read: not mounted, and
        // a retry mounts.
        for (after, error) in [(0, PackReadError::Io), (1, PackReadError::OutOfRange)] {
            let mut host = CompositionHost::default();
            host.memory.fail_read(after, error);
            assert!(host.mount_pack_bytes("baseoa/pak0.pk3", &pack).is_none());
            assert!(host.packs.is_empty());
            assert!(host.mount_pack_bytes("baseoa/pak0.pk3", &pack).is_some());
        }
    }

    #[test]
    fn pack_listing_finds_shader_scripts() {
        let mut host = CompositionHost::default();
        let pack = stored_pack("scripts/test.shader", b"white { }");
        assert!(host.mount_pack_bytes("baseoa/pak0.pk3", &pack).is_some());
        assert_eq!(
            host.list_named("scripts", ".shader"),
            alloc::vec![String::from("test.shader")]
        );
    }

    #[test]
    fn pure_report_names_referenced_packs_under_feed() {
        // FS_Restart(feed) remounts, reads mark references,
        // and the proof folds feed with the general list.
        // A different feed must change every pure checksum:
        // that is what keeps reports from being reused
        // across server generations.
        let mut host = CompositionHost::default();
        let pack = stored_pack("vm/cgame.qvm", b"guest-bytes");
        host.mount_pack_bytes("baseoa/pak0.pk3", &pack);
        host.restart_packs(111);
        assert!(host.read_named("vm/cgame.qvm").is_some());
        let first = host.mounts.proof();
        let general = host.mounts.referenced_pure_checksums();
        assert_eq!(general.len(), 1);
        let cgame = host.mounts.pure_checksum_of(b"vm/cgame.qvm").unwrap();
        assert_eq!(general[0], cgame);
        let checksums = host.pak_checksums();
        assert_eq!(
            checksums.loaded_pure,
            alloc::format!("{} ", cgame as i32).into_bytes()
        );
        host.restart_packs(222);
        assert!(host.read_named("vm/cgame.qvm").is_some());
        assert_ne!(host.mounts.proof(), first);
        // Unreferenced after restart until read again.
        host.restart_packs(222);
        assert!(host.mounts.referenced_pure_checksums().is_empty());
    }

    #[test]
    fn pure_report_after_a_restart_needs_both_modules_named() {
        use runtime::server::{Expectation, Purity, judge_purity};
        let mut host = CompositionHost::default();
        for (path, name) in [
            ("baseoa/pak0.pk3", "vm/cgame.qvm"),
            ("baseoa/pak1.pk3", "vm/ui.qvm"),
        ] {
            host.mount_pack_bytes(path, &stored_pack(name, name.as_bytes()));
        }
        // The menu ran before the server restarted the packs.
        assert!(host.read_named("vm/ui.qvm").is_some());
        host.restart_packs(111);
        let judged = |host: &CompositionHost| {
            let facts = host.pak_facts();
            let report = [&b"500 "[..], &facts.referenced_pure_report].concat();
            let words: Vec<&[u8]> = report
                .split(|b| *b == b' ')
                .filter(|word| !word.is_empty())
                .collect();
            judge_purity(
                &words,
                &Expectation {
                    game: facts.cgame_pure_checksum.zip(facts.ui_pure_checksum),
                    loaded: &host.pak_checksums().loaded_pure,
                    feed: 111,
                    feed_server_id: 500,
                },
            )
        };
        assert_eq!(judged(&host), Purity::Unpure);
        host.touch_packed("vm/ui.qvm");
        // Without the cgame checksum: still dropped.
        assert_eq!(judged(&host), Purity::Unpure);
        assert!(host.read_named("vm/cgame.qvm").is_some());
        assert_eq!(judged(&host), Purity::Authentic);
    }

    #[test]
    fn jpeg_encode_and_voip_capture_settle() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let rgb = alloc::vec![128u8; 8 * 8 * 3];
        let encoded = {
            use runtime::render::host::Host as _;
            client_services::<StubGpu>(&mut engine.client_host)
                .host
                .encode_jpeg(90, 8, 8, &rgb)
        };
        assert_eq!(&encoded[..2], &[0xff, 0xd8], "JPEG SOI");
        assert_eq!(&encoded[encoded.len() - 2..], &[0xff, 0xd9], "JPEG EOI");

        // Capture frames encode into VoIP packets.
        let frame = FrameInput {
            now_ms: 0,
            events: alloc::vec![
                HostEvent::AudioCaptureStarted {
                    sample_rate: 48000,
                    channels: 1,
                },
                HostEvent::AudioCaptureFrames {
                    samples: alloc::vec![4000i16; 2880],
                    sample_rate: 48000,
                    channels: 1,
                    time_ms: 0,
                },
            ],
            ..FrameInput::default()
        };
        engine.step(&frame);
        assert_eq!(engine.voip_packets.len(), 1);
        assert_eq!(engine.voip_packets[0].frames, 3);
        assert!(!engine.voip_packets[0].data.is_empty());
    }

    /// The QVM adapter's capability decode settles on the same
    /// `GuestServices` bodies a native game reaches (#127 review 1,
    /// B1): cvar and scene traps go through `CgameDispatch` over the
    /// composed client state, and land in the native_* bodies (the
    /// scene counter and the cvar store); the CG_CM_* legacy set
    /// stays trap-shaped on the services.
    #[cfg(feature = "legacy-qvm")]
    #[test]
    fn guest_service_traps_settle_scene_and_cvars() {
        use runtime::client_game::{CgameDispatch, CgameTrapSink as _};
        use runtime::engine::client::services::RetainedServices as _;
        use runtime::guest::{GuestAccess, Trap};
        #[derive(Default)]
        struct Guest(Vec<u8>);
        impl GuestAccess for Guest {
            fn size(&self) -> u32 {
                self.0.len() as u32
            }
            fn byte(&self, address: u32) -> u8 {
                self.0[(address as usize) & (self.0.len() - 1)]
            }
            fn set_byte(&mut self, address: u32, value: u8) {
                let at = (address as usize) & (self.0.len() - 1);
                self.0[at] = value;
            }
            fn data_mut(&mut self) -> &mut [u8] {
                &mut self.0
            }
            fn data(&self) -> &[u8] {
                &self.0
            }
        }
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        // Open the renderer through a GL grant.
        let frame = FrameInput {
            now_ms: 0,
            events: alloc::vec![gl_event()],
            ..FrameInput::default()
        };
        engine.step(&frame);
        let mut guest = Guest(alloc::vec![0u8; 65536]);
        // Cvar register: copy at 1024, name at 2048,
        // default at 3072.
        guest.0[2048..2055].copy_from_slice(b"cg_test");
        guest.0[3072..3074].copy_from_slice(b"42");
        let decode = |engine: &mut EngineComposition<StubGpu>, trap: &Trap, guest: &mut Guest| {
            let mut transcript = runtime::observe::Record::default();
            let screen_facts = engine.client_host.state.screen_facts;
            let mut sink = CgameDispatch {
                state: &mut engine.client_host.state,
                transcript: &mut transcript,
                frame: Default::default(),
                screen_facts,
                pending_screen: Vec::new(),
                pending_trap: None,
            };
            sink.dispatch(trap, guest).expect("capability trap")
        };
        let trap = Trap::new(3, &[1024, 2048, 3072, 0]);
        decode(&mut engine, &trap, &mut guest);
        assert_eq!(guest.word(1024 + 12), 42, "guest cvar integer");
        assert_eq!(
            client_services::<StubGpu>(&mut engine.client_host)
                .cvars
                .integer(b"cg_test"),
            42,
            "registered in the services' cvar store"
        );
        // Scene traps: clear, add light, render with
        // RDF_NOWORLDMODEL refdef at 4096.
        guest.set_word(4096 + 76, 1); // rdflags
        guest.set_float(4096 + 16, 90.0);
        guest.set_float(4096 + 20, 75.0);
        guest.set_word(4096 + 8, 640);
        guest.set_word(4096 + 12, 480);
        for trap in [
            Trap::new(40, &[]),
            Trap::new(
                43,
                &[
                    8192,
                    100.0f32.to_bits() as i32,
                    1.0f32.to_bits() as i32,
                    0,
                    0,
                ],
            ),
            Trap::new(44, &[4096]),
        ] {
            decode(&mut engine, &trap, &mut guest);
        }
        assert_eq!(
            client_services::<StubGpu>(&mut engine.client_host).scene_traps,
            3,
            "native scene bodies counted the decoded traps"
        );
        // In PVS decodes onto `Scene::in_pvs`: no map, visible.
        assert_eq!(
            decode(&mut engine, &Trap::new(88, &[8192, 8204]), &mut guest),
            runtime::client_game::CgameTrapStep::Answer(1)
        );
        // Capability traps are not the legacy set any more.
        assert!(
            client_services::<StubGpu>(&mut engine.client_host)
                .cgame_trap(&Trap::new(44, &[4096]), &mut guest)
                .is_err(),
            "scene render is not a trap body on the services"
        );
        // Collision traps settle on the composed world:
        // no map loaded answers empty contents, zero
        // inline models, visible in PVS, and a clear
        // box trace written into the guest trace_t.
        let services = &mut client_services::<StubGpu>(&mut engine.client_host);
        assert_eq!(
            services
                .cgame_trap(&Trap::new(23, &[8192, 0]), &mut guest)
                .expect("point contents"),
            0
        );
        assert_eq!(
            services
                .cgame_trap(&Trap::new(19, &[]), &mut guest)
                .expect("inline models"),
            0
        );
        // Temp box handle, then box trace into 16384.
        guest.set_float(8192, -16.0);
        guest.set_float(8196, -16.0);
        guest.set_float(8200, -16.0);
        guest.set_float(8204, 16.0);
        guest.set_float(8208, 16.0);
        guest.set_float(8212, 16.0);
        assert_eq!(
            services
                .cgame_trap(&Trap::new(22, &[8192, 8204]), &mut guest)
                .expect("temp box"),
            255
        );
        services
            .cgame_trap(
                &Trap::new(25, &[16384, 8192, 8204, 8192, 8204, 0, -1]),
                &mut guest,
            )
            .expect("box trace");
        assert_eq!(guest.float(16384 + 8), 1.0, "clear trace fraction");
        assert!(services.collision_traps >= 4);
        // Load model has no C case and drops loudly.
        assert!(
            services
                .cgame_trap(&Trap::new(21, &[8192]), &mut guest)
                .is_err()
        );
    }

    #[cfg(feature = "legacy-qvm")]
    #[test]
    fn pc_traps_and_background_stream_settle() {
        use runtime::engine::client::services::RetainedServices as _;
        use runtime::guest::{GuestAccess, Trap};
        #[derive(Default)]
        struct Guest(Vec<u8>);
        impl GuestAccess for Guest {
            fn size(&self) -> u32 {
                self.0.len() as u32
            }
            fn byte(&self, address: u32) -> u8 {
                self.0[(address as usize) & (self.0.len() - 1)]
            }
            fn set_byte(&mut self, address: u32, value: u8) {
                let at = (address as usize) & (self.0.len() - 1);
                self.0[at] = value;
            }
            fn data_mut(&mut self) -> &mut [u8] {
                &mut self.0
            }
            fn data(&self) -> &[u8] {
                &self.0
            }
        }
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let services = &mut client_services::<StubGpu>(&mut engine.client_host);
        services
            .host
            .files
            .insert(String::from("scripts/test.txt"), b"hello 42".to_vec());
        let mut guest = Guest(alloc::vec![0u8; 65536]);
        guest.0[2048..2064].copy_from_slice(b"scripts/test.txt");
        let handle = services
            .cgame_trap(&Trap::new(65, &[2048]), &mut guest)
            .expect("pc load");
        assert!(handle > 0, "pc handle {handle}");
        assert_eq!(
            services
                .cgame_trap(&Trap::new(67, &[handle, 4096]), &mut guest)
                .expect("pc read"),
            1
        );
        assert_eq!(&guest.0[4096 + 16..4096 + 21], b"hello");
        assert_eq!(
            services
                .cgame_trap(&Trap::new(66, &[handle]), &mut guest)
                .expect("pc free"),
            1
        );

        // Background track: a small WAV intro streams
        // into raw stream 0 on feed, then rolls to loop.
        let mut wav = Vec::new();
        let pcm: Vec<u8> = (0..4800i16).flat_map(|i| (i * 4).to_le_bytes()).collect();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&96000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);
        services
            .host
            .files
            .insert(String::from("music/intro.wav"), wav);
        services.start_background("music/intro.wav", "");
        assert!(services.background.is_some());
        services.mixer.enable_session();
        services.feed_background(&runtime::audio::MixSettings::default());
        assert!(
            services.mixer.raw_stream_end(0) > 0,
            "background fed raw stream 0"
        );
        services.stop_background();
        assert!(services.background.is_none());
    }

    #[cfg(feature = "legacy-qvm")]
    #[test]
    fn bot_pc_traps_serve_from_script_set() {
        use runtime::bots::dispatch::CBackend as _;
        let mut backend = crate::guests::NoCBackend::default();
        backend
            .files
            .insert(String::from("botfiles/test.txt"), b"botword".to_vec());
        let mut guest = alloc::vec![0u8; 65536];
        guest[2048..2065].copy_from_slice(b"botfiles/test.txt");
        let mut args = [0i32; 16];
        args[0] = 578;
        args[1] = 2048;
        let answer = backend.trap(&args, &mut guest);
        assert!(answer.value > 0, "bot pc handle {}", answer.value);
        let handle = answer.value;
        args[0] = 580;
        args[1] = handle;
        args[2] = 4096;
        let answer = backend.trap(&args, &mut guest);
        assert_eq!(answer.value, 1);
        assert_eq!(&guest[4096 + 16..4096 + 23], b"botword");
        assert_eq!(backend.pc_traps, 2);
    }

    /// Legacy off, the botlib PC route is not compiled: nothing can
    /// issue those traps without a qagame QVM, and the raw dispatch
    /// answers them 0 like any unrouted trap, writing nothing.
    #[cfg(not(feature = "legacy-qvm"))]
    #[test]
    fn bot_pc_traps_are_unrouted_without_legacy() {
        use runtime::bots::dispatch::CBackend as _;
        let mut backend = crate::guests::NoCBackend::default();
        let mut guest = alloc::vec![0u8; 65536];
        guest[2048..2065].copy_from_slice(b"botfiles/test.txt");
        let before = guest.clone();
        let mut args = [0i32; 16];
        args[0] = 578;
        args[1] = 2048;
        assert_eq!(backend.trap(&args, &mut guest).value, 0);
        assert_eq!(backend.traps, 1);
        assert_eq!(backend.pc_traps, 0);
        assert_eq!(guest, before);
    }

    #[test]
    fn c_botlib_selection_faults_instead_of_substituting() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.botlib = BotlibSelection::C;
        let (_legs, requests) = engine.step(&FrameInput::default());
        assert!(
            requests.iter().any(|r| matches!(r, HostRequest::Fatal(_))),
            "C escape hatch faults in raw module: {requests:?}"
        );
    }

    #[test]
    fn raw_commands_set_exec_and_demo_missing() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        client_services::<StubGpu>(&mut engine.client_host)
            .host
            .files
            .insert(
                String::from("autoexec.cfg"),
                b"echo from-config\nset fixedtime 50\n".to_vec(),
            );
        engine
            .queue_command("set timedemo 1; exec autoexec; demo nope; connect 127.0.0.1; map nope");
        let (_l, requests) = engine.step(&FrameInput::default());
        let logs: Vec<String> = requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(engine.client_host.state.core.settings.timedemo);
        assert!(
            logs.iter().any(|l| l.contains("set timedemo 1")),
            "{logs:?}"
        );
        // Exec-inserted text runs in the same pass, as
        // Cbuf_Execute drains the live buffer.
        assert!(logs.iter().any(|l| l.contains("from-config")), "{logs:?}");
        // demo/map/connect wait for menu/packs, still pending.
        assert_eq!(engine.pending_commands.len(), 3);
        engine.ui_menu_active = true;
        engine.pending_storage.clear();
        let (_l, requests) = engine.step(&FrameInput::default());
        let logs: Vec<String> = requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(
            logs.iter().any(|l| l.contains("demo nope not found")),
            "{logs:?}"
        );
        assert!(
            logs.iter()
                .any(|l| l.contains("connect localhost loopback datagram exchange settled")),
            "{logs:?}"
        );
        assert!(
            logs.iter().any(|l| l.contains("map nope bsp not found")),
            "{logs:?}"
        );
        assert_eq!(engine.fixedtime_ms, 50);
        // No local server spawned, so the loopback leg
        // drops the challenge loudly instead of answering
        // from an uninitialized lobby.
        assert!(!engine.loopback_connected);
        assert!(
            logs.iter().any(|l| l.contains("no local server running")),
            "{logs:?}"
        );
    }

    #[test]
    fn chat_field_takes_typed_text_and_sends_it() {
        use runtime::client::SessionState;
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.client_host.state.core.state = SessionState::Active;
        let key = |key, down| {
            HostEvent::Key(KeyEvent {
                key,
                down,
                repeat: false,
                time_ms: 1,
            })
        };
        let text = |text: &str| HostEvent::Text {
            text: String::from(text),
            time_ms: 1,
        };
        let send = |engine: &mut EngineComposition<StubGpu>, events: Vec<HostEvent>| {
            engine.step(&FrameInput {
                events,
                ..FrameInput::default()
            });
        };
        let last = |engine: &EngineComposition<StubGpu>| {
            engine
                .client_host
                .state
                .core
                .reliable_out
                .last()
                .map(|(_, line)| String::from_utf8_lossy(line).into_owned())
        };
        engine.queue_command("messagemode2");
        send(&mut engine, Vec::new());
        assert_eq!(
            engine.client_host.state.core.input.catcher,
            KEYCATCH_MESSAGE
        );
        // Backspace arrives as a key and a character and
        // erases one; a character numbered as the keypad's
        // Enter does not send.
        send(
            &mut engine,
            alloc::vec![
                key(u16::from(b'h'), true),
                text("hix\u{a9}"),
                key(127, true),
                text("\u{8}"),
                key(127, true),
                text("\u{8}"),
                key(13, true),
            ],
        );
        assert_eq!(last(&engine).as_deref(), Some("say_team \"hi\""));
        assert_eq!(engine.client_host.state.core.input.catcher, 0);
        // Escape drops the line and closes the field.
        engine.queue_command("messagemode");
        send(&mut engine, Vec::new());
        send(&mut engine, alloc::vec![text("no"), key(27, true)]);
        assert_eq!(engine.client_host.state.core.input.catcher, 0);
        assert_eq!(engine.client_host.state.console.catcher(), 0);
        assert_eq!(last(&engine).as_deref(), Some("say_team \"hi\""));
    }

    #[test]
    fn default_config_binds_reach_the_client_and_its_commands_run() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        client_services::<StubGpu>(&mut engine.client_host)
            .host
            .files
            .insert(
                String::from("default.cfg"),
                b"unbindall\nbind w +forward\nbind MOUSE1 \"+attack\"\n\
              bind\tmwheelup\tset  marker 7\nset r_fastsky 0\nset r_gamma 2\nset r_gamma 3\n"
                    .to_vec(),
            );
        engine.queue_command("set r_fastsky 1");
        let step = |engine: &mut EngineComposition<StubGpu>| -> Vec<String> {
            let (_l, requests) = engine.step(&FrameInput::default());
            requests
                .iter()
                .filter_map(|r| match r {
                    HostRequest::Log { text } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        // Not before every pack has settled: a later pack may
        // carry the config that wins.
        step(&mut engine);
        assert_eq!(engine.client_host.binding(119), b"");
        engine.pending_storage.clear();
        step(&mut engine);
        assert_eq!(engine.client_host.binding(119), b"+forward");
        assert_eq!(engine.client_host.binding(178), b"+attack");
        assert_eq!(engine.client_host.binding(184), b"set marker 7");
        // A startup set wins over the config's, as in C.
        assert_eq!(engine.settings.get("r_fastsky"), Some("1"));
        assert_eq!(engine.settings.get("r_gamma"), Some("3"));

        // A bound command runs; it is not printed.
        engine.client_host.state.core.state = runtime::client::SessionState::Active;
        engine.key_transition(184, true, 10, &mut Vec::new());
        assert_eq!(engine.pending_commands, ["set marker 7"]);
        engine.pending_commands.clear();
        engine.client_host.state.core.state = runtime::client::SessionState::Disconnected;

        // The config runs once: a player's own bind stays.
        engine.queue_command("bind W \"say hi\"; bind w; bind nokey x; unbind mouse1; bind mouse1");
        let logs = step(&mut engine);
        assert_eq!(engine.client_host.binding(119), b"say hi");
        for line in [
            "\"w\" = \"say hi\"",
            "\"nokey\" isn't a valid key",
            "\"MOUSE1\" is not bound",
        ] {
            assert!(logs.iter().any(|l| l == line), "{line}: {logs:?}");
        }
        engine.queue_command("unbindall; bindlist");
        step(&mut engine);
        assert!(engine.client_host.write_bindings() == b"unbindall\n");
    }

    #[test]
    fn raw_wait_defers_commands_and_scene_bad_record_is_loud() {
        let mut engine = EngineComposition::new(StubGpu::default);
        engine.ui_menu_active = true;
        engine.queue_command("wait 4");
        engine.queue_command("echo after-wait");
        let (_l, requests) = engine.step(&FrameInput::default());
        assert!(!requests.iter().any(|r| matches!(r,
            HostRequest::Log { text } if text.contains("after-wait"))));
        for _ in 0..3 {
            let (_l, requests) = engine.step(&FrameInput::default());
            if requests.iter().any(|r| {
                matches!(r,
                HostRequest::Log { text } if text.contains("after-wait"))
            }) {
                // harness_scene latches only in harness
                // builds; the product ignores the setting.
                client_services::<StubGpu>(&mut engine.client_host)
                    .host
                    .files
                    .insert(
                        String::from("scenes/bad.bin"),
                        alloc::vec![99, 0, 0, 0, 0, 0, 0, 0],
                    );
                engine.queue_command("set harness_scene scenes/bad.bin");
                let _ = engine.step(&FrameInput::default());
                let latched = engine.harness_scene.as_ref().map(|(name, _)| name.as_str());
                if instrument::Instruments::ON {
                    assert_eq!(latched, Some("scenes/bad.bin"));
                } else {
                    assert_eq!(latched, None);
                }
                return;
            }
        }
        panic!("wait never released the queued command");
    }

    #[test]
    fn wait_counts_command_buffer_passes_like_the_product() {
        // Cmd_Wait_f counts Cbuf_Execute passes and Com_Frame
        // runs two passes per frame. wait 6 therefore holds
        // the next command for three frames and releases it
        // on the fourth; the scenes script screenshot lands
        // on scene frame 3. wait 1 releases in the second
        // pass of the same frame. The old raw shape settled
        // commands once per step and captured one frame late.
        let echo_step = |wait: &str| {
            let mut engine = EngineComposition::new(StubGpu::default);
            engine.ui_menu_active = true;
            engine.queue_command(wait);
            engine.queue_command("echo after-wait");
            for step in 1..=6 {
                let (_l, requests) = engine.step(&FrameInput::default());
                if requests
                    .iter()
                    .any(|r| matches!(r, HostRequest::Log { text } if text.contains("after-wait")))
                {
                    return step;
                }
            }
            panic!("wait never released");
        };
        assert_eq!(echo_step("wait 1"), 1);
        assert_eq!(echo_step("wait 2"), 2);
        assert_eq!(echo_step("wait 6"), 4);
    }

    #[test]
    fn loopback_fifo_gamestate_precedes_later_snapshot() {
        // C loopbacks[2] is one FIFO per reader. A gamestate
        // sent during EventLoop1 server reader must stay
        // ahead of the SV_Frame snapshot sent later in the
        // same step; the old ready/next split parked the
        // gamestate, delivered the snapshot first, and
        // netchan dropped the gamestate as stale. Timing
        // still comes from event_loop call sites: packets
        // collected after a reader passed wait for the next
        // event_loop, they do not deliver on collect.
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.server_running = true;
        let mut requests = Vec::new();
        let gamestate = b"\xff\xff\xff\xffprint\ngamestate".to_vec();
        let snapshot = b"\xff\xff\xff\xffprint\nsnap".to_vec();
        composition_engine(&mut engine.server_host)
            .loopback_outbox
            .push(gamestate.clone());
        engine.collect_server_packets(1000, &mut requests);
        assert!(requests.is_empty(), "collect must not deliver");
        composition_engine(&mut engine.server_host)
            .loopback_outbox
            .push(snapshot.clone());
        engine.collect_server_packets(1000, &mut requests);
        assert_eq!(engine.loopback_to_client.len(), 2);
        assert_eq!(engine.loopback_to_client[0], gamestate);
        assert_eq!(engine.loopback_to_client[1], snapshot);
        engine.event_loop(1000, &mut requests);
        let logs: Vec<String> = requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        let gamestate_at = logs
            .iter()
            .position(|l| l.contains(&alloc::format!("server datagram {} bytes", gamestate.len())))
            .expect("gamestate delivered");
        let snapshot_at = logs
            .iter()
            .position(|l| l.contains(&alloc::format!("server datagram {} bytes", snapshot.len())))
            .expect("snapshot delivered");
        assert!(gamestate_at < snapshot_at, "{logs:?}");
        assert!(engine.loopback_to_client.is_empty());
    }

    #[test]
    fn event_loop_drains_client_reader_before_server_reader() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.server_running = true;
        engine
            .loopback_to_client
            .push_back(b"\xff\xff\xff\xffprint\nhello".to_vec());
        engine
            .loopback_to_server
            .push_back(b"\xff\xff\xff\xffgetinfo".to_vec());
        let mut requests = Vec::new();
        engine.event_loop(1000, &mut requests);
        let logs: Vec<String> = requests
            .iter()
            .filter_map(|r| match r {
                HostRequest::Log { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        let server_at = logs
            .iter()
            .position(|l| l.contains("server datagram"))
            .expect("server packet delivered");
        let client_at = logs
            .iter()
            .position(|l| l.contains("client datagram"))
            .expect("client packet delivered");
        assert!(server_at < client_at, "{logs:?}");
        assert!(engine.loopback_to_server.is_empty());
        // The getinfo response was sent during the server
        // reader, after the client reader passed, so it waits
        // in the FIFO for the next event loop.
        assert_eq!(engine.loopback_to_client.len(), 1);
        engine.event_loop(1000, &mut requests);
        assert!(engine.loopback_to_client.is_empty());
    }

    #[test]
    fn event_loop_flushes_server_queue_without_a_server() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        engine.loopback_connected = true;
        engine
            .loopback_to_server
            .push_back(b"\xff\xff\xff\xffconnect".to_vec());
        let mut requests = Vec::new();
        engine.event_loop(1000, &mut requests);
        assert!(!engine.loopback_connected);
        assert!(engine.loopback_to_server.is_empty());
        assert!(requests.iter().any(|r| matches!(
            r,
            HostRequest::Log { text } if text.contains("no local server running")
        )));
    }

    #[test]
    fn host_rand_is_the_musl_stream() {
        // Product rand() is Emscripten musl rand. Values
        // verified against emcc-compiled srand(1337)/rand().
        let mut host = CompositionHost::default();
        host.seed_rng(1337);
        assert_eq!(host.rand_max(), 0x7fff_ffff);
        assert_eq!(host.rand_next(), 1_977_165_363);
        assert_eq!(host.rand_next(), 94_060_754);
        assert_eq!(host.rand_next(), 534_509_767);
    }

    #[test]
    fn host_powf_roundtrips_the_mip_halver_curve() {
        // Regression: the composition host approximated pow by
        // treating a fractional exponent as a square root, so
        // powf(c, 2.2) then powf(.., 1.0 / 2.2) darkened c at
        // every mip level and raw scenes rendered systematically
        // darker than the product. The host math contract is
        // libm accuracy; this pins it at the composition seat.
        let host = CompositionHost::default();
        for byte in 0..=255u32 {
            let c = byte as f32 / 255.0;
            let back = host.powf(host.powf(c, 2.2), 1.0 / 2.2) * 255.0;
            assert!(
                (back - byte as f32).abs() < 1.0,
                "byte {byte} roundtrips to {back}"
            );
        }
    }
    #[test]
    fn qtime_fields_match_the_virtual_clock_epoch() {
        // 1700000000 is 2023-11-14 22:13:20 UTC, a Tuesday;
        // the server trap test pins the same fields.
        assert_eq!(
            qtime_fields(1_700_000_000),
            [20, 13, 22, 14, 10, 123, 2, 317, 0]
        );
        assert_eq!(qtime_fields(0), [0, 0, 0, 1, 0, 70, 4, 0, 0]);
        // Leap day: 2024-02-29 12:00:00 UTC.
        assert_eq!(
            qtime_fields(1_709_208_000),
            [0, 0, 12, 29, 1, 124, 4, 59, 0]
        );
    }
    #[test]
    fn vstr_inserted_text_runs_in_the_same_command_pass() {
        // Cbuf_Execute drains the live buffer, so text a
        // vstr inserts at the front runs in the same pass.
        // Deferring it to the next pass put ExitLevel's
        // `vstr nextmap` spawn a frame late.
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let mut requests = Vec::new();
        engine.queue_command("set nextmap \"set marker 1\"");
        engine.settle_commands_pass(0, &mut requests);
        engine.queue_command("vstr nextmap");
        engine.settle_commands_pass(0, &mut requests);
        assert!(engine.pending_commands.is_empty());
        assert_eq!(engine.settings.get("marker"), Some("1"));
    }

    /// S5 (#213): feature selection registers exactly the game
    /// the build names: push-cube, legacy OpenArena, or none.
    #[test]
    fn game_selection_matches_features() {
        let composition = game_composition();
        let expect_game = cfg!(feature = "push-cube") || cfg!(feature = "legacy-qvm");
        assert_eq!(composition.server.is_some(), expect_game);
        assert_eq!(composition.client.is_some(), expect_game);
        assert_eq!(NO_GAME, !expect_game);
        if NO_GAME {
            assert!(boot_packs().is_empty());
        }
    }

    /// S5 (#213): the no-game build boots to the host console
    /// fallback and logs the verdict once, fetching no packs.
    #[cfg(all(not(feature = "push-cube"), not(feature = "legacy-qvm")))]
    #[test]
    fn no_game_build_boots_to_no_game_registered() {
        let mut engine = Box::new(EngineComposition::new(StubGpu::default));
        let mut logs = Vec::new();
        for _ in 0..4 {
            let (_legs, requests) = engine.step(&FrameInput::default());
            for request in &requests {
                if let HostRequest::Log { text } = request {
                    logs.push(text.clone());
                }
            }
            assert!(
                !requests.iter().any(|r| matches!(
                    r,
                    HostRequest::Storage(StorageRequest {
                        kind: StorageKind::Fetch,
                        expected_checksum: None,
                        ..
                    })
                )),
                "no-game build fetches no packs: {requests:?}"
            );
        }
        assert_eq!(
            logs.iter()
                .filter(|l| l.contains("no game registered"))
                .count(),
            1,
            "{logs:?}"
        );
        assert!(!engine.ui_menu_active);
    }
}
