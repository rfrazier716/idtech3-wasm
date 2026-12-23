//! Rewrite-share instrumentation (issue #5).
//!
//! Every c-to-rust binder seam carries a one-line guard (inserted by
//! `tools/gen-rewrite-stats.py`). The guard counts crossings exactly and
//! times 1 in 16 calls per seam, so the overlay in
//! `web/rewrite-overlay.js` can estimate what share of frame time the
//! Rust rewrite serves. Counting is an increment on a boundary already
//! being crossed; timing is sampled because two clock reads per call
//! would distort the hot seams it measures.
//!
//! The counters live in C (`engine/code/qcommon/common.c`), not here:
//! the no-globals rule (rust/README.md) holds for the binder too, and
//! the C side is the caller that owns this state. The guard therefore
//! calls back into C on entry and exit; both calls are an increment, a
//! depth check, and (1 in 16) a clock read. Nested crossings count
//! exactly with inclusive sampled times; the headline total in C uses
//! only outermost crossings, so nested time is not double-counted there.
//! Nothing here feeds back into engine behavior, so ledgers and
//! determinism are untouched.

unsafe extern "C" {
    /// Counts one crossing of `seam` and pushes it on the C-side stack,
    /// with a sampled start time 1 in 16 calls. Void signatures keep the
    /// call on the existing invoke_vi host import; a double return would
    /// add invoke_d.
    fn idt3_rewrite_enter(seam: i32);
    /// Pops the crossing enter pushed.
    fn idt3_rewrite_exit();
}

// BEGIN GENERATED SEAM TABLE (tools/gen-rewrite-stats.py)
pub(crate) mod seam {
    pub(crate) const IDT3_RS_VM_LOAD: usize = 0;
    pub(crate) const IDT3_RS_VM_FREE: usize = 1;
    pub(crate) const IDT3_RS_VM_ENTER: usize = 2;
    pub(crate) const IDT3_RS_VM_RUN: usize = 3;
    pub(crate) const IDT3_RS_MSG_WRITE_BITS: usize = 4;
    pub(crate) const IDT3_RS_MSG_READ_BITS: usize = 5;
    pub(crate) const IDT3_RS_MSG_WRITE_DATA: usize = 6;
    pub(crate) const IDT3_RS_MSG_READ_DATA: usize = 7;
    pub(crate) const IDT3_RS_MSG_WRITE_TEXT: usize = 8;
    pub(crate) const IDT3_RS_MSG_READ_TEXT: usize = 9;
    pub(crate) const IDT3_RS_MSG_TEXT_KEY: usize = 10;
    pub(crate) const IDT3_RS_MSG_WRITE_COMMAND: usize = 11;
    pub(crate) const IDT3_RS_MSG_READ_COMMAND: usize = 12;
    pub(crate) const IDT3_RS_MSG_WRITE_ENTITY: usize = 13;
    pub(crate) const IDT3_RS_MSG_READ_ENTITY: usize = 14;
    pub(crate) const IDT3_RS_MSG_WRITE_PLAYER: usize = 15;
    pub(crate) const IDT3_RS_MSG_READ_PLAYER: usize = 16;
    pub(crate) const IDT3_RS_MSG_FIELD: usize = 17;
    pub(crate) const IDT3_RS_PACKET_RECODE: usize = 18;
    pub(crate) const IDT3_RS_CHAN_SEND: usize = 19;
    pub(crate) const IDT3_RS_CHAN_NEXT_FRAGMENT: usize = 20;
    pub(crate) const IDT3_RS_CHAN_ARRIVE: usize = 21;
    pub(crate) const IDT3_RS_FS_NEW: usize = 22;
    pub(crate) const IDT3_RS_FS_CLEAR: usize = 23;
    pub(crate) const IDT3_RS_PACK_LOCATE: usize = 24;
    pub(crate) const IDT3_RS_PACK_LOAD: usize = 25;
    pub(crate) const IDT3_RS_FS_EXPECTS_PACK: usize = 26;
    pub(crate) const IDT3_RS_FS_MOUNT_PACK: usize = 27;
    pub(crate) const IDT3_RS_FS_MOUNT_DIRECTORY: usize = 28;
    pub(crate) const IDT3_RS_FS_MOUNT_AT: usize = 29;
    pub(crate) const IDT3_RS_FS_FIND: usize = 30;
    pub(crate) const IDT3_RS_FS_FIND_IN: usize = 31;
    pub(crate) const IDT3_RS_FS_NEXT_MODULE: usize = 32;
    pub(crate) const IDT3_RS_FS_PURE_CHECKSUM_OF: usize = 33;
    pub(crate) const IDT3_RS_FS_OPEN: usize = 34;
    pub(crate) const IDT3_RS_FILE_READ: usize = 35;
    pub(crate) const IDT3_RS_FILE_SUPPLY: usize = 36;
    pub(crate) const IDT3_RS_FILE_SEEK: usize = 37;
    pub(crate) const IDT3_RS_FILE_POSITION: usize = 38;
    pub(crate) const IDT3_RS_FILE_CLOSE: usize = 39;
    pub(crate) const IDT3_RS_LIST_NEW: usize = 40;
    pub(crate) const IDT3_RS_FS_LIST: usize = 41;
    pub(crate) const IDT3_RS_LIST_ADD: usize = 42;
    pub(crate) const IDT3_RS_LIST_COUNT: usize = 43;
    pub(crate) const IDT3_RS_LIST_NAME: usize = 44;
    pub(crate) const IDT3_RS_LIST_FREE: usize = 45;
    pub(crate) const IDT3_RS_FS_DESCRIBE: usize = 46;
    pub(crate) const IDT3_RS_FS_FORGET_REFERENCES: usize = 47;
    pub(crate) const IDT3_RS_FS_SET_ALLOWED: usize = 48;
    pub(crate) const IDT3_RS_FS_FOLLOW_SERVER_ORDER: usize = 49;
    pub(crate) const IDT3_RS_FS_SET_SERVER_PACKS: usize = 50;
    pub(crate) const IDT3_RS_FS_SERVER_PACK: usize = 51;
    pub(crate) const IDT3_RS_CM_NEW: usize = 52;
    pub(crate) const IDT3_RS_CM_LOAD: usize = 53;
    pub(crate) const IDT3_RS_CM_CLEAR: usize = 54;
    pub(crate) const IDT3_RS_CM_COUNTS: usize = 55;
    pub(crate) const IDT3_RS_CM_INLINE_MODEL: usize = 56;
    pub(crate) const IDT3_RS_CM_TEMP_BOX: usize = 57;
    pub(crate) const IDT3_RS_CM_MODEL_BOUNDS: usize = 58;
    pub(crate) const IDT3_RS_CM_ENTITY_STRING: usize = 59;
    pub(crate) const IDT3_RS_CM_CLUSTER_PVS: usize = 60;
    pub(crate) const IDT3_RS_CM_SEES: usize = 61;
    pub(crate) const IDT3_RS_CM_LEAF_INFO: usize = 62;
    pub(crate) const IDT3_RS_CM_POINT_LEAF: usize = 63;
    pub(crate) const IDT3_RS_CM_BOX_LEAFNUMS: usize = 64;
    pub(crate) const IDT3_RS_CM_POINT_CONTENTS: usize = 65;
    pub(crate) const IDT3_RS_CM_TRACE: usize = 66;
    pub(crate) const IDT3_RS_CM_ADJUST_AREA_PORTAL: usize = 67;
    pub(crate) const IDT3_RS_CM_AREAS_CONNECTED: usize = 68;
    pub(crate) const IDT3_RS_CM_WRITE_AREA_BITS: usize = 69;
    pub(crate) const IDT3_RS_CM_DEBUG_SURFACE_BUILD: usize = 70;
    pub(crate) const IDT3_RS_CM_DEBUG_SURFACE_POLY: usize = 71;
    pub(crate) const IDT3_RS_SND_NEW: usize = 72;
    pub(crate) const IDT3_RS_SND_FREE: usize = 73;
    pub(crate) const IDT3_RS_SND_ENABLE_SESSION: usize = 74;
    pub(crate) const IDT3_RS_SND_SUSPEND: usize = 75;
    pub(crate) const IDT3_RS_SND_FLUSH: usize = 76;
    pub(crate) const IDT3_RS_SND_RESERVE: usize = 77;
    pub(crate) const IDT3_RS_SND_PROBE_COUNT: usize = 78;
    pub(crate) const IDT3_RS_SND_PROBE_ENTRY: usize = 79;
    pub(crate) const IDT3_RS_SND_PARSE_WAV_HEADER: usize = 80;
    pub(crate) const IDT3_RS_SND_INSTALL_WAV: usize = 81;
    pub(crate) const IDT3_RS_SND_INSTALL_PCM: usize = 82;
    pub(crate) const IDT3_RS_SND_MARK_MISSING: usize = 83;
    pub(crate) const IDT3_RS_SND_PLAY_SPATIAL: usize = 84;
    pub(crate) const IDT3_RS_SND_ATTACH_LOOP: usize = 85;
    pub(crate) const IDT3_RS_SND_HALT_LOOP: usize = 86;
    pub(crate) const IDT3_RS_SND_PRUNE_LOOPS: usize = 87;
    pub(crate) const IDT3_RS_SND_MOVE_ENTITY: usize = 88;
    pub(crate) const IDT3_RS_SND_UPDATE_LISTENER: usize = 89;
    pub(crate) const IDT3_RS_SND_PUSH_RAW: usize = 90;
    pub(crate) const IDT3_RS_SND_RESET_RAW: usize = 91;
    pub(crate) const IDT3_RS_SND_RAW_END: usize = 92;
    pub(crate) const IDT3_RS_SND_MUSIC_PULL_FRAMES: usize = 93;
    pub(crate) const IDT3_RS_SND_STEP_DMA: usize = 94;
    pub(crate) const IDT3_RS_SND_AVI_PCM: usize = 95;
    pub(crate) const IDT3_RS_SND_TAP_ENTRIES: usize = 96;
    pub(crate) const IDT3_RS_SND_INFO: usize = 97;
    pub(crate) const IDT3_RS_SND_ASSET_INFO: usize = 98;
    pub(crate) const IDT3_RS_SND_ACTIVE_VOICE: usize = 99;
    pub(crate) const IDT3_RS_MATERIALS_NEW: usize = 100;
    pub(crate) const IDT3_RS_MATERIALS_FREE: usize = 101;
    pub(crate) const IDT3_RS_MATERIALS_ADD: usize = 102;
    pub(crate) const IDT3_RS_MATERIALS_FINISH: usize = 103;
    pub(crate) const IDT3_RS_MATERIALS_FIND: usize = 104;
    pub(crate) const IDT3_RS_MARKS_NEW: usize = 105;
    pub(crate) const IDT3_RS_MARKS_FREE: usize = 106;
    pub(crate) const IDT3_RS_MARKS_ADD: usize = 107;
    pub(crate) const IDT3_RS_MARKS_PROJECT: usize = 108;
    pub(crate) const IDT3_RS_LIGHT_NEW: usize = 109;
    pub(crate) const IDT3_RS_LIGHT_FREE: usize = 110;
    pub(crate) const IDT3_RS_LIGHT_AT: usize = 111;
    pub(crate) const IDT3_RS_LIGHT_TOWARD: usize = 112;
    pub(crate) const IDT3_RS_LIGHT_ADD_LAMPS: usize = 113;
    pub(crate) const IDT3_RS_LIGHTS_PLACE: usize = 114;
    pub(crate) const IDT3_RS_LIGHTS_NEAR_BOX: usize = 115;
    pub(crate) const IDT3_RS_PROBE_NEAREST: usize = 116;
    pub(crate) const IDT3_RS_SIGHT_NEW: usize = 117;
    pub(crate) const IDT3_RS_SIGHT_FREE: usize = 118;
    pub(crate) const IDT3_RS_SIGHT_SELECT: usize = 119;
    pub(crate) const IDT3_RS_SIGHT_DOORS: usize = 120;
    pub(crate) const IDT3_RS_RIGS_NEW: usize = 121;
    pub(crate) const IDT3_RS_RIGS_FREE: usize = 122;
    pub(crate) const IDT3_RS_RIGS_ADD: usize = 123;
    pub(crate) const IDT3_RS_RIG_BOUNDS: usize = 124;
    pub(crate) const IDT3_RS_RIG_PLACE: usize = 125;
    pub(crate) const IDT3_RS_IMAGE_OPEN: usize = 126;
    pub(crate) const IDT3_RS_IMAGE_DECODE: usize = 127;
    pub(crate) const IDT3_RS_JPEG_START: usize = 128;
    pub(crate) const IDT3_RS_JPEG_FINISH: usize = 129;
    pub(crate) const IDT3_RS_JPEG_FREE: usize = 130;
    pub(crate) const IDT3_RS_CULL_BOX: usize = 131;
    pub(crate) const IDT3_RS_CULL_LOCAL_BOX: usize = 132;
    pub(crate) const IDT3_RS_CULL_BALL: usize = 133;
    pub(crate) const IDT3_RS_CULL_MODEL: usize = 134;
    pub(crate) const IDT3_RS_CULL_LOCAL_BALL: usize = 135;
    pub(crate) const IDT3_RS_NOISE_NEW: usize = 136;
    pub(crate) const IDT3_RS_NOISE_FREE: usize = 137;
    pub(crate) const IDT3_RS_NOISE_GET: usize = 138;
    pub(crate) const IDT3_RS_DRAW_ORDER: usize = 139;
    pub(crate) const IDT3_RS_MODEL_DETAIL: usize = 140;
    pub(crate) const IDT3_RS_ENTITY_SEAT: usize = 141;
    pub(crate) const IDT3_RS_TEXMOTION: usize = 142;
    pub(crate) const IDT3_RS_WAVE: usize = 143;
    pub(crate) const IDT3_RS_DEFORM: usize = 144;
    pub(crate) const IDT3_RS_DEFORM_NORMALS: usize = 145;
    pub(crate) const IDT3_RS_AUTOSPRITE: usize = 146;
    pub(crate) const IDT3_RS_AUTOSPRITE2: usize = 147;
    pub(crate) const IDT3_RS_LETTERING: usize = 148;
    pub(crate) const IDT3_RS_PICTURE_AXES: usize = 149;
    pub(crate) const IDT3_RS_VERTEX_FRAME: usize = 150;
    pub(crate) const IDT3_RS_VIEW_PLANES: usize = 151;
    pub(crate) const IDT3_RS_BOX_ON_PLANE_SIDE: usize = 152;
    pub(crate) const IDT3_RS_PARSE_TOKEN: usize = 153;
    pub(crate) const IDT3_RS_PROJECTION_SIDES: usize = 154;
    pub(crate) const IDT3_RS_PROJECTION_DEPTH: usize = 155;
    pub(crate) const IDT3_RS_VIEW_MATRIX: usize = 156;
    pub(crate) const IDT3_RS_BATCH_GATHER: usize = 157;
    pub(crate) const IDT3_RS_BATCH_STAMP: usize = 158;
    pub(crate) const IDT3_RS_BATCH_FAN: usize = 159;
    pub(crate) const IDT3_RS_BATCH_MESH: usize = 160;
    pub(crate) const IDT3_RS_PATCH_ALLOWED: usize = 161;
    pub(crate) const IDT3_RS_PATCH_KEEP: usize = 162;
    pub(crate) const IDT3_RS_BATCH_GRID: usize = 163;
    pub(crate) const IDT3_RS_FOG_VALUES: usize = 164;
    pub(crate) const IDT3_RS_FOG_COORDS: usize = 165;
    pub(crate) const IDT3_RS_BEAM: usize = 166;
    pub(crate) const IDT3_RS_BATCH_RIBBON: usize = 167;
    pub(crate) const IDT3_RS_RINGS: usize = 168;
    pub(crate) const IDT3_RS_BATCH_RING: usize = 169;
    pub(crate) const IDT3_RS_FOG_FADE: usize = 170;
    pub(crate) const IDT3_RS_SPRITE_QUAD: usize = 171;
    pub(crate) const IDT3_RS_PORTAL_VIEW: usize = 172;
    pub(crate) const IDT3_RS_SKY_REACH: usize = 173;
    pub(crate) const IDT3_RS_SKY_POINT: usize = 174;
    pub(crate) const IDT3_RS_SKY_CLOUDS: usize = 175;
    pub(crate) const IDT3_RS_SKY_CLOUD_COORDS: usize = 176;
    pub(crate) const IDT3_RS_FAR_CLIP: usize = 177;
    pub(crate) const IDT3_RS_PROJECTION_BOX: usize = 178;
    pub(crate) const IDT3_RS_PORTAL_CARRY: usize = 179;
    pub(crate) const IDT3_RS_FOG_HOLDING_BALL: usize = 180;
    pub(crate) const IDT3_RS_FOG_HOLDING_FRAME: usize = 181;
    pub(crate) const IDT3_RS_FOG_HOLDING_POLY: usize = 182;
    pub(crate) const IDT3_RS_FLARE_SIGHT: usize = 183;
    pub(crate) const IDT3_RS_CUBE_FACE: usize = 184;
    pub(crate) const IDT3_RS_BRIGHTNESS_NEW: usize = 185;
    pub(crate) const IDT3_RS_BRIGHTNESS_FREE: usize = 186;
    pub(crate) const IDT3_RS_BRIGHTNESS_RAMP: usize = 187;
    pub(crate) const IDT3_RS_BRIGHTNESS_SCREEN: usize = 188;
    pub(crate) const IDT3_RS_BRIGHTNESS_PICTURE: usize = 189;
    pub(crate) const IDT3_RS_HALVER_NEW: usize = 190;
    pub(crate) const IDT3_RS_HALVER_HALVE: usize = 191;
    pub(crate) const IDT3_RS_PICTURE_STRETCH: usize = 192;
    pub(crate) const IDT3_RS_OVERBRIGHT_BYTES: usize = 193;
    pub(crate) const IDT3_RS_OVERBRIGHT_FLOATS: usize = 194;
    pub(crate) const IDT3_RS_SPHERES_TOUCH: usize = 195;
    pub(crate) const IDT3_RS_SPHERES_AROUND: usize = 196;
    pub(crate) const IDT3_RS_NEXT_POWER_OF_TWO: usize = 197;
    pub(crate) const IDT3_RS_PATCH_GRID: usize = 198;
    pub(crate) const IDT3_RS_PATCH_NORMALS: usize = 199;
    pub(crate) const IDT3_RS_FLOAT_TO_HALF: usize = 200;
    pub(crate) const IDT3_RS_HALF_TO_FLOAT: usize = 201;
    pub(crate) const IDT3_RS_BLOCK_CHECKSUM: usize = 202;
    pub(crate) const IDT3_RS_MD5_HEX: usize = 203;
    pub(crate) const IDT3_RS_SV_CHOOSER_NEW: usize = 204;
    pub(crate) const IDT3_RS_SV_CHOOSE: usize = 205;
    pub(crate) const IDT3_RS_SV_TURN: usize = 206;
    pub(crate) const IDT3_RS_SV_WAIT: usize = 207;
    pub(crate) const IDT3_RS_SV_SECTORS_CLEAR: usize = 208;
    pub(crate) const IDT3_RS_SV_SECTORS_FILE: usize = 209;
    pub(crate) const IDT3_RS_SV_SECTORS_UNFILE: usize = 210;
    pub(crate) const IDT3_RS_SV_SECTORS_COUNT: usize = 211;
    pub(crate) const IDT3_RS_SV_SECTORS_FIND: usize = 212;
    pub(crate) const IDT3_RS_SV_TRACE: usize = 213;
    pub(crate) const IDT3_RS_SV_CONTACT: usize = 214;
    pub(crate) const IDT3_RS_SV_CONTENTS: usize = 215;
    pub(crate) const IDT3_RS_SV_LINK: usize = 216;
    pub(crate) const IDT3_RS_SV_SEES: usize = 217;
    pub(crate) const IDT3_RS_SV_REPORT: usize = 218;
    pub(crate) const IDT3_RS_SV_CS_NEW: usize = 219;
    pub(crate) const IDT3_RS_SV_CS_WIPE: usize = 220;
    pub(crate) const IDT3_RS_SV_CS_SEAT: usize = 221;
    pub(crate) const IDT3_RS_SV_CS_POST: usize = 222;
    pub(crate) const IDT3_RS_SV_CS_READ: usize = 223;
    pub(crate) const IDT3_RS_SV_CS_SETTLE: usize = 224;
    pub(crate) const IDT3_RS_SV_CS_NOTICE: usize = 225;
    pub(crate) const IDT3_RS_SV_PING: usize = 226;
    pub(crate) const IDT3_RS_SV_SILENCE: usize = 227;
    pub(crate) const IDT3_RS_SV_FLOOD: usize = 228;
    pub(crate) const IDT3_RS_SV_PACKET: usize = 229;
    pub(crate) const IDT3_RS_SV_COMMAND: usize = 230;
    pub(crate) const IDT3_RS_SV_MOVE_COUNT: usize = 231;
    pub(crate) const IDT3_RS_SV_MOVE_GATE: usize = 232;
    pub(crate) const IDT3_RS_SV_MOVE_DUE: usize = 233;
    pub(crate) const IDT3_RS_SV_TICK: usize = 234;
    pub(crate) const IDT3_RS_SV_SPEND: usize = 235;
    pub(crate) const IDT3_RS_SV_HOLD: usize = 236;
    pub(crate) const IDT3_RS_SV_TICK_WAIT: usize = 237;
    pub(crate) const IDT3_RS_SV_USERINFO: usize = 238;
    pub(crate) const IDT3_RS_SV_OUTBOX_NEW: usize = 239;
    pub(crate) const IDT3_RS_SV_OUTBOX_CLEAR: usize = 240;
    pub(crate) const IDT3_RS_SV_OUTBOX_POST: usize = 241;
    pub(crate) const IDT3_RS_SV_OUTBOX_READ: usize = 242;
    pub(crate) const IDT3_RS_SV_CHALLENGES_NEW: usize = 243;
    pub(crate) const IDT3_RS_SV_CHALLENGES_CLEAR: usize = 244;
    pub(crate) const IDT3_RS_SV_CHALLENGE_ISSUE: usize = 245;
    pub(crate) const IDT3_RS_SV_CHALLENGE_ANSWERED: usize = 246;
    pub(crate) const IDT3_RS_SV_CHALLENGE_ADMIT: usize = 247;
    pub(crate) const IDT3_RS_SV_CHALLENGE_AUTHORIZED: usize = 248;
    pub(crate) const IDT3_RS_SV_CHALLENGE_FORGET: usize = 249;
    pub(crate) const IDT3_RS_SV_BROWSER_INFO: usize = 250;
    pub(crate) const IDT3_RS_SV_BROWSER_STATUS: usize = 251;
    pub(crate) const IDT3_RS_SV_PURITY: usize = 252;
    pub(crate) const IDT3_RS_SV_DOWNLOAD_JUDGE: usize = 253;
    pub(crate) const IDT3_RS_SV_DOWNLOAD_WORDS: usize = 254;
    pub(crate) const IDT3_RS_SV_STATUS_HEAD: usize = 255;
    pub(crate) const IDT3_RS_SV_STATUS_LINE: usize = 256;
    pub(crate) const IDT3_RS_SV_BAN_IS_BANNED: usize = 257;
    pub(crate) const IDT3_RS_SV_BAN_JUDGE: usize = 258;
    pub(crate) const IDT3_RS_SV_BAN_LIFT: usize = 259;
    pub(crate) const IDT3_RS_SV_BAN_NTH: usize = 260;
    pub(crate) const IDT3_RS_SV_PLAYER_HANDLE: usize = 261;
    pub(crate) const IDT3_RS_SV_PLAYER_NUMBER: usize = 262;
    pub(crate) const IDT3_RS_SV_FLOOD_BOOK_NEW: usize = 263;
    pub(crate) const IDT3_RS_SV_FLOOD_ADDRESS: usize = 264;
    pub(crate) const IDT3_RS_SV_RCON_NEW: usize = 265;
    pub(crate) const IDT3_RS_SV_ROUTE: usize = 266;
    pub(crate) const IDT3_RS_SV_QUESTION: usize = 267;
    pub(crate) const IDT3_RS_SV_RCON: usize = 268;
    pub(crate) const IDT3_RS_SV_CONSOLE_LINE: usize = 269;
    pub(crate) const IDT3_RS_SV_SAYTO_SEAT: usize = 270;
    pub(crate) const IDT3_RS_SV_KICK: usize = 271;
    pub(crate) const IDT3_RS_SV_BAN_FILE_READ: usize = 272;
    pub(crate) const IDT3_RS_SV_BAN_FILE_SUBNET: usize = 273;
    pub(crate) const IDT3_RS_SV_BAN_FILE_LINE: usize = 274;
    pub(crate) const IDT3_RS_SV_BAN_LISTING: usize = 275;
    pub(crate) const IDT3_RS_SV_MAP_ORDER: usize = 276;
    pub(crate) const IDT3_RS_SV_MAP_RESTART: usize = 277;
    pub(crate) const IDT3_RS_INFO_LINE: usize = 278;
    pub(crate) const IDT3_RS_PATTERN_MATCHES: usize = 279;
}

pub(crate) const SEAM_COUNT: usize = 280;
// END GENERATED SEAM TABLE

/// RAII guard placed at the top of every binder seam function.
pub(crate) struct Guard;

pub(crate) fn guard(seam: usize) -> Guard {
    // SAFETY: plain counter increment in C; seam is a generated index.
    unsafe { idt3_rewrite_enter(seam as i32) }
    Guard
}

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: pairs with the enter call in guard().
        unsafe { idt3_rewrite_exit() }
    }
}
