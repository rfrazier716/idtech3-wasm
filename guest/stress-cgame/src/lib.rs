//! Stress-rail cgame module in Rust (S3: beams/particle flood).
//!
//! Written against `examples/stress-rail/spec.md`. Media
//! registration in spec order, snapshot interpolation,
//! known-class rendering, rail camera, one-line HUD, event
//! sounds, rocket trails + dynamic lights, explosion smoke
//! particles with honest alive count, tracer beams, stress-room
//! particle flood, cgame checkpoint checksum + screenshot
//! command.
//!
//! State is boxed zeroed in place (two snapshots + gameState +
//! glconfig exceed the shadow stack), as in pushcube-cgame.

#![no_std]

extern crate alloc;

mod types;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_char;
use types::spec::*;
use types::*;

#[path = "../../../harness/checks/qvm-traps/generated/cgame_traps.rs"]
mod traps;

extern "C" {
    #[link_name = "__qvm_sin"]
    fn trap_sin(x: f32) -> f32;
    #[link_name = "__qvm_cos"]
    fn trap_cos(x: f32) -> f32;
    #[link_name = "__qvm_atan2"]
    fn trap_atan2(y: f32, x: f32) -> f32;
}

qvm_runtime::arena_allocator!(384 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Box<Cgame>);

/// polyVert_t (renderercommon/tr_types.h): xyz, st, modulate.
#[repr(C)]
#[derive(Clone, Copy)]
struct PolyVert {
    xyz: Vec3,
    st: [f32; 2],
    modulate: [u8; 4],
}

/// One local smoke particle (S2 pin): ring pool capped at
/// clamp(stress_particles, 0, 2048), oldest overwritten. Times
/// are tick milliseconds (snapshot tick * 50), so alive counts
/// are deterministic under fixedtime.
#[derive(Clone, Copy)]
struct Particle {
    origin: Vec3,
    velocity: Vec3,
    birth_ms: i32,
    life_ms: i32,
    size: f32,
    active: bool,
}

impl Particle {
    const EMPTY: Particle = Particle {
        origin: [0.0; 3],
        velocity: [0.0; 3],
        birth_ms: 0,
        life_ms: 0,
        size: 0.0,
        active: false,
    };
}

/// One tracer beam (S3 pin): from the turret origin looked up
/// by eventParm index among turret-class snapshot entities to
/// the tracer event origin, alive [birth, birth + 100 ms) in
/// tick milliseconds.
#[derive(Clone, Copy)]
struct Beam {
    start: Vec3,
    end: Vec3,
    birth_ms: i32,
}

struct Cgame {
    client_num: i32,
    glconfig: Glconfig,
    game_state: GameState,
    level_start_time: i32,
    have_level_start: bool,
    mover_model: i32,
    grenade_model: i32,
    rocket_model: i32,
    bounce_sound: i32,
    launch_sound: i32,
    explosion_sound: i32,
    tracer_sound: i32,
    charset_shader: i32,
    smoke_shader: i32,
    particles: Vec<Particle>,
    particle_cursor: usize,
    beams: Vec<Beam>,
    frame_count: i32,
    cur_snapshot: Snapshot,
    prev_snapshot: Snapshot,
    have_cur_snapshot: bool,
    have_prev_snapshot: bool,
    last_snapshot_num: i32,
    last_server_command_seq: i32,
    checkpoints_printed: i32,
    last_checkpoint_hash: u32,
    have_checkpoint_hash: bool,
    particle_budget: i32,
}

impl Cgame {
    fn new() -> Box<Cgame> {
        let layout = alloc::alloc::Layout::new::<Cgame>();
        let ptr = unsafe { alloc::alloc::alloc_zeroed(layout) } as *mut Cgame;
        if ptr.is_null() {
            qvm_runtime::fatal(b"stressrail cgame: out of memory\0");
        }
        unsafe { Box::from_raw(ptr) }
    }

    fn config_string(&self, index: usize) -> &[u8] {
        if index >= MAX_CONFIGSTRINGS {
            return b"";
        }
        let offset = self.game_state.string_offsets[index];
        if offset < 0 || offset as usize >= MAX_GAMESTATE_CHARS {
            return b"";
        }
        let pool: &[u8] = unsafe {
            core::slice::from_raw_parts(
                self.game_state.string_data.as_ptr().add(offset as usize) as *const u8,
                MAX_GAMESTATE_CHARS - offset as usize,
            )
        };
        let end = pool.iter().position(|&b| b == 0).unwrap_or(pool.len());
        &pool[..end]
    }

    fn init(&mut self, server_message_num: i32, server_command_sequence: i32, client_num: i32) {
        self.client_num = client_num;
        self.have_cur_snapshot = false;
        self.have_prev_snapshot = false;
        self.last_snapshot_num = server_message_num;
        self.last_server_command_seq = server_command_sequence;
        self.checkpoints_printed = 0;
        self.have_checkpoint_hash = false;
        self.particles.clear();
        self.particle_cursor = 0;
        self.beams.clear();
        self.frame_count = 0;

        let mut cv_particles = VmCvar::default();
        let name = nul("stress_particles");
        let default = nul("2048");
        unsafe {
            traps::trap_Cvar_Register(
                &mut cv_particles as *mut VmCvar as *mut traps::VmCvar,
                name.as_ptr() as *const c_char,
                default.as_ptr() as *const c_char,
                0,
            );
        }
        self.particle_budget = cv_particles.integer.clamp(0, STRESS_PARTICLES_DEFAULT);
        self.particles = alloc::vec![Particle::EMPTY; self.particle_budget as usize];

        unsafe {
            traps::trap_GetGlconfig(&mut self.glconfig as *mut Glconfig as *mut traps::Glconfig);
            traps::trap_GetGameState(
                &mut self.game_state as *mut GameState as *mut traps::GameState,
            );
        }
        let serverinfo = self.config_string(CS_SERVERINFO).to_vec();
        let mapname = info_value_for_key(&serverinfo, b"mapname");
        let mut map_path = String::from("maps/");
        map_path.push_str(&String::from_utf8_lossy(&mapname));
        map_path.push_str(".bsp");
        let map_path_z = nul(&map_path);
        unsafe {
            traps::trap_CM_LoadMap(map_path_z.as_ptr() as *const c_char);
            traps::trap_R_LoadWorldMap(map_path_z.as_ptr() as *const c_char);
        }

        let level_start = self.config_string(CS_LEVEL_START_TIME).to_vec();
        self.have_level_start = !level_start.is_empty();
        self.level_start_time = parse_int(&String::from_utf8_lossy(&level_start));

        // Spec order: models, then sounds, then HUD charset.
        self.mover_model = register_model("models/players/sarge/lower.md3");
        self.grenade_model = register_model("models/ammo/grenade1.md3");
        self.rocket_model = register_model("models/ammo/rocket/rocket.md3");
        self.bounce_sound = register_sound("sound/weapons/grenade/hgrenb1a.wav");
        self.launch_sound = register_sound("sound/weapons/grenade/grenlf1a.wav");
        self.explosion_sound = register_sound("sound/weapons/rocket/rocklx1a.wav");
        self.tracer_sound = register_sound("sound/weapons/machinegun/machgf1b.wav");
        // S2 pin: smoke shader registered after the sounds,
        // before the HUD charset.
        self.smoke_shader = register_shader("smokePuff");
        self.charset_shader = register_shader("gfx/2d/bigchars");

        let mut line = String::from("stressrail cgame: initialized for ");
        line.push_str(&map_path);
        line.push_str(", client ");
        push_i32(&mut line, self.client_num);
        line.push('\n');
        print(&line);
    }

    fn snapshot_tick(&self) -> i32 {
        if !self.have_cur_snapshot {
            return -1;
        }
        self.cur_snapshot.ps.stats[STAT_TICK]
    }

    fn particle_now_ms(&self) -> i32 {
        self.snapshot_tick().max(0) * STRESS_TICK_MS
    }

    /// Honest alive count: particles whose [birth, birth+life)
    /// window contains the current tick time (S2 pin).
    fn particles_alive(&self) -> i32 {
        let now = self.particle_now_ms();
        self.particles
            .iter()
            .filter(|p| p.active && now >= p.birth_ms && now < p.birth_ms + p.life_ms)
            .count() as i32
    }

    fn spawn_particle(&mut self, origin: Vec3, velocity: Vec3, life_ms: i32, size: f32) {
        if self.particles.is_empty() {
            return;
        }
        let idx = self.particle_cursor;
        self.particle_cursor = (self.particle_cursor + 1) % self.particles.len();
        self.particles[idx] = Particle {
            origin,
            velocity,
            birth_ms: self.particle_now_ms(),
            life_ms,
            size,
            active: true,
        };
    }

    /// 24 smoke particles on explosion (S2 pin): life 500 ms,
    /// size 16, velocity from one xorshift step over a hash of
    /// (entity number, frame count, particle index), components
    /// ((byte / 255) - 0.5) * 160 in x/y and (byte / 255) * 120
    /// in z, bytes taken low to high.
    fn spawn_explosion_particles(&mut self, state: &EntityState) {
        for index in 0..24i32 {
            let mut h = (state.number as u32)
                .wrapping_mul(374761393)
                .wrapping_add((self.frame_count as u32).wrapping_mul(668265263))
                .wrapping_add((index as u32).wrapping_mul(2246822519));
            h ^= h << 13;
            h ^= h >> 17;
            h ^= h << 5;
            let bx = (h & 255) as f32;
            let by = ((h >> 8) & 255) as f32;
            let bz = ((h >> 16) & 255) as f32;
            let velocity = [
                (bx / 255.0 - 0.5) * 160.0,
                (by / 255.0 - 0.5) * 160.0,
                (bz / 255.0) * 120.0,
            ];
            self.spawn_particle(state.origin, velocity, 500, 16.0);
        }
    }

    fn maybe_print_checkpoint(&mut self) {
        // S2 pin (reconciled): emit at the first snapshot at or
        // after the checkpoint tick, labeled with the checkpoint
        // tick; hash/entities/particles are from that snapshot.
        // Snapshot cadence is ~10 Hz at defaults and its phase
        // skipped tick 150 entirely in-engine, so exact-tick
        // emission loses checkpoints; qagame stays exact-tick.
        let tick = self.snapshot_tick();
        for (i, &checkpoint) in STRESS_CHECKPOINT_TICKS.iter().enumerate() {
            if tick < checkpoint {
                continue;
            }
            if self.checkpoints_printed & (1 << i) != 0 {
                continue;
            }
            self.checkpoints_printed |= 1 << i;
            let count = self
                .cur_snapshot
                .num_entities
                .clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32);
            let mut hash = 2166136261u32;
            hash = hash_i32(hash, count);
            for e in 0..count as usize {
                let state = &self.cur_snapshot.entities[e];
                hash = hash_i32(hash, state.number);
                hash = hash_i32(hash, state.generic1);
                for axis in 0..3 {
                    hash = hash_i32(hash, quantize(state.origin[axis]));
                }
            }
            self.last_checkpoint_hash = hash;
            self.have_checkpoint_hash = true;

            let mut line = String::from("STRESS_CG_CHECKPOINT tick=");
            push_i32(&mut line, checkpoint);
            line.push_str(" entities=");
            push_i32(&mut line, count);
            line.push_str(" particles=");
            push_i32(&mut line, self.particles_alive());
            line.push_str(" hash=");
            push_hex8(&mut line, hash);
            line.push('\n');
            print(&line);

            let mut cmd = String::from("screenshotJPEG stress-checkpoint-");
            push_i32(&mut cmd, checkpoint);
            cmd.push('\n');
            let cmd_z = nul(&cmd);
            unsafe { traps::trap_SendConsoleCommand(cmd_z.as_ptr() as *const c_char) };
        }
    }

    fn update_snapshots(&mut self) {
        let mut snapshot_num = 0;
        let mut snapshot_time = 0;
        unsafe {
            traps::trap_GetCurrentSnapshotNumber(&mut snapshot_num, &mut snapshot_time);
        }
        if snapshot_num == self.last_snapshot_num && self.have_cur_snapshot {
            return;
        }
        // S2 pin (reconciled): walk every snapshot since the
        // last draw, not just the latest; under load several
        // snapshots can arrive between draws and fetching only
        // the latest skips checkpoint snapshots and their
        // events. Events are processed once per snapshot, in
        // snapshot order, before that snapshot's checkpoint
        // print, so explosion particles count in its total.
        for n in (self.last_snapshot_num + 1)..=snapshot_num {
            if self.have_cur_snapshot {
                self.prev_snapshot = self.cur_snapshot;
                self.have_prev_snapshot = true;
            }
            let ok = unsafe {
                traps::trap_GetSnapshot(
                    n,
                    &mut self.cur_snapshot as *mut Snapshot as *mut traps::Snapshot,
                )
            };
            if ok == 0 {
                continue;
            }
            self.last_snapshot_num = n;
            self.have_cur_snapshot = true;
            while self.last_server_command_seq < self.cur_snapshot.server_command_sequence {
                self.last_server_command_seq += 1;
                unsafe {
                    traps::trap_GetServerCommand(self.last_server_command_seq);
                }
            }
            let count = self
                .cur_snapshot
                .num_entities
                .clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize;
            for i in 0..count {
                let state = self.cur_snapshot.entities[i];
                if state.e_type >= ET_EVENTS {
                    self.handle_event(&state);
                }
            }
            self.maybe_print_checkpoint();
        }
        if !self.have_cur_snapshot {
            self.have_prev_snapshot = false;
        }
    }

    fn prev_entity(&self, number: i32) -> Option<EntityState> {
        if !self.have_prev_snapshot {
            return None;
        }
        let count = self
            .prev_snapshot
            .num_entities
            .clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize;
        self.prev_snapshot.entities[..count]
            .iter()
            .find(|e| e.number == number)
            .copied()
    }

    fn model_for_class(&self, class_tag: i32) -> i32 {
        match class_tag {
            STRESS_CLASS_MOVER => self.mover_model,
            STRESS_CLASS_GRENADE => self.grenade_model,
            STRESS_CLASS_ROCKET | STRESS_CLASS_TURRET | STRESS_CLASS_VISIBLE => self.rocket_model,
            _ => 0,
        }
    }

    fn handle_event(&mut self, state: &EntityState) {
        let sound = match state.e_type - ET_EVENTS {
            STRESS_EV_EXPLOSION => self.explosion_sound,
            STRESS_EV_BOUNCE => self.bounce_sound,
            STRESS_EV_TRACER => self.tracer_sound,
            STRESS_EV_LAUNCH => self.launch_sound,
            _ => 0,
        };
        if sound != 0 {
            let mut origin = state.origin;
            unsafe { traps::trap_S_StartSound(origin.as_mut_ptr(), state.number, 0, sound) };
        }
        if state.e_type - ET_EVENTS == STRESS_EV_EXPLOSION {
            self.spawn_explosion_particles(state);
        }
        if state.e_type - ET_EVENTS == STRESS_EV_TRACER {
            // S3 pin: beam source is the eventParm-th turret-class
            // entity in snapshot order (pool index order in the
            // snapshot); if it is absent (truncation) the beam is
            // skipped, the sound still plays. Beams are stored
            // in event order and pruned when expired.
            let count = self
                .cur_snapshot
                .num_entities
                .clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize;
            let mut seen = 0;
            for i in 0..count {
                let ent = self.cur_snapshot.entities[i];
                if ent.e_type == ET_GENERAL && ent.generic1 == STRESS_CLASS_TURRET {
                    if seen == state.event_parm {
                        let now = self.particle_now_ms();
                        self.beams.retain(|b| now < b.birth_ms + 100);
                        self.beams.push(Beam {
                            start: ent.origin,
                            end: state.origin,
                            birth_ms: now,
                        });
                        break;
                    }
                    seen += 1;
                }
            }
        }
    }

    fn add_entities_to_scene(&mut self, lerp_frac: f32) {
        let count = self
            .cur_snapshot
            .num_entities
            .clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize;
        for i in 0..count {
            let state = self.cur_snapshot.entities[i];
            if state.e_type >= ET_EVENTS {
                continue;
            }
            if state.e_type != ET_GENERAL {
                continue;
            }
            let model = self.model_for_class(state.generic1);
            if model == 0 {
                continue;
            }
            let mut origin = state.origin;
            if lerp_frac < 1.0 {
                if let Some(prev) = self.prev_entity(state.number) {
                    for axis in 0..3 {
                        origin[axis] = prev.origin[axis]
                            + (state.origin[axis] - prev.origin[axis]) * lerp_frac;
                    }
                }
            }
            let mut re = RefEntity::default();
            re.re_type = RT_MODEL;
            re.h_model = model;
            re.origin = origin;
            re.oldorigin = origin;
            re.lighting_origin = origin;
            re.axis = angles_to_axis(state.angles);
            re.shader_rgba = [255; 4];
            unsafe {
                traps::trap_R_AddRefEntityToScene(
                    &re as *const RefEntity as *const traps::RefEntity,
                )
            };
            if state.generic1 == STRESS_CLASS_ROCKET {
                // Spec: one smoke particle per rocket per
                // rendered frame at the interpolated origin,
                // life 1.0 s (S2 pin: size 12, zero velocity),
                // plus a dynamic light radius 128, 1.0/0.6/0.3.
                self.spawn_particle(origin, [0.0; 3], 1000, 12.0);
                unsafe {
                    traps::trap_R_AddLightToScene(origin.as_ptr(), 128.0, 1.0, 0.6, 0.3)
                };
            }
        }
    }

    /// Stress-room particle flood (spec zone 4). S3 pins: while
    /// the current snapshot contains any visible-class entity,
    /// spawn 128 particles per rendered frame, after the
    /// snapshot entities (and their rocket trails) in scene
    /// build, into the same ring pool. Spawn index k in 0..128
    /// within the frame; position hashed by one xorshift step
    /// over frame_count*668265263 + k*2246822519 + 2654435769
    /// (wrapping u32), bytes low to high, mapped into the stress
    /// room volume center (zone 4 center, 128) with
    /// extents x +/-440, y +/-330, z +/-96 as
    /// ((byte/255) - 0.5) * extent*2 per axis. Velocity
    /// (0, 0, -32), life 2000 ms, size 16. Birth is the current
    /// tick time, so the checkpoint count (printed during
    /// snapshot walk, before this frame's spawns) counts flood
    /// particles from earlier frames still alive.
    fn spawn_particle_flood(&mut self) {
        let count = self
            .cur_snapshot
            .num_entities
            .clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize;
        let any_visible = self.cur_snapshot.entities[..count]
            .iter()
            .any(|e| e.e_type == ET_GENERAL && e.generic1 == STRESS_CLASS_VISIBLE);
        if !any_visible {
            return;
        }
        for k in 0..128i32 {
            let mut h = (self.frame_count as u32)
                .wrapping_mul(668265263)
                .wrapping_add((k as u32).wrapping_mul(2246822519))
                .wrapping_add(2654435769);
            h ^= h << 13;
            h ^= h >> 17;
            h ^= h << 5;
            let bx = (h & 255) as f32;
            let by = ((h >> 8) & 255) as f32;
            let bz = ((h >> 16) & 255) as f32;
            let origin = [
                STRESS_ZONE_CENTERS_X[4] as f32 + (bx / 255.0 - 0.5) * 880.0,
                STRESS_ZONE_CENTERS_Y[4] as f32 + (by / 255.0 - 0.5) * 660.0,
                128.0 + (bz / 255.0 - 0.5) * 192.0,
            ];
            self.spawn_particle(origin, [0.0, 0.0, -32.0], 2000, 16.0);
        }
    }

    /// Tracer beams (S3 pin, S6 visual pin): smoke-shader
    /// quads from start to end, half-width 3.5 units along
    /// viewaxis[2], modulate (255, 220, 120); S5's half-width
    /// 2 read as thin flashing lines in the recording, so the
    /// beam is widened/brightened, life unchanged. Alpha
    /// fading linearly over the 100 ms
    /// life (truncating conversion, as particle alpha).
    fn add_beams_to_scene(&self) {
        if self.smoke_shader == 0 {
            return;
        }
        let now = self.particle_now_ms();
        let axis = angles_to_axis([0.0; 3]);
        for b in self.beams.iter() {
            if now < b.birth_ms || now >= b.birth_ms + 100 {
                continue;
            }
            let alpha = ((1.0 - (now - b.birth_ms) as f32 / 100.0) * 255.0) as u8;
            let mut verts = [PolyVert {
                xyz: [0.0; 3],
                st: [0.0; 2],
                modulate: [255, 220, 120, alpha],
            }; 4];
            let points = [(b.start, -1.0f32), (b.start, 1.0), (b.end, 1.0), (b.end, -1.0)];
            for (v, &(point, sy)) in verts.iter_mut().zip(points.iter()) {
                for axis_i in 0..3 {
                    v.xyz[axis_i] = point[axis_i] + axis[2][axis_i] * sy * 3.5;
                }
                v.st = [(sy + 1.0) * 0.5, 0.0];
            }
            unsafe {
                traps::trap_R_AddPolyToScene(
                    self.smoke_shader,
                    4,
                    verts.as_ptr() as *const traps::PolyVert,
                )
            };
        }
    }

    /// Billboard smoke quads (S2 pin): corners origin +/-
    /// viewaxis[1]*size +/- viewaxis[2]*size, position advanced
    /// by velocity * age, alpha fading linearly to 0 over life.
    fn add_particles_to_scene(&self) {
        if self.smoke_shader == 0 {
            return;
        }
        let now = self.particle_now_ms();
        // S5: billboard axis follows snapshot view yaw, else
        // smoke quads are edge-on in the northbound zones.
        let axis = angles_to_axis([0.0, self.cur_snapshot.ps.viewangles[1], 0.0]);
        for p in self.particles.iter() {
            if !p.active || now < p.birth_ms || now >= p.birth_ms + p.life_ms {
                continue;
            }
            let age_s = (now - p.birth_ms) as f32 / 1000.0;
            let center = [
                p.origin[0] + p.velocity[0] * age_s,
                p.origin[1] + p.velocity[1] * age_s,
                p.origin[2] + p.velocity[2] * age_s,
            ];
            let alpha = ((1.0 - age_s * 1000.0 / p.life_ms as f32) * 255.0) as u8;
            let mut verts = [PolyVert {
                xyz: [0.0; 3],
                st: [0.0; 2],
                modulate: [255, 255, 255, alpha],
            }; 4];
            let corners = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            for (v, &(sx, sy)) in verts.iter_mut().zip(corners.iter()) {
                for axis_i in 0..3 {
                    v.xyz[axis_i] =
                        center[axis_i] + axis[1][axis_i] * sx * p.size + axis[2][axis_i] * sy * p.size;
                }
                v.st = [(sx + 1.0) * 0.5, (1.0 - sy) * 0.5];
            }
            unsafe {
                traps::trap_R_AddPolyToScene(
                    self.smoke_shader,
                    4,
                    verts.as_ptr() as *const traps::PolyVert,
                )
            };
        }
    }

    fn draw_string_640(&self, x: f32, y: f32, text: &str) {
        if self.charset_shader == 0 {
            return;
        }
        let scale_x = self.glconfig.vid_width as f32 / 640.0;
        let scale_y = self.glconfig.vid_height as f32 / 480.0;
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            let ch = byte as i32;
            if ch == ' ' as i32 {
                continue;
            }
            let row = ch >> 4;
            let col = ch & 15;
            unsafe {
                traps::trap_R_DrawStretchPic(
                    (x + i as f32 * 16.0) * scale_x,
                    y * scale_y,
                    16.0 * scale_x,
                    16.0 * scale_y,
                    col as f32 * 0.0625,
                    row as f32 * 0.0625,
                    (col + 1) as f32 * 0.0625,
                    (row + 1) as f32 * 0.0625,
                    self.charset_shader,
                );
            }
        }
    }

    fn draw_hud(&self) {
        let zone_names = ["MOVERS", "GRENADES", "ROCKETS", "TURRETS", "STRESS"];
        let tick = self.snapshot_tick();
        // S5 pin: qagame publishes active zone in ps.stats[9];
        // HUD text takes the zone color (spec.json).
        let zone = self.cur_snapshot.ps.stats[STAT_ZONE].clamp(0, 4);
        let rgb = STRESS_ZONE_COLORS_RGB[zone as usize];
        let color = [rgb[0], rgb[1], rgb[2], 1.0f32];
        unsafe { traps::trap_R_SetColor(color.as_ptr()) };
        let mut line = String::from(zone_names[zone as usize]);
        line.push_str(" TICK ");
        push_i32(&mut line, tick.clamp(0, STRESS_RUN_TICKS));
        if self.have_checkpoint_hash {
            line.push(' ');
            push_hex8(&mut line, self.last_checkpoint_hash);
        }
        self.draw_string_640(16.0, 16.0, &line);
        unsafe { traps::trap_R_SetColor(core::ptr::null()) };
    }

    fn draw_active_frame(&mut self, server_time: i32) {
        self.update_snapshots();
        if !self.have_cur_snapshot {
            return;
        }
        let lerp_frac = if self.have_prev_snapshot
            && self.cur_snapshot.server_time > self.prev_snapshot.server_time
        {
            ((server_time - self.prev_snapshot.server_time) as f32
                / (self.cur_snapshot.server_time - self.prev_snapshot.server_time) as f32)
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        unsafe { traps::trap_R_ClearScene() };
        self.add_entities_to_scene(lerp_frac);
        self.spawn_particle_flood();
        self.add_beams_to_scene();
        self.add_particles_to_scene();

        let mut refdef = Refdef::default();
        refdef.width = self.glconfig.vid_width;
        refdef.height = self.glconfig.vid_height;
        refdef.fov_x = 90.0;
        refdef.fov_y =
            (2.0 * unsafe {
                trap_atan2(
                    self.glconfig.vid_height as f32,
                    self.glconfig.vid_width as f32,
                )
            } * 180.0)
                / core::f32::consts::PI;
        // Rail camera (S5 pin): origin and yaw interpolated
        // between prev/cur snapshot playerState with the entity
        // lerp fraction, so the 90-degree turn at a zone
        // boundary sweeps over one snapshot interval instead of
        // snapping; pitch/roll 0, no prediction. Yaw delta
        // wraps to [-180, 180].
        let (from_origin, from_yaw) = if self.have_prev_snapshot {
            (
                self.prev_snapshot.ps.origin,
                self.prev_snapshot.ps.viewangles[1],
            )
        } else {
            (
                self.cur_snapshot.ps.origin,
                self.cur_snapshot.ps.viewangles[1],
            )
        };
        for axis in 0..3 {
            refdef.vieworg[axis] = from_origin[axis]
                + (self.cur_snapshot.ps.origin[axis] - from_origin[axis]) * lerp_frac;
        }
        refdef.vieworg[2] += if self.cur_snapshot.ps.viewheight != 0 {
            self.cur_snapshot.ps.viewheight
        } else {
            DEFAULT_VIEWHEIGHT
        } as f32;
        let mut yaw_delta = self.cur_snapshot.ps.viewangles[1] - from_yaw;
        if yaw_delta > 180.0 {
            yaw_delta -= 360.0;
        }
        if yaw_delta < -180.0 {
            yaw_delta += 360.0;
        }
        refdef.viewaxis = angles_to_axis([0.0, from_yaw + yaw_delta * lerp_frac, 0.0]);
        // Spec pin: shader time from tick, not server_time,
        // whose loading offset varies between variants.
        refdef.time = self.snapshot_tick() * STRESS_TICK_MS;
        refdef.areamask = self.cur_snapshot.areamask;
        unsafe { traps::trap_R_RenderScene(&refdef as *const Refdef as *const traps::Refdef) };
        self.draw_hud();
        self.frame_count += 1;
    }

    fn handle(&mut self, args: &[i32; 13]) -> i32 {
        match args[0] {
            CG_INIT => {
                self.init(args[1], args[2], args[3]);
                0
            }
            CG_SHUTDOWN | CG_CONSOLE_COMMAND => 0,
            CG_DRAW_ACTIVE_FRAME => {
                self.draw_active_frame(args[1]);
                0
            }
            CG_CROSSHAIR_PLAYER | CG_LAST_ATTACKER => -1,
            CG_KEY_EVENT | CG_MOUSE_EVENT | CG_EVENT_HANDLING => 0,
            _ => {
                print("stressrail cgame: unknown vmMain command\n");
                -1
            }
        }
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |slot, _| {
            slot.write(Cgame::new());
        },
        |cgame: &mut Box<Cgame>, args| cgame.handle(args),
        |_| -1,
    )
});

fn angles_to_axis(angles: Vec3) -> [Vec3; 3] {
    const DEG2RAD: f32 = core::f32::consts::TAU / 360.0;
    let angle = angles[1] * DEG2RAD;
    let sy = unsafe { trap_sin(angle) };
    let cy = unsafe { trap_cos(angle) };
    let angle = angles[0] * DEG2RAD;
    let sp = unsafe { trap_sin(angle) };
    let cp = unsafe { trap_cos(angle) };
    let angle = angles[2] * DEG2RAD;
    let sr = unsafe { trap_sin(angle) };
    let cr = unsafe { trap_cos(angle) };
    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    ];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    [
        forward,
        [0.0 - right[0], 0.0 - right[1], 0.0 - right[2]],
        up,
    ]
}

fn hash_i32(mut hash: u32, value: i32) -> u32 {
    let mut u = value as u32;
    for _ in 0..4 {
        hash ^= u & 255;
        hash = hash.wrapping_mul(16777619);
        u >>= 8;
    }
    hash
}

fn quantize(coord: f32) -> i32 {
    let v = coord * STRESS_CHECKSUM_QUANTUM;
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

fn parse_int(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut sign = 1i32;
    let mut value = 0i32;
    if i < bytes.len() && bytes[i] == b'-' {
        sign = -1;
        i += 1;
    }
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value * 10 + (bytes[i] - b'0') as i32;
        i += 1;
    }
    sign * value
}

fn info_value_for_key(info: &[u8], key: &[u8]) -> Vec<u8> {
    let mut rest = if info.first() == Some(&b'\\') {
        &info[1..]
    } else {
        info
    };
    loop {
        let Some(sep) = rest.iter().position(|&b| b == b'\\') else {
            return Vec::new();
        };
        let (found_key, after_key) = rest.split_at(sep);
        let after_key = &after_key[1..];
        let end = after_key
            .iter()
            .position(|&b| b == b'\\')
            .unwrap_or(after_key.len());
        let (value, after_value) = after_key.split_at(end);
        if found_key.eq_ignore_ascii_case(key) {
            return value.to_vec();
        }
        if end == after_key.len() {
            return Vec::new();
        }
        rest = &after_value[1..];
    }
}

fn nul(text: &str) -> Vec<u8> {
    let mut buf = Vec::from(text.as_bytes());
    buf.push(0);
    buf
}

fn print(text: &str) {
    let buf = nul(text);
    unsafe { traps::trap_Print(buf.as_ptr() as *const c_char) };
}

fn register_model(name: &str) -> i32 {
    let buf = nul(name);
    unsafe { traps::trap_R_RegisterModel(buf.as_ptr() as *const c_char) }
}

fn register_shader(name: &str) -> i32 {
    let buf = nul(name);
    unsafe { traps::trap_R_RegisterShader(buf.as_ptr() as *const c_char) }
}

fn register_sound(name: &str) -> i32 {
    let buf = nul(name);
    unsafe { traps::trap_S_RegisterSound(buf.as_ptr() as *const c_char, 0) }
}

fn push_i32(out: &mut String, value: i32) {
    let mut buf = [0u8; 12];
    let mut n = (value as i64).unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        out.push('-');
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}

fn push_hex8(out: &mut String, value: u32) {
    let digits = b"0123456789abcdef";
    for shift in (0..8).rev() {
        out.push(digits[((value >> (shift * 4)) & 15) as usize] as char);
    }
}
