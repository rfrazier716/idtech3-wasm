//! Push-cube shared side: the movement tuning, angle math and
//! wire-word schema both native sides of the proof game use
//! (#127, slice S4 #203).
//!
//! Why a shared crate instead of duplication (fill decision,
//! recorded on #203): server movement and client prediction must
//! agree on wish direction, friction and acceleration or the
//! predicted view judders against every snapshot, and the two
//! sides cannot name each other (guardrails `game sides`). A
//! game-tier crate with `side = "shared"` is the shape the tier
//! table already allows for exactly this (the `bg_*` shape
//! upstream Quake III uses). It is not an SDK crate: nothing here
//! is reusable by another game, and no `sdk` tier crate exists in
//! this campaign.
//!
//! What is not shared: collision. The server slides against the
//! world through its `world` capability and pushes the cube; the
//! client has no trace capability (contracts deliberately name
//! none) and predicts by integrating the same velocity step
//! without collision, as the QVM cgame did. That divergence is
//! inherent to pushing and snapshots correct it.
#![no_std]
#![forbid(unsafe_code)]

use contracts::Vec3;

/// Movement tuning: the Quake III run values the QVM proof used
/// (speed 320, gravity 800, jump 270, accelerate 10, air
/// accelerate 1, friction 6).
pub const SPEED: f32 = 320.0;
pub const GRAVITY: f32 = 800.0;
pub const JUMP_VELOCITY: f32 = 270.0;
pub const ACCELERATE: f32 = 10.0;
pub const AIR_ACCELERATE: f32 = 1.0;
pub const FRICTION: f32 = 6.0;

/// Player bounding box, as the QVM game published it.
pub const PLAYER_MINS: Vec3 = [-15.0, -15.0, -24.0];
pub const PLAYER_MAXS: Vec3 = [15.0, 15.0, 32.0];
pub const VIEW_HEIGHT: i32 = 26;

/// Entity types the game publishes (`entityType_t`, bg_public.h).
pub const ET_PLAYER: i32 = 1;
pub const ET_MOVER: i32 = 4;
pub const ET_INVISIBLE: i32 = 10;

/// Contents bits (`surfaceflags.h`) and the player trace mask.
pub const CONTENTS_SOLID: i32 = 1;
pub const CONTENTS_PLAYERCLIP: i32 = 0x10000;
pub const CONTENTS_BODY: i32 = 0x2000000;
pub const MASK_PLAYERSOLID: i32 = CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY;

/// Stock numbers: no entity, and the world.
pub const ENTITYNUM_NONE: i32 = 1023;
pub const ENTITYNUM_WORLD: i32 = 1022;

/// `entityState_t` word indices this game reads or writes. The
/// contracts carry the wire layout uninterpreted; which word
/// means what is the game's schema, so it lives here where both
/// sides share it. Indices are the stock field order (the same
/// order `netcode`'s delta table names).
pub mod entity_word {
    pub const NUMBER: usize = 0;
    pub const E_TYPE: usize = 1;
    pub const POS_TR_TYPE: usize = 3;
    pub const POS_TR_TIME: usize = 4;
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
    pub const WEAPON: usize = 48;
}

/// `playerState_t` word indices this game reads or writes, same
/// reasoning as [`entity_word`].
pub mod player_word {
    pub const COMMAND_TIME: usize = 0;
    pub const PM_TYPE: usize = 1;
    pub const ORIGIN: usize = 5;
    pub const VELOCITY: usize = 8;
    pub const GRAVITY: usize = 12;
    pub const SPEED: usize = 13;
    pub const DELTA_ANGLES: usize = 14;
    pub const GROUND_ENTITY_NUM: usize = 17;
    pub const CLIENT_NUM: usize = 35;
    pub const WEAPON: usize = 36;
    pub const VIEW_ANGLES: usize = 38;
    pub const VIEW_HEIGHT: usize = 41;
    pub const STATS: usize = 46;
}

/// Trajectory types (`trType_t`).
pub const TR_STATIONARY: i32 = 0;
pub const TR_INTERPOLATE: i32 = 1;

/// Configstring indices the server publishes (bg_public.h).
pub const CS_MESSAGE: u32 = 3;
pub const CS_GAME_VERSION: u32 = 20;
pub const CS_LEVEL_START_TIME: u32 = 21;
pub const CS_MODELS: u32 = 32;
/// `CS_SERVERINFO`, where the client reads `mapname`.
pub const CS_SERVERINFO: u32 = 0;

/// The map both sides agree on: the client queues `map pushcube`
/// from its shell and loads `maps/pushcube.bsp` in session; the
/// server spawns whatever map the host loaded and reads its
/// entity lump, so only the client names it.
pub const MAP_NAME: &str = "pushcube";

/// Square root by Newton iteration from a bit approximation.
/// Deterministic, no libm: game crates are `no_std` and the
/// guardrails keep nondeterministic dependencies out.
pub fn sqrtf(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut guess = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..4 {
        guess = 0.5 * (guess + x / guess);
    }
    guess
}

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

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn length(a: Vec3) -> f32 {
    sqrtf(dot(a, a))
}

/// Forward and right for a yaw in degrees (pitch and roll zero,
/// as movement uses). Positive rightmove strafes right.
pub fn yaw_vectors(yaw_degrees: f32) -> (Vec3, Vec3) {
    let angle = yaw_degrees * (core::f32::consts::TAU / 360.0);
    let (sy, cy) = (sinf(angle), cosf(angle));
    ([cy, sy, 0.0], [sy, -cy, 0.0])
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

pub fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

pub fn angle2short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

/// One horizontal velocity step: ground friction, then
/// acceleration toward the wish direction from the move axes.
/// The server runs this before its slide; the client runs the
/// same step for prediction. Vertical motion is the caller's:
/// the server applies gravity and jump, prediction keeps the
/// snapshot's height.
pub fn accelerate(
    velocity: Vec3,
    on_ground: bool,
    yaw_degrees: f32,
    forward_move: i32,
    right_move: i32,
    dt: f32,
) -> Vec3 {
    let mut velocity = velocity;
    if on_ground {
        let speed = sqrtf(velocity[0] * velocity[0] + velocity[1] * velocity[1]);
        if speed > 0.0 {
            let drop = speed * FRICTION * dt;
            let keep = if speed - drop > 0.0 {
                (speed - drop) / speed
            } else {
                0.0
            };
            velocity[0] *= keep;
            velocity[1] *= keep;
        }
    }
    let (forward, right) = yaw_vectors(yaw_degrees);
    let mut wish_dir = [
        forward[0] * forward_move as f32 + right[0] * right_move as f32,
        forward[1] * forward_move as f32 + right[1] * right_move as f32,
        0.0,
    ];
    let wish_len = length(wish_dir);
    let mut wish_speed = 0.0;
    if wish_len > 0.0 {
        wish_dir = scale(wish_dir, 1.0 / wish_len);
        wish_speed = wish_len * (SPEED / 127.0);
        if wish_speed > SPEED {
            wish_speed = SPEED;
        }
    }
    let accel = if on_ground {
        ACCELERATE
    } else {
        AIR_ACCELERATE
    };
    let current = dot(velocity, wish_dir);
    let add_speed = wish_speed - current;
    if add_speed > 0.0 {
        let mut accel_speed = accel * dt * wish_speed;
        if accel_speed > add_speed {
            accel_speed = add_speed;
        }
        velocity = ma(velocity, accel_speed, wish_dir);
    }
    velocity
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqrt_and_trig_are_close() {
        assert!((sqrtf(2.0) - core::f32::consts::SQRT_2).abs() < 0.0001);
        assert!((sinf(core::f32::consts::FRAC_PI_2) - 1.0).abs() < 0.001);
        assert!((cosf(0.0) - 1.0).abs() < 0.001);
        assert!((atan2f(3.0, 4.0) - 0.6435).abs() < 0.001);
        assert!((atan2f(4.0, 3.0) - 0.9273).abs() < 0.001);
    }

    #[test]
    fn accelerate_reaches_run_speed_and_friction_stops() {
        let mut velocity = [0.0; 3];
        for _ in 0..100 {
            velocity = accelerate(velocity, true, 0.0, 127, 0, 0.02);
        }
        assert!(velocity[0] > 300.0 && velocity[0] <= SPEED);
        for _ in 0..200 {
            velocity = accelerate(velocity, true, 0.0, 0, 0, 0.02);
        }
        assert!(length(velocity) < 1.0);
    }

    #[test]
    fn yaw_zero_faces_positive_x_and_right_is_negative_y() {
        let (forward, right) = yaw_vectors(0.0);
        assert!(forward[0] > 0.99 && forward[1].abs() < 0.01);
        assert!(right[1] < -0.99);
    }
}
