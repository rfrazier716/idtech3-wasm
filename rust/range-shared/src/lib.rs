//! Target-range values game and cgame must agree on, and the
//! one function that turns a dummy's entity state plus a time
//! into its hit boxes.
//!
//! This crate is the S3 rehearsal of the animation contract
//! (#116): the server game poses boxes from state and time and
//! links them; the snapshot carries only the state; the cgame
//! poses the same boxes from the same state and time to draw
//! them. Nothing about the pose is sent but its inputs, so a
//! client that first sees a dummy halfway through a lean
//! computes what a client that watched it all along computes.
//!
//! The dummy is hand-placed boxes, no skeleton: an upper body
//! (chest, head, two arms) that leans sideways about a waist
//! pivot, a lower body (pelvis, two legs) that does not, and
//! the whole set turned by yaw. The hull is the stock upright
//! player box and never leans, so a leaning head leaves it and
//! the hull's far upper corner is empty.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;

use sdk_types::{CONTENTS_HITBOX, EntityState, HitBox, PartId, Quat, Vec3, entity_state};

// ------------------------------------------------------------ limits, ids

pub const MAX_CLIENTS: usize = 64;
pub const MAX_GENTITIES: usize = 1024;
pub const ENTITYNUM_NONE: i32 = (MAX_GENTITIES - 1) as i32;
pub const ENTITYNUM_WORLD: i32 = (MAX_GENTITIES - 2) as i32;
pub const ENTITYNUM_MAX_NORMAL: usize = MAX_GENTITIES - 2;

// bg_public.h configstring indices the range uses.
pub const CS_SERVERINFO: usize = 0;
pub const CS_MESSAGE: usize = 3;
pub const CS_GAME_VERSION: usize = 20;
pub const CS_LEVEL_START_TIME: usize = 21;

/// Published in `CS_GAME_VERSION` at init.
pub const GAME_VERSION: &str = "range-1";

/// Entity types. The range owns its own vocabulary below the
/// stock event range (13 and up), so the engine treats none of
/// them as events.
pub const ET_GENERAL: i32 = 0;
pub const ET_PLAYER: i32 = 1;
pub const ET_DUMMY: i32 = 2;
pub const ET_CRATE: i32 = 3;
pub const ET_INVISIBLE: i32 = 10;

pub const TR_STATIONARY: i32 = 0;
pub const TR_INTERPOLATE: i32 = 1;
pub const PM_NORMAL: i32 = 0;
pub const STAT_HEALTH: usize = 0;
pub const STAT_MAX_HEALTH: usize = 7;
pub const DEFAULT_VIEWHEIGHT: i32 = 26;
pub const BUTTON_ATTACK: i32 = 1;
pub const SVF_USE_CURRENT_ORIGIN: i32 = 0x80;

// ------------------------------------------------------------ contents convention (#116)

pub const CONTENTS_SOLID: i32 = 1;
pub const CONTENTS_PLAYERCLIP: i32 = 0x10000;
pub const CONTENTS_BODY: i32 = 0x0200_0000;
pub const CONTENTS_CORPSE: i32 = 0x0400_0000;

/// Movement: solid, player clip, body. Hits hulls and crates,
/// never hit boxes.
pub const MASK_MOVE: i32 = CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY;
/// Shots: solid, body, corpse, hitbox. Hits boxes and crates,
/// never a character hull (`hull_contents` is player clip).
pub const MASK_SHOT: i32 = CONTENTS_SOLID | CONTENTS_BODY | CONTENTS_CORPSE | CONTENTS_HITBOX;
/// What ends a shot in the hit list: the world and anything
/// without hit boxes that the shot mask sees (crates). Dummy
/// boxes report `CONTENTS_HITBOX`, so they never stop it; the
/// game's multi-hit policy decides how far a shot goes through
/// them.
pub const STOP_SHOT: i32 = CONTENTS_SOLID | CONTENTS_BODY;

/// A dummy's entity contents: body (so `s.solid` is encoded
/// and the stock hull kernel answers), player clip (its hull),
/// and hitbox (its boxes). Must include every bit hull and
/// boxes use.
pub const DUMMY_CONTENTS: i32 = CONTENTS_BODY | CONTENTS_PLAYERCLIP | CONTENTS_HITBOX;
/// A dummy's `Body::hull_contents`: movement sees it, shots do
/// not.
pub const DUMMY_HULL_CONTENTS: i32 = CONTENTS_PLAYERCLIP;
/// A crate is body and nothing else: no hit boxes, hit by
/// movement and shots alike.
pub const CRATE_CONTENTS: i32 = CONTENTS_BODY;

/// The stock upright player hull, which dummies share.
pub const HULL_MINS: Vec3 = [-15.0, -15.0, -24.0];
pub const HULL_MAXS: Vec3 = [15.0, 15.0, 32.0];

// ------------------------------------------------------------ parts

pub const PART_HEAD: PartId = PartId(1);
pub const PART_CHEST: PartId = PartId(2);
pub const PART_LEFT_ARM: PartId = PartId(3);
pub const PART_RIGHT_ARM: PartId = PartId(4);
pub const PART_PELVIS: PartId = PartId(5);
pub const PART_LEFT_LEG: PartId = PartId(6);
pub const PART_RIGHT_LEG: PartId = PartId(7);

/// Console and HUD name of a part; "body" for none.
pub fn part_name(part: Option<PartId>) -> &'static str {
    match part {
        Some(PART_HEAD) => "head",
        Some(PART_CHEST) => "chest",
        Some(PART_LEFT_ARM) => "left arm",
        Some(PART_RIGHT_ARM) => "right arm",
        Some(PART_PELVIS) => "pelvis",
        Some(PART_LEFT_LEG) => "left leg",
        Some(PART_RIGHT_LEG) => "right leg",
        _ => "body",
    }
}

/// One hand-placed box of the dummy rig, in the dummy's own
/// frame: x forward, y left, z up, origin at the entity origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigBox {
    pub part: PartId,
    pub center: Vec3,
    pub half: Vec3,
    /// Upper-body boxes lean about [`LEAN_PIVOT`]; the rest
    /// only turn.
    pub leans: bool,
}

/// Waist height the upper body leans about.
pub const LEAN_PIVOT: Vec3 = [0.0, 0.0, 0.0];

/// The dummy rig. Box index in [`dummy_hit_boxes`] output is
/// the index here, so `BoxRef::index` names a rig entry.
/// Upright, every box sits inside the hull; at a 35 degree
/// lean the head reaches about 20 units out, past the hull's
/// 15.
pub const RIG: [RigBox; 7] = [
    RigBox {
        part: PART_HEAD,
        center: [0.0, 0.0, 25.0],
        half: [5.0, 5.0, 5.0],
        leans: true,
    },
    RigBox {
        part: PART_CHEST,
        center: [0.0, 0.0, 10.0],
        half: [6.0, 9.0, 10.0],
        leans: true,
    },
    RigBox {
        part: PART_LEFT_ARM,
        center: [0.0, 12.0, 9.0],
        half: [3.0, 3.0, 9.0],
        leans: true,
    },
    RigBox {
        part: PART_RIGHT_ARM,
        center: [0.0, -12.0, 9.0],
        half: [3.0, 3.0, 9.0],
        leans: true,
    },
    RigBox {
        part: PART_PELVIS,
        center: [0.0, 0.0, -4.0],
        half: [6.0, 8.0, 4.0],
        leans: false,
    },
    RigBox {
        part: PART_LEFT_LEG,
        center: [0.0, 5.0, -16.0],
        half: [4.0, 4.0, 8.0],
        leans: false,
    },
    RigBox {
        part: PART_RIGHT_LEG,
        center: [0.0, -5.0, -16.0],
        half: [4.0, 4.0, 8.0],
        leans: false,
    },
];

// ------------------------------------------------------------ weapons

/// The range's two hitscan weapons, carried in the player
/// state's weapon word so cgame can name the one in hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weapon {
    /// Stops at the first entity it damages.
    Rifle,
    /// The piercing exception: passes through dummies and
    /// damages each once, up to [`RAIL_MAX_TARGETS`]. The world
    /// and crates still stop it.
    Rail,
}

pub const WEAPON_RIFLE: i32 = 1;
pub const WEAPON_RAIL: i32 = 2;
pub const RAIL_MAX_TARGETS: usize = 4;
/// Hitscan reach, units.
pub const SHOT_RANGE: f32 = 8192.0;

impl Weapon {
    pub fn from_word(word: i32) -> Self {
        if word == WEAPON_RAIL {
            Weapon::Rail
        } else {
            Weapon::Rifle
        }
    }
    pub fn word(self) -> i32 {
        match self {
            Weapon::Rifle => WEAPON_RIFLE,
            Weapon::Rail => WEAPON_RAIL,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Weapon::Rifle => "RIFLE",
            Weapon::Rail => "RAIL (PIERCING)",
        }
    }
    /// How many distinct entities one shot may damage.
    pub fn max_targets(self) -> usize {
        match self {
            Weapon::Rifle => 1,
            Weapon::Rail => RAIL_MAX_TARGETS,
        }
    }
}

// ------------------------------------------------------------ script on the wire

/// What a dummy does, as its entity state carries it. Every
/// field is a wire word, so both sides read the same values:
///
/// | Field | Word | Wire |
/// |---|---|---|
/// | `start_ms` | `time` (21) | 32 bits |
/// | `lean_period_ms` | `time2` (22) | 32 bits |
/// | `lean_amplitude_deg` | `angles2[0]` (32) | float |
/// | `base_yaw_deg` | `angles2[1]` (33) | float |
/// | `turn_rate_deg_s` | `angles2[2]` (34) | float |
///
/// `generic1` stays free for the posture flags A4 packs there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DummyScript {
    /// Server time the script's phase is measured from.
    pub start_ms: i32,
    /// One full lean cycle (left, upright, right, upright). 0
    /// holds the lean at `lean_amplitude_deg`.
    pub lean_period_ms: i32,
    /// Peak lean toward the dummy's left; negative leans right.
    pub lean_amplitude_deg: f32,
    pub base_yaw_deg: f32,
    pub turn_rate_deg_s: f32,
}

impl DummyScript {
    /// Writes the script into its words. Floats are written as
    /// the wire delivers them (`-0.0` arrives as `+0.0`), so the
    /// game, which poses from what it wrote, and the cgame, which
    /// poses from what arrived, read the same values.
    pub fn write(&self, state: &mut EntityState) {
        entity_state::set_time(state, self.start_ms);
        entity_state::set_time2(state, self.lean_period_ms);
        entity_state::set_angles2(
            state,
            [
                self.lean_amplitude_deg + 0.0,
                self.base_yaw_deg + 0.0,
                self.turn_rate_deg_s + 0.0,
            ],
        );
    }

    pub fn read(state: &EntityState) -> Self {
        let [lean_amplitude_deg, base_yaw_deg, turn_rate_deg_s] = entity_state::angles2(state);
        Self {
            start_ms: entity_state::time(state),
            lean_period_ms: entity_state::time2(state),
            lean_amplitude_deg,
            base_yaw_deg,
            turn_rate_deg_s,
        }
    }
}

/// Where a dummy is in its script at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DummyPose {
    /// Facing, degrees, in [0, 360).
    pub yaw_deg: f32,
    /// Sideways lean of the upper body, degrees; positive is
    /// toward the dummy's left.
    pub lean_deg: f32,
}

/// The pose at `time_ms`: a pure function of the script and the
/// time, computed in f64 from integer milliseconds so it has no
/// history to diverge on.
pub fn dummy_pose(script: &DummyScript, time_ms: i32) -> DummyPose {
    let elapsed_ms = i64::from(time_ms) - i64::from(script.start_ms);
    let turned = f64::from(script.base_yaw_deg)
        + f64::from(script.turn_rate_deg_s) * elapsed_ms as f64 / 1000.0;
    let yaw = turned - 360.0 * math::floor_f64(turned / 360.0);
    let lean = if script.lean_period_ms > 0 {
        let period = i64::from(script.lean_period_ms);
        let phase = elapsed_ms.rem_euclid(period) as f64 / period as f64;
        f64::from(script.lean_amplitude_deg) * math::sin_f64(phase * core::f64::consts::TAU)
    } else {
        f64::from(script.lean_amplitude_deg)
    };
    DummyPose {
        yaw_deg: yaw as f32,
        lean_deg: lean as f32,
    }
}

/// The dummy's hit boxes at `time_ms`, from its entity state
/// alone, into `out` (cleared first, buffer kept). Centers are
/// relative to the entity origin along world axes, as
/// `HitBox` requires; the game links them as they are, and the
/// cgame adds the drawn origin.
///
/// This is the one derivation both sides run: the server game
/// at its level time before linking, the cgame at the snapshot
/// or render time when drawing.
pub fn dummy_hit_boxes(state: &EntityState, time_ms: i32, out: &mut Vec<HitBox>) {
    let pose = dummy_pose(&DummyScript::read(state), time_ms);
    pose_hit_boxes(&pose, out);
}

/// [`dummy_hit_boxes`] from a pose already evaluated.
pub fn pose_hit_boxes(pose: &DummyPose, out: &mut Vec<HitBox>) {
    out.clear();
    let yaw = quat_about_z(pose.yaw_deg);
    // Positive lean tips +z toward +y: a turn of -lean about +x.
    let lean = quat_about_x(-pose.lean_deg);
    let upper = quat_mul(yaw, lean);
    for rig in &RIG {
        let (rotation, center) = if rig.leans {
            let from_pivot = sub(rig.center, LEAN_PIVOT);
            (
                upper,
                rotate(yaw, add(LEAN_PIVOT, rotate(lean, from_pivot))),
            )
        } else {
            (yaw, rotate(yaw, rig.center))
        };
        out.push(HitBox {
            center,
            rotation,
            half: rig.half,
            contents: CONTENTS_HITBOX,
            part: rig.part,
        });
    }
}

// ------------------------------------------------------------ hull from s.solid

/// The hull a client sees: `s.solid` decoded as the stock
/// client prediction decodes it (x/y half width, down, up, in
/// 8-unit steps). Returns `None` for a non-box solid.
pub fn decode_solid(solid: i32) -> Option<(Vec3, Vec3)> {
    const SOLID_BMODEL: i32 = 0x00ff_ffff;
    if solid == 0 || solid == SOLID_BMODEL {
        return None;
    }
    let x = (solid & 255) as f32;
    let zd = ((solid >> 8) & 255) as f32;
    let zu = ((solid >> 16) & 255) as f32 - 32.0;
    Some(([-x, -x, -zd], [x, x, zu]))
}

// ------------------------------------------------------------ hit feedback

/// What the server tells the shooter about a shot, one reliable
/// server command per shot, so cgame can name the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feedback {
    /// A dummy took damage at `part`, leaving it at `health`.
    Hit {
        entity: i32,
        part: Option<PartId>,
        damage: i32,
        health: i32,
    },
    /// A crate (no hit boxes) stopped the shot.
    Crate { entity: i32 },
    /// Nothing but the world, or nothing at all.
    Miss,
}

pub const FEEDBACK_COMMAND: &str = "rangehit";

impl Feedback {
    /// The server command text: `rangehit hit <e> <part> <dmg> <hp>`,
    /// `rangehit crate <e>`, or `rangehit miss`. Part 0 is none.
    pub fn encode(&self) -> alloc::string::String {
        match *self {
            Feedback::Hit {
                entity,
                part,
                damage,
                health,
            } => alloc::format!(
                "{FEEDBACK_COMMAND} hit {entity} {} {damage} {health}",
                part.map_or(0, |p| p.0)
            ),
            Feedback::Crate { entity } => alloc::format!("{FEEDBACK_COMMAND} crate {entity}"),
            Feedback::Miss => alloc::format!("{FEEDBACK_COMMAND} miss"),
        }
    }

    pub fn parse(command: &str) -> Option<Self> {
        let mut words = command.split_whitespace();
        if words.next()? != FEEDBACK_COMMAND {
            return None;
        }
        let kind = words.next()?;
        let mut int = || words.next()?.parse::<i32>().ok();
        match kind {
            "hit" => {
                let entity = int()?;
                let part = int()?;
                let damage = int()?;
                let health = int()?;
                Some(Feedback::Hit {
                    entity,
                    part: u16::try_from(part).ok().filter(|&p| p != 0).map(PartId),
                    damage,
                    health,
                })
            }
            "crate" => Some(Feedback::Crate { entity: int()? }),
            "miss" => Some(Feedback::Miss),
            _ => None,
        }
    }
}

// ------------------------------------------------------------ box geometry for drawing and tests

/// The eight corners of a box, world-relative to whatever its
/// center is relative to. Corner `i` takes `+half` on axis `a`
/// when bit `a` of `i` is set.
pub fn box_corners(center: Vec3, rotation: Quat, half: Vec3) -> [Vec3; 8] {
    let q = normalize_quat(rotation);
    core::array::from_fn(|i| {
        let local = [
            if i & 1 != 0 { half[0] } else { -half[0] },
            if i & 2 != 0 { half[1] } else { -half[1] },
            if i & 4 != 0 { half[2] } else { -half[2] },
        ];
        add(center, rotate(q, local))
    })
}

/// The six faces of [`box_corners`] output as corner indices,
/// wound outward, for `add_poly` quads.
pub const BOX_FACES: [[usize; 4]; 6] = [
    [0, 4, 6, 2], // -x
    [1, 3, 7, 5], // +x
    [0, 1, 5, 4], // -y
    [2, 6, 7, 3], // +y
    [0, 2, 3, 1], // -z
    [4, 5, 7, 6], // +z
];

/// The twelve edges of [`box_corners`] output, for outlines.
pub const BOX_EDGES: [[usize; 2]; 12] = [
    [0, 1],
    [2, 3],
    [4, 5],
    [6, 7],
    [0, 2],
    [1, 3],
    [4, 6],
    [5, 7],
    [0, 4],
    [1, 5],
    [2, 6],
    [3, 7],
];

// ------------------------------------------------------------ quaternion helpers

fn sin_cos_deg_half(deg: f32) -> (f32, f32) {
    let half = f64::from(deg).to_radians() * 0.5;
    (math::sin_f64(half) as f32, math::cos_f64(half) as f32)
}

pub fn quat_about_z(deg: f32) -> Quat {
    let (s, c) = sin_cos_deg_half(deg);
    Quat([0.0, 0.0, s, c])
}

pub fn quat_about_x(deg: f32) -> Quat {
    let (s, c) = sin_cos_deg_half(deg);
    Quat([s, 0.0, 0.0, c])
}

/// `a * b`: rotate by `b`, then by `a`.
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    let [ax, ay, az, aw] = a.0;
    let [bx, by, bz, bw] = b.0;
    Quat([
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ])
}

/// `v` turned by unit quaternion `q`.
pub fn rotate(q: Quat, v: Vec3) -> Vec3 {
    let [x, y, z, w] = q.0;
    let u = [x, y, z];
    let t = scale(cross(u, v), 2.0);
    add(add(v, scale(t, w)), cross(u, t))
}

fn normalize_quat(q: Quat) -> Quat {
    let [x, y, z, w] = q.0;
    let len = math::sqrt_f32(x * x + y * y + z * z + w * w);
    if len > 0.0 {
        Quat([x / len, y / len, z / len, w / len])
    } else {
        Quat::IDENTITY
    }
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    //! The derivation is the contract both modules share, so it
    //! is tested here once, against geometry stated by hand.
    //! Game/cgame equality through the wire and the module
    //! entry points is in `apps/pushcube/tests/range.rs`.
    use super::*;

    /// Xorshift32, as the template game's RNG.
    struct Rng(u32);
    impl Rng {
        fn next(&mut self) -> u32 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            self.0 = x;
            x
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (self.next() >> 8) as f32 / 16_777_216.0 * (hi - lo)
        }
    }

    fn script(rng: &mut Rng) -> DummyScript {
        DummyScript {
            start_ms: (rng.next() % 100_000) as i32,
            lean_period_ms: [0, 1000, 2500, 4000][(rng.next() % 4) as usize],
            lean_amplitude_deg: rng.range(-40.0, 40.0),
            base_yaw_deg: rng.range(0.0, 360.0),
            turn_rate_deg_s: rng.range(-90.0, 90.0),
        }
    }

    fn state_of(script: &DummyScript) -> EntityState {
        let mut state = [sdk_types::Word::default(); 52];
        script.write(&mut state);
        state
    }

    #[test]
    fn script_round_trips_through_its_words() {
        let mut rng = Rng(0x5eed);
        for _ in 0..256 {
            let s = script(&mut rng);
            assert_eq!(DummyScript::read(&state_of(&s)), s);
        }
        let negative_zero = DummyScript {
            base_yaw_deg: -0.0,
            ..DummyScript::default()
        };
        let read = DummyScript::read(&state_of(&negative_zero));
        assert_eq!(
            read.base_yaw_deg.to_bits(),
            0,
            "written as the wire delivers"
        );
    }

    #[test]
    fn same_state_and_time_give_identical_boxes() {
        // Two independent evaluations, as game and cgame make
        // them, agree bit for bit over a seeded sweep.
        let mut rng = Rng(1337);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for _ in 0..512 {
            let state = state_of(&script(&mut rng));
            let t = (rng.next() % 200_000) as i32;
            dummy_hit_boxes(&state, t, &mut a);
            dummy_hit_boxes(&state, t, &mut b);
            assert_eq!(a.len(), RIG.len());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(bits(x), bits(y));
            }
        }
    }

    #[test]
    fn first_seen_mid_lean_equals_continuous() {
        // A watcher that evaluated every 50 ms frame since the
        // script started, and a newcomer that evaluates only at
        // the frame it first sees the dummy, agree at that frame:
        // the derivation carries no history.
        let mut rng = Rng(42);
        let (mut watched, mut fresh) = (Vec::new(), Vec::new());
        for _ in 0..32 {
            let s = DummyScript {
                lean_period_ms: 2000,
                lean_amplitude_deg: 35.0,
                ..script(&mut rng)
            };
            let state = state_of(&s);
            // A quarter period in: peak lean.
            let first_seen = s.start_ms + 500 + 2000 * (rng.next() % 5) as i32;
            let mut t = s.start_ms;
            while t <= first_seen {
                dummy_hit_boxes(&state, t, &mut watched);
                t += 50;
            }
            dummy_hit_boxes(&state, first_seen, &mut watched);
            dummy_hit_boxes(&state, first_seen, &mut fresh);
            assert_eq!(
                watched.iter().map(bits).collect::<Vec<_>>(),
                fresh.iter().map(bits).collect::<Vec<_>>()
            );
            let pose = dummy_pose(&s, first_seen);
            assert!(
                (pose.lean_deg - 35.0).abs() < 1e-3,
                "mid-lean: {}",
                pose.lean_deg
            );
        }
    }

    #[test]
    fn upright_boxes_sit_inside_the_hull_and_a_lean_leaves_it() {
        let mut boxes = Vec::new();
        pose_hit_boxes(
            &DummyPose {
                yaw_deg: 0.0,
                lean_deg: 0.0,
            },
            &mut boxes,
        );
        for b in &boxes {
            for c in box_corners(b.center, b.rotation, b.half) {
                for a in 0..3 {
                    assert!(c[a] >= HULL_MINS[a] - 1e-4 && c[a] <= HULL_MAXS[a] + 1e-4);
                }
            }
        }
        pose_hit_boxes(
            &DummyPose {
                yaw_deg: 0.0,
                lean_deg: 35.0,
            },
            &mut boxes,
        );
        let head = boxes.iter().find(|b| b.part == PART_HEAD).unwrap();
        let reach = box_corners(head.center, head.rotation, head.half)
            .iter()
            .map(|c| c[1])
            .fold(f32::MIN, f32::max);
        assert!(reach > HULL_MAXS[1] + 3.0, "head reaches {reach}");
        // Leaning left empties the hull's upper right corner.
        let corner = [0.0, HULL_MINS[1] + 1.0, HULL_MAXS[2] - 1.0];
        assert!(boxes.iter().all(|b| !inside(b, corner)));
    }

    #[test]
    fn yaw_turns_the_whole_rig_about_the_origin() {
        let mut ahead = Vec::new();
        let mut turned = Vec::new();
        let lean = 20.0;
        pose_hit_boxes(
            &DummyPose {
                yaw_deg: 0.0,
                lean_deg: lean,
            },
            &mut ahead,
        );
        pose_hit_boxes(
            &DummyPose {
                yaw_deg: 90.0,
                lean_deg: lean,
            },
            &mut turned,
        );
        for (a, t) in ahead.iter().zip(&turned) {
            // (x, y) -> (-y, x)
            assert!((t.center[0] + a.center[1]).abs() < 1e-4);
            assert!((t.center[1] - a.center[0]).abs() < 1e-4);
            assert!((t.center[2] - a.center[2]).abs() < 1e-4);
        }
    }

    #[test]
    fn lean_cycle_and_turn_follow_the_script() {
        let s = DummyScript {
            start_ms: 1000,
            lean_period_ms: 4000,
            lean_amplitude_deg: 30.0,
            base_yaw_deg: 350.0,
            turn_rate_deg_s: 20.0,
        };
        let at = |t| dummy_pose(&s, t);
        assert!(at(1000).lean_deg.abs() < 1e-4);
        assert!((at(2000).lean_deg - 30.0).abs() < 1e-3);
        assert!((at(4000).lean_deg + 30.0).abs() < 1e-3);
        assert!(
            (at(1500).yaw_deg - 0.0).abs() < 1e-3,
            "wraps: {}",
            at(1500).yaw_deg
        );
        // Before the start the phase still wraps cleanly.
        assert!(at(0).lean_deg.is_finite());
    }

    #[test]
    fn solid_decodes_the_stock_hull() {
        // SV_LinkEntity encoding of the player hull.
        let solid = 15 | (24 << 8) | ((32 + 32) << 16);
        assert_eq!(decode_solid(solid), Some((HULL_MINS, HULL_MAXS)));
        assert_eq!(decode_solid(0), None);
    }

    #[test]
    fn feedback_round_trips() {
        for f in [
            Feedback::Hit {
                entity: 70,
                part: Some(PART_HEAD),
                damage: 60,
                health: 40,
            },
            Feedback::Hit {
                entity: 71,
                part: None,
                damage: 10,
                health: 0,
            },
            Feedback::Crate { entity: 80 },
            Feedback::Miss,
        ] {
            assert_eq!(Feedback::parse(&f.encode()), Some(f));
        }
        assert_eq!(Feedback::parse("print hi"), None);
        assert_eq!(part_name(Some(PART_HEAD)), "head");
    }

    fn bits(b: &HitBox) -> ([u32; 3], [u32; 4], [u32; 3], i32, u16) {
        (
            b.center.map(f32::to_bits),
            b.rotation.0.map(f32::to_bits),
            b.half.map(f32::to_bits),
            b.contents,
            b.part.0,
        )
    }

    fn inside(b: &HitBox, p: Vec3) -> bool {
        let [x, y, z, w] = normalize_quat(b.rotation).0;
        let local = rotate(Quat([-x, -y, -z, w]), sub(p, b.center));
        (0..3).all(|a| local[a].abs() <= b.half[a])
    }
}
