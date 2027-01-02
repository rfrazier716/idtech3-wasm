//! Sandbox shared side: what the server and client halves of the
//! game agree on. It names the map, the spawn classname the map
//! must carry, the wire-word indices each half reads or writes,
//! and the small angle math both need. Contracts only; neither
//! half can name the other (guardrails `game sides`), so anything
//! both must agree on lives here.
//!
//! The angle math is its own copy, not a dependency on the frozen
//! push-cube crates: games are independent and deletable.
#![no_std]
#![forbid(unsafe_code)]

use contracts::Vec3;

pub mod mover_wire;
pub mod walk;

// ANCHOR: map_contract
/// The map both sides agree on. The client queues `map range`
/// from its menu; the server spawns whatever map the host loaded
/// and reads its entity lump, so only the client names it.
pub const MAP_NAME: &str = "range";

/// The entity classname the map must carry for the server to place
/// the player. The engine does not know it: the engine only hands
/// the game the map's entity lump, and every classname in it is
/// the game's own vocabulary.
pub const SPAWN_CLASSNAME: &str = "sandbox_spawn";
// ANCHOR_END: map_contract

// ANCHOR: trigger_classnames
/// The second map: the obstacle course. The client's menu offers it
/// beside the range; everything the server reads from either map is
/// the map's own entity lump and script file.
pub const COURSE_MAP_NAME: &str = "course";

/// The classnames the game interprets as triggers. A jump pad and a
/// teleporter are brush volumes; each names its destination with a
/// `target` key, and the destination is a point entity whose
/// `targetname` matches: the apex of the leap for a pad, the exit
/// (`origin` and `angle`) for a teleporter.
pub const JUMP_PAD_CLASSNAME: &str = "sandbox_jump_pad";
pub const TARGET_CLASSNAME: &str = "sandbox_target";
pub const TELEPORTER_CLASSNAME: &str = "sandbox_teleporter";
pub const TELEPORT_DEST_CLASSNAME: &str = "sandbox_teleport_dest";
// ANCHOR_END: trigger_classnames

// ANCHOR: script_classnames
/// The classnames whose behavior the map's script gives them. A touch
/// volume, a button and a hazard are trigger volumes that tell the
/// script "touched"; a relay is a point that passes "use" along; a
/// door and a platform are brush movers that move when "used". The
/// classname says what the entity is made of. What it does when
/// touched or used is named by an `on_touch` or `on_use` key in the
/// lump and written in the map's script file.
pub const TOUCH_CLASSNAME: &str = "sandbox_trigger_touch";
pub const BUTTON_CLASSNAME: &str = "sandbox_button";
pub const HAZARD_CLASSNAME: &str = "sandbox_hazard";
pub const RELAY_CLASSNAME: &str = "sandbox_relay";
pub const DOOR_CLASSNAME: &str = "sandbox_door";
pub const PLATFORM_CLASSNAME: &str = "sandbox_platform";
// ANCHOR_END: script_classnames

/// Player bounding box and eye height, in world units.
pub const PLAYER_MINS: Vec3 = [-15.0, -15.0, -24.0];
pub const PLAYER_MAXS: Vec3 = [15.0, 15.0, 32.0];
pub const VIEW_HEIGHT: i32 = 26;

/// Entity types the game publishes (`entityType_t`, bg_public.h).
pub const ET_PLAYER: i32 = 1;
pub const ET_MOVER: i32 = 4;
pub const ET_INVISIBLE: i32 = 10;

/// Contents bit the player's body carries, and the stock numbers
/// for "no entity" and "the world".
pub const CONTENTS_BODY: i32 = 0x2000000;
pub const ENTITYNUM_NONE: i32 = 1023;
pub const ENTITYNUM_WORLD: i32 = 1022;

/// `entityState_t` word indices this game writes. The contracts
/// carry the wire layout uninterpreted; which word means what is
/// the game's schema, so it lives here where both sides share it.
pub mod entity_word {
    pub const NUMBER: usize = 0;
    pub const E_TYPE: usize = 1;
    pub const POS_TR_TYPE: usize = 3;
    pub const POS_TR_TIME: usize = 4;
    pub const POS_TR_DURATION: usize = 5;
    pub const POS_TR_BASE: usize = 6;
    pub const POS_TR_DELTA: usize = 9;
    pub const APOS_TR_TYPE: usize = 12;
    pub const APOS_TR_BASE: usize = 15;
    pub const ORIGIN: usize = 23;
    pub const ANGLES: usize = 29;
    pub const GROUND_ENTITY_NUM: usize = 37;
    pub const MODEL_INDEX: usize = 40;
    pub const CLIENT_NUM: usize = 42;
    pub const SOLID: usize = 44;
}

/// `playerState_t` word indices this game reads or writes.
pub mod player_word {
    pub const COMMAND_TIME: usize = 0;
    pub const ORIGIN: usize = 5;
    pub const VELOCITY: usize = 8;
    pub const GRAVITY: usize = 12;
    pub const SPEED: usize = 13;
    pub const DELTA_ANGLES: usize = 14;
    pub const GROUND_ENTITY_NUM: usize = 17;
    pub const EFLAGS: usize = 26;
    pub const CLIENT_NUM: usize = 35;
    pub const VIEW_ANGLES: usize = 38;
    pub const VIEW_HEIGHT: usize = 41;
    /// The first of the sixteen `stats` words. Stock uses them for
    /// health and ammunition; this game has neither, so the server
    /// publishes the course timer in them (see [`super::timer`]).
    pub const STATS: usize = 46;
}

// ANCHOR: timer_words
/// The course timer as the server publishes it: seven `stats` words.
/// The server owns the clock and its arithmetic; the client reads
/// these words and draws them, and never measures time itself.
///
/// The wire carries each `stats` word as a signed 16-bit short, as
/// stock does for health and ammunition: a value past 32767 comes out
/// the other end negative. A time in milliseconds is over that in
/// half a minute, so each one travels as two words of 15 bits
/// ([`split`]) and the client joins them again ([`join`]).
pub mod timer {
    use super::player_word::STATS;

    /// No run has begun yet in this session.
    pub const IDLE: i32 = 0;
    /// A run is in progress; `START` is when it began.
    pub const RUNNING: i32 = 1;
    /// The last run ended; `ELAPSED` is its time.
    pub const FINISHED: i32 = 2;

    /// One of `IDLE`, `RUNNING`, `FINISHED`.
    pub const STATE: usize = STATS;
    /// Server time, in milliseconds, at which the run began (two
    /// words: low, then high).
    pub const START: usize = STATS + 1;
    /// The last finished run's time, in milliseconds (two words).
    pub const ELAPSED: usize = STATS + 3;
    /// The fastest finished run this session, in milliseconds, or 0
    /// when no run has finished (two words).
    pub const BEST: usize = STATS + 5;

    const LOW_BITS: u32 = 15;
    const LOW_MASK: i32 = (1 << LOW_BITS) - 1;

    /// A time as the low and high words that carry it: 15 bits each,
    /// so each survives the wire as a non-negative short. Good for
    /// times up to 2^30 milliseconds, twelve days of server time.
    pub fn split(ms: i32) -> [i32; 2] {
        let ms = ms.max(0);
        [ms & LOW_MASK, (ms >> LOW_BITS) & LOW_MASK]
    }

    /// The time [`split`] made, from its two words.
    pub fn join(low: i32, high: i32) -> i32 {
        (high & LOW_MASK) << LOW_BITS | (low & LOW_MASK)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_time_survives_a_trip_through_two_shorts() {
            for ms in [
                0,
                1,
                32_767,
                32_768,
                65_536,
                123_456,
                3_600_000,
                (1 << 30) - 1,
            ] {
                let [low, high] = split(ms);
                assert!(low <= i16::MAX as i32 && high <= i16::MAX as i32);
                assert_eq!(join(low as i16 as i32, high as i16 as i32), ms);
            }
        }

        #[test]
        fn a_negative_time_is_nothing() {
            assert_eq!(split(-5), [0, 0]);
        }
    }
}
// ANCHOR_END: timer_words

/// The `eFlags` bit a teleport flips (`EF_TELEPORT_BIT`). The bit
/// itself means nothing; a client that sees it differ between two
/// snapshots knows the player was moved in between.
pub const EF_TELEPORT_BIT: i32 = 4;

/// Trajectory types (`trType_t`).
pub const TR_STATIONARY: i32 = 0;
pub const TR_INTERPOLATE: i32 = 1;
pub const TR_LINEAR_STOP: i32 = 3;

/// Configstring indices the server publishes (bg_public.h).
pub const CS_SERVERINFO: u32 = 0;
pub const CS_MESSAGE: u32 = 3;
pub const CS_GAME_VERSION: u32 = 20;
pub const CS_LEVEL_START_TIME: u32 = 21;

fn reduce(x: f32) -> f32 {
    let mut r = x % core::f32::consts::TAU;
    if r > core::f32::consts::PI {
        r -= core::f32::consts::TAU;
    } else if r < -core::f32::consts::PI {
        r += core::f32::consts::TAU;
    }
    r
}

/// Sine via a 7th-degree polynomial on [-pi/2, pi/2] with
/// quadrant folding, the same shape the QVM movement guest used.
pub fn sinf(x: f32) -> f32 {
    let mut r = reduce(x);
    if r > core::f32::consts::FRAC_PI_2 {
        r = core::f32::consts::PI - r;
    } else if r < -core::f32::consts::FRAC_PI_2 {
        r = -core::f32::consts::PI - r;
    }
    let r2 = r * r;
    r * (1.0 + r2 * (-1.0 / 6.0 + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0))))
}

pub fn cosf(x: f32) -> f32 {
    sinf(x + core::f32::consts::FRAC_PI_2)
}

/// `atan2` by range reduction and a Taylor series, for the
/// client's vertical field of view. Only the first quadrant
/// ratio matters there, but the general shape is short.
pub fn atan2f(y: f32, x: f32) -> f32 {
    if x == 0.0 {
        return if y > 0.0 {
            core::f32::consts::FRAC_PI_2
        } else if y < 0.0 {
            -core::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
    }
    let atan = |t: f32| {
        // atan(t) = pi/2 - atan(1/t) past 1 keeps the series in
        // its fast region.
        let (t, flip) = if t > 1.0 || t < -1.0 {
            (1.0 / t, true)
        } else {
            (t, false)
        };
        let t2 = t * t;
        let series = t
            * (1.0
                + t2 * (-1.0 / 3.0
                    + t2 * (1.0 / 5.0
                        + t2 * (-1.0 / 7.0 + t2 * (1.0 / 9.0 + t2 * (-1.0 / 11.0 + t2 / 13.0))))));
        if flip {
            if series >= 0.0 {
                core::f32::consts::FRAC_PI_2 - series
            } else {
                -core::f32::consts::FRAC_PI_2 - series
            }
        } else {
            series
        }
    };
    let angle = atan(y / x);
    if x < 0.0 {
        if y >= 0.0 {
            angle + core::f32::consts::PI
        } else {
            angle - core::f32::consts::PI
        }
    } else {
        angle
    }
}

/// Orientation axis rows for view angles in degrees
/// (`AnglesToAxis`: axis[1] is negated right).
pub fn angles_to_axis(angles: Vec3) -> [Vec3; 3] {
    const DEG2RAD: f32 = core::f32::consts::TAU / 360.0;
    let (sy, cy) = (sinf(angles[1] * DEG2RAD), cosf(angles[1] * DEG2RAD));
    let (sp, cp) = (sinf(angles[0] * DEG2RAD), cosf(angles[0] * DEG2RAD));
    let (sr, cr) = (sinf(angles[2] * DEG2RAD), cosf(angles[2] * DEG2RAD));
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

// ANCHOR: horizontal_speed
/// How fast the player moves along the floor, in world units per
/// second: the length of the velocity with the vertical part left
/// out, the number a speedrunner calls "ups". It uses the movement
/// SDK's square root so the client and any test agree to the bit.
pub fn horizontal_speed(velocity: Vec3) -> f32 {
    movement::math::sqrt(velocity[0] * velocity[0] + velocity[1] * velocity[1])
}
// ANCHOR_END: horizontal_speed

pub fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

pub fn angle2short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_axis_at_zero_angles() {
        // cosf is sinf shifted a quarter turn, and the 7th-degree
        // polynomial is off by about 1.6e-4 at pi/2.
        let axis = angles_to_axis([0.0; 3]);
        assert!((axis[0][0] - 1.0).abs() < 1e-3);
        assert!((axis[1][1] - 1.0).abs() < 1e-3);
        assert!((axis[2][2] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn yaw_ninety_faces_plus_y() {
        let axis = angles_to_axis([0.0, 90.0, 0.0]);
        assert!(axis[0][0].abs() < 1e-3);
        assert!((axis[0][1] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn short_round_trip() {
        assert!((short2angle(16384) - 90.0).abs() < 1e-4);
        assert_eq!(angle2short(90.0), 16384);
    }

    #[test]
    fn speed_ignores_the_vertical_part() {
        assert_eq!(horizontal_speed([3.0, 4.0, 270.0]), 5.0);
        assert_eq!(horizontal_speed([0.0, 0.0, -800.0]), 0.0);
    }

    #[test]
    fn fov_from_aspect() {
        let fov_y = 2.0 * atan2f(480.0, 640.0) * 180.0 / core::f32::consts::PI;
        assert!((fov_y - 73.74).abs() < 0.1, "{fov_y}");
    }
}
