//! Guest memory codecs the cgame and ui dispatch share: the stock
//! structure layouts (`vmCvar_t`, `refEntity_t`, `refdef_t`,
//! `polyVert_t`, `orientation_t`, `fontInfo_t`, `snapshot_t`,
//! `usercmd_t`, `gameState_t`) read into and written from the typed
//! capability values. This is the decode half of the adapter: the
//! capability bodies live once in core (#127 review 1, B1), and
//! these are the only places a guest address meets them.

use alloc::vec::Vec;

use contracts::{
    Font, GameFault, PointLight, SceneEntity, SceneVertex, SceneView, ShaderHandle, SkinHandle,
    SnapshotView, UserCmd, Vec3,
};
use engine::cvars::GuestCopy;
use engine::guest::{BufferFill, GuestAccess};
use engine::output::Fault;

pub(crate) const GLCONFIG_SIZE: usize = 1024 * 3 + 8192 + 17 * 4;
pub(crate) const GAMESTATE_SIZE: usize = 1024 * 4 + 16000 + 4;
pub(crate) const SNAPSHOT_SIZE: usize = 12 + 32 + 117 * 4 + 4 + 256 * 52 * 4 + 8;

/// A contract fault as the trap layer's fault.
pub(crate) fn fault(fault: GameFault) -> Fault {
    match fault {
        GameFault::Drop(text) => Fault::Drop(text),
        GameFault::Fatal(text) => Fault::Fatal(text),
    }
}

/// A guest `vec3_t` pointer; a null pointer reads as the origin,
/// as the retained service legs read it.
pub(crate) fn vec3(guest: &dyn GuestAccess, addr: i32) -> Vec3 {
    if addr == 0 {
        return [0.0; 3];
    }
    guest.vec3(addr as u32)
}

pub(crate) fn vec3_bytes(v: Vec3) -> [u8; 12] {
    let mut out = [0u8; 12];
    for (i, c) in v.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&c.to_le_bytes());
    }
    out
}

/// `vmCvar_t` guest copy: handle, modification count, value,
/// integer, string[256]. A null pointer writes nothing.
pub(crate) fn write_cvar_copy(guest: &mut dyn GuestAccess, addr: i32, copy: &GuestCopy) {
    if addr == 0 {
        return;
    }
    let at = addr as u32;
    guest.set_word(at, copy.handle);
    guest.set_word(at + 4, copy.modification_count);
    guest.set_float(at + 8, copy.value);
    guest.set_word(at + 12, copy.integer);
    guest.write_buffer(at + 16, 256, &copy.string, BufferFill::Strncpyz);
}

/// `refEntity_t`, 140 bytes.
pub(crate) fn read_ref_entity(guest: &dyn GuestAccess, at: u32) -> SceneEntity {
    let mut shader_rgba = [0u8; 4];
    guest.bytes(at + 116, &mut shader_rgba);
    SceneEntity {
        kind: guest.word(at),
        render_fx: guest.word(at + 4),
        model: contracts::ModelHandle(guest.word(at + 8)),
        lighting_origin: guest.vec3(at + 12),
        shadow_plane: guest.float(at + 24),
        axis: [
            guest.vec3(at + 28),
            guest.vec3(at + 40),
            guest.vec3(at + 52),
        ],
        non_normalized_axes: guest.word(at + 64) != 0,
        origin: guest.vec3(at + 68),
        frame: guest.word(at + 80),
        old_origin: guest.vec3(at + 84),
        old_frame: guest.word(at + 96),
        back_lerp: guest.float(at + 100),
        skin_num: guest.word(at + 104),
        custom_skin: SkinHandle(guest.word(at + 108)),
        custom_shader: ShaderHandle(guest.word(at + 112)),
        shader_rgba,
        shader_tex_coord: [guest.float(at + 120), guest.float(at + 124)],
        shader_time: guest.float(at + 128),
        radius: guest.float(at + 132),
        rotation: guest.float(at + 136),
    }
}

/// `refdef_t`, 368 bytes.
pub(crate) fn read_ref_def(guest: &dyn GuestAccess, at: u32) -> SceneView {
    let mut areamask = [0u8; 32];
    guest.bytes(at + 80, &mut areamask);
    let mut text = [[0u8; 32]; 8];
    for (i, row) in text.iter_mut().enumerate() {
        guest.bytes(at + 112 + (i * 32) as u32, row);
    }
    SceneView {
        x: guest.word(at),
        y: guest.word(at + 4),
        width: guest.word(at + 8),
        height: guest.word(at + 12),
        fov_x: guest.float(at + 16),
        fov_y: guest.float(at + 20),
        view_origin: guest.vec3(at + 24),
        view_axis: [
            guest.vec3(at + 36),
            guest.vec3(at + 48),
            guest.vec3(at + 60),
        ],
        time_ms: guest.word(at + 72),
        flags: guest.word(at + 76),
        areamask,
        text,
    }
}

/// Polygon `poly` of a `polyVert_t` array of `num_verts` per poly.
pub(crate) fn read_poly(
    guest: &dyn GuestAccess,
    base: u32,
    poly: usize,
    num_verts: usize,
) -> Vec<SceneVertex> {
    (0..num_verts)
        .map(|v| {
            let at = base + ((poly * num_verts + v) * 24) as u32;
            let mut modulate = [0u8; 4];
            guest.bytes(at + 20, &mut modulate);
            SceneVertex {
                xyz: guest.vec3(at),
                st: [guest.float(at + 12), guest.float(at + 16)],
                modulate,
            }
        })
        .collect()
}

/// `orientation_t`: origin, then axis[3].
pub(crate) fn write_orientation(
    guest: &mut dyn GuestAccess,
    at: u32,
    axis: &[Vec3; 3],
    origin: Vec3,
) {
    guest.write_bytes(at, &vec3_bytes(origin));
    for (i, row) in axis.iter().enumerate() {
        guest.write_bytes(at + 12 + (i * 12) as u32, &vec3_bytes(*row));
    }
}

/// `fontInfo_t`: glyphs[256] of `glyphInfo_t` (12 words +
/// shaderName[32] = 80 bytes), glyphScale, name[64].
pub(crate) fn write_font(guest: &mut dyn GuestAccess, at: u32, font: &Font) {
    for (i, glyph) in font.glyphs.iter().take(256).enumerate() {
        let g = at + (i * 80) as u32;
        guest.set_word(g, glyph.height);
        guest.set_word(g + 4, glyph.top);
        guest.set_word(g + 8, glyph.bottom);
        guest.set_word(g + 12, glyph.pitch);
        guest.set_word(g + 16, glyph.x_skip);
        guest.set_word(g + 20, glyph.image_width);
        guest.set_word(g + 24, glyph.image_height);
        guest.set_float(g + 28, glyph.s);
        guest.set_float(g + 32, glyph.t);
        guest.set_float(g + 36, glyph.s2);
        guest.set_float(g + 40, glyph.t2);
        guest.set_word(g + 44, glyph.shader.0);
        guest.write_bytes(g + 48, &glyph.shader_name);
    }
    let tail = at + (256 * 80) as u32;
    guest.set_float(tail, font.glyph_scale);
    guest.write_bytes(tail + 4, &font.name);
}

/// The three outs of `CG_R_LIGHTFORPOINT`.
pub(crate) fn write_light(guest: &mut dyn GuestAccess, outs: [i32; 3], light: &PointLight) {
    guest.write_bytes(outs[0] as u32, &vec3_bytes(light.ambient));
    guest.write_bytes(outs[1] as u32, &vec3_bytes(light.directed));
    guest.write_bytes(outs[2] as u32, &vec3_bytes(light.direction));
}

/// `snapshot_t` image of a lent snapshot view.
pub(crate) fn snapshot_bytes(snap: &SnapshotView<'_>) -> Vec<u8> {
    let mut out = alloc::vec![0u8; SNAPSHOT_SIZE];
    fn put(out: &mut [u8], at: usize, value: i32) {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    put(&mut out, 0, snap.snap_flags);
    put(&mut out, 4, snap.ping);
    put(&mut out, 8, snap.server_time_ms);
    let mask = snap.areamask.len().min(32);
    out[12..12 + mask].copy_from_slice(&snap.areamask[..mask]);
    for (i, word) in snap.player.iter().enumerate() {
        put(&mut out, 44 + i * 4, word.as_i32());
    }
    let entities_at = 44 + 117 * 4;
    put(&mut out, entities_at, snap.entities.len().min(256) as i32);
    for (e, entity) in snap.entities.iter().take(256).enumerate() {
        for (i, word) in entity.iter().enumerate() {
            put(&mut out, entities_at + 4 + (e * 52 + i) * 4, word.as_i32());
        }
    }
    let tail = SNAPSHOT_SIZE - 8;
    // numServerCommands is not tracked separately in C either:
    // snapshot_t carries it but CL_GetSnapshot never writes it.
    put(&mut out, tail, 0);
    put(&mut out, tail + 4, snap.server_command_sequence);
    out
}

/// `usercmd_t`, 24 bytes.
pub(crate) fn usercmd_bytes(cmd: &UserCmd) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[0..4].copy_from_slice(&cmd.server_time.to_le_bytes());
    for (i, angle) in cmd.angles.iter().enumerate() {
        out[4 + i * 4..8 + i * 4].copy_from_slice(&angle.to_le_bytes());
    }
    out[16..20].copy_from_slice(&cmd.buttons.to_le_bytes());
    out[20] = cmd.weapon;
    out[21] = cmd.forward as u8;
    out[22] = cmd.right as u8;
    out[23] = cmd.up as u8;
    out
}

/// `gameState_t` image from configstrings 0..1024: offsets,
/// packed strings (first byte reserved for empty), dataCount, as
/// `CL_ConfigstringModified` packs it.
pub(crate) fn gamestate_bytes(configstring: impl Fn(u32) -> Vec<u8>) -> Vec<u8> {
    let mut out = alloc::vec![0u8; GAMESTATE_SIZE];
    let mut data_count = 1usize;
    for i in 0..1024u32 {
        let value = configstring(i);
        if value.is_empty() {
            continue;
        }
        let i = i as usize;
        out[i * 4..i * 4 + 4].copy_from_slice(&(data_count as i32).to_le_bytes());
        let at = 4096 + data_count;
        out[at..at + value.len()].copy_from_slice(&value);
        data_count += value.len() + 1;
    }
    let at = GAMESTATE_SIZE - 4;
    out[at..].copy_from_slice(&(data_count as i32).to_le_bytes());
    out
}

/// `Cvar_Update` of the guest copy at `at` (cvar.c:1393) through
/// `Cvars::read`, the server adapter's shape: an unchanged copy is
/// left alone, a changed one is rewritten whole. `count` is the
/// guest's modification count (`-1` for the first copy a
/// registration writes, which always lands).
pub(crate) fn cvar_copy(
    cvars: &dyn contracts::Cvars,
    handle: i32,
    count: i32,
) -> Result<Option<GuestCopy>, Fault> {
    let read = cvars
        .read(contracts::CvarHandle(handle as u32))
        .map_err(fault)?;
    let Some(read) = read else {
        return Ok(None); // cleared by a cvar_restart
    };
    if read.modification_count == count {
        return Ok(None);
    }
    if read.string.len() + 1 > engine::cvars::GUEST_TEXT {
        return Err(Fault::Drop(alloc::format!(
            "Cvar_Update: src {} length {} exceeds MAX_CVAR_VALUE_STRING",
            alloc::string::String::from_utf8_lossy(read.string),
            read.string.len()
        )));
    }
    Ok(Some(GuestCopy {
        handle,
        modification_count: read.modification_count,
        value: read.value,
        integer: read.integer,
        string: read.string.to_vec(),
    }))
}

/// `qtime_t` (nine words) at `at` unless null; answers the seconds.
pub(crate) fn write_real_time(
    guest: &mut dyn GuestAccess,
    at: i32,
    time: &contracts::RealTime,
) -> i32 {
    if at != 0 {
        let fields = [
            time.sec, time.min, time.hour, time.mday, time.mon, time.year, time.wday, time.yday,
            time.isdst,
        ];
        for (i, field) in fields.iter().enumerate() {
            guest.set_word((at as u32).wrapping_add(4 * i as u32), *field);
        }
    }
    time.seconds
}
