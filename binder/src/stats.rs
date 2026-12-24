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
    pub(crate) const IDT3_RS_PARSE_TOKEN: usize = 100;
    pub(crate) const IDT3_RS_BLOCK_CHECKSUM: usize = 101;
    pub(crate) const IDT3_RS_MD5_HEX: usize = 102;
    pub(crate) const IDT3_RS_SV_CHOOSER_NEW: usize = 103;
    pub(crate) const IDT3_RS_SV_CHOOSE: usize = 104;
    pub(crate) const IDT3_RS_SV_TURN: usize = 105;
    pub(crate) const IDT3_RS_SV_WAIT: usize = 106;
    pub(crate) const IDT3_RS_SV_SECTORS_CLEAR: usize = 107;
    pub(crate) const IDT3_RS_SV_SECTORS_FILE: usize = 108;
    pub(crate) const IDT3_RS_SV_SECTORS_UNFILE: usize = 109;
    pub(crate) const IDT3_RS_SV_SECTORS_COUNT: usize = 110;
    pub(crate) const IDT3_RS_SV_SECTORS_FIND: usize = 111;
    pub(crate) const IDT3_RS_SV_TRACE: usize = 112;
    pub(crate) const IDT3_RS_SV_CONTACT: usize = 113;
    pub(crate) const IDT3_RS_SV_CONTENTS: usize = 114;
    pub(crate) const IDT3_RS_SV_LINK: usize = 115;
    pub(crate) const IDT3_RS_SV_SEES: usize = 116;
    pub(crate) const IDT3_RS_SV_REPORT: usize = 117;
    pub(crate) const IDT3_RS_SV_CS_NEW: usize = 118;
    pub(crate) const IDT3_RS_SV_CS_WIPE: usize = 119;
    pub(crate) const IDT3_RS_SV_CS_SEAT: usize = 120;
    pub(crate) const IDT3_RS_SV_CS_POST: usize = 121;
    pub(crate) const IDT3_RS_SV_CS_READ: usize = 122;
    pub(crate) const IDT3_RS_SV_CS_SETTLE: usize = 123;
    pub(crate) const IDT3_RS_SV_CS_NOTICE: usize = 124;
    pub(crate) const IDT3_RS_SV_PING: usize = 125;
    pub(crate) const IDT3_RS_SV_SILENCE: usize = 126;
    pub(crate) const IDT3_RS_SV_PACKET: usize = 127;
    pub(crate) const IDT3_RS_SV_COMMAND: usize = 128;
    pub(crate) const IDT3_RS_SV_MOVE_COUNT: usize = 129;
    pub(crate) const IDT3_RS_SV_MOVE_GATE: usize = 130;
    pub(crate) const IDT3_RS_SV_MOVE_DUE: usize = 131;
    pub(crate) const IDT3_RS_SV_TICK: usize = 132;
    pub(crate) const IDT3_RS_SV_SPEND: usize = 133;
    pub(crate) const IDT3_RS_SV_HOLD: usize = 134;
    pub(crate) const IDT3_RS_SV_TICK_WAIT: usize = 135;
    pub(crate) const IDT3_RS_SV_USERINFO: usize = 136;
    pub(crate) const IDT3_RS_SV_OUTBOX_NEW: usize = 137;
    pub(crate) const IDT3_RS_SV_OUTBOX_CLEAR: usize = 138;
    pub(crate) const IDT3_RS_SV_OUTBOX_POST: usize = 139;
    pub(crate) const IDT3_RS_SV_OUTBOX_READ: usize = 140;
    pub(crate) const IDT3_RS_SV_CHALLENGE_ANSWERED: usize = 141;
    pub(crate) const IDT3_RS_SV_CHALLENGE_FORGET: usize = 142;
    pub(crate) const IDT3_RS_SV_LOBBY_NEW: usize = 143;
    pub(crate) const IDT3_RS_SV_LOBBY_PACKET: usize = 144;
    pub(crate) const IDT3_RS_SV_LOBBY_CLEAR: usize = 145;
    pub(crate) const IDT3_RS_SV_PURITY: usize = 146;
    pub(crate) const IDT3_RS_SV_DOWNLOAD_JUDGE: usize = 147;
    pub(crate) const IDT3_RS_SV_DOWNLOAD_WORDS: usize = 148;
    pub(crate) const IDT3_RS_SV_STATUS_HEAD: usize = 149;
    pub(crate) const IDT3_RS_SV_STATUS_LINE: usize = 150;
    pub(crate) const IDT3_RS_SV_PLAYER_HANDLE: usize = 151;
    pub(crate) const IDT3_RS_SV_PLAYER_NUMBER: usize = 152;
    pub(crate) const IDT3_RS_SV_CONSOLE_LINE: usize = 153;
    pub(crate) const IDT3_RS_SV_SAYTO_SEAT: usize = 154;
    pub(crate) const IDT3_RS_SV_KICK: usize = 155;
    pub(crate) const IDT3_RS_SV_LOBBY_BANS: usize = 156;
    pub(crate) const IDT3_RS_SV_MAP_ORDER: usize = 157;
    pub(crate) const IDT3_RS_SV_MAP_RESTART: usize = 158;
    pub(crate) const IDT3_RS_INFO_LINE: usize = 159;
    pub(crate) const IDT3_RS_PATTERN_MATCHES: usize = 160;
    pub(crate) const IDT3_RS_REF_OPEN: usize = 161;
    pub(crate) const IDT3_RS_REF_SHUTDOWN: usize = 162;
    pub(crate) const IDT3_RS_REF_SYNC_CONFIG: usize = 163;
    pub(crate) const IDT3_RS_REF_OVERBRIGHT_BITS: usize = 164;
    pub(crate) const IDT3_RS_REF_REGISTER_SHADER: usize = 165;
    pub(crate) const IDT3_RS_REF_REMAP_SHADER: usize = 166;
    pub(crate) const IDT3_RS_REF_REGISTER_FONT: usize = 167;
    pub(crate) const IDT3_RS_REF_BEGIN_FRAME: usize = 168;
    pub(crate) const IDT3_RS_REF_END_FRAME: usize = 169;
    pub(crate) const IDT3_RS_REF_SET_COLOR: usize = 170;
    pub(crate) const IDT3_RS_REF_STRETCH_PIC: usize = 171;
    pub(crate) const IDT3_RS_REF_STRETCH_RAW: usize = 172;
    pub(crate) const IDT3_RS_REF_UPLOAD_CINEMATIC: usize = 173;
    pub(crate) const IDT3_RS_REF_QUEUE_SCREENSHOT: usize = 174;
    pub(crate) const IDT3_RS_REF_TAKE_VIDEO_FRAME: usize = 175;
    pub(crate) const IDT3_RS_REF_LIST_IMAGES: usize = 176;
    pub(crate) const IDT3_RS_REF_LIST_SHADERS: usize = 177;
    pub(crate) const IDT3_RS_REF_LOAD_WORLD: usize = 178;
    pub(crate) const IDT3_RS_REF_SET_VIS_DATA: usize = 179;
    pub(crate) const IDT3_RS_REF_END_REGISTRATION: usize = 180;
    pub(crate) const IDT3_RS_REF_CLEAR_SCENE: usize = 181;
    pub(crate) const IDT3_RS_REF_ADD_ENTITY: usize = 182;
    pub(crate) const IDT3_RS_REF_ADD_POLY: usize = 183;
    pub(crate) const IDT3_RS_REF_ADD_LIGHT: usize = 184;
    pub(crate) const IDT3_RS_REF_LIGHT_FOR_POINT: usize = 185;
    pub(crate) const IDT3_RS_REF_RENDER_SCENE: usize = 186;
    pub(crate) const IDT3_RS_REF_MARK_FRAGMENTS: usize = 187;
    pub(crate) const IDT3_RS_REF_ENTITY_TOKEN: usize = 188;
    pub(crate) const IDT3_RS_REF_REGISTER_MODEL: usize = 189;
    pub(crate) const IDT3_RS_REF_REGISTER_SKIN: usize = 190;
    pub(crate) const IDT3_RS_REF_LERP_TAG: usize = 191;
    pub(crate) const IDT3_RS_REF_MODEL_BOUNDS: usize = 192;
    pub(crate) const IDT3_RS_CONSOLE_NEW: usize = 193;
    pub(crate) const IDT3_RS_CONSOLE_OUTPUT: usize = 194;
    pub(crate) const IDT3_RS_CONSOLE_FAULT: usize = 195;
    pub(crate) const IDT3_RS_CVAR_INIT: usize = 196;
    pub(crate) const IDT3_RS_CVAR_GET: usize = 197;
    pub(crate) const IDT3_RS_CVAR_SET: usize = 198;
    pub(crate) const IDT3_RS_CVAR_SET_SAFE: usize = 199;
    pub(crate) const IDT3_RS_CVAR_FIND: usize = 200;
    pub(crate) const IDT3_RS_CVAR_REGISTER: usize = 201;
    pub(crate) const IDT3_RS_CVAR_UPDATE: usize = 202;
    pub(crate) const IDT3_RS_CVAR_RESET_CHEATS: usize = 203;
    pub(crate) const IDT3_RS_CVAR_CHECK_RANGE: usize = 204;
    pub(crate) const IDT3_RS_CVAR_DESCRIBE: usize = 205;
    pub(crate) const IDT3_RS_CVAR_RESTART: usize = 206;
    pub(crate) const IDT3_RS_CVAR_INFO: usize = 207;
    pub(crate) const IDT3_RS_CVAR_ARCHIVE: usize = 208;
    pub(crate) const IDT3_RS_CVAR_NAME: usize = 209;
    pub(crate) const IDT3_RS_CVAR_MODIFIED_FLAGS: usize = 210;
    pub(crate) const IDT3_RS_CMD_INIT: usize = 211;
    pub(crate) const IDT3_RS_CMD_ADD: usize = 212;
    pub(crate) const IDT3_RS_CMD_SET_COMPLETION: usize = 213;
    pub(crate) const IDT3_RS_CMD_REMOVE: usize = 214;
    pub(crate) const IDT3_RS_CMD_REMOVE_GUEST: usize = 215;
    pub(crate) const IDT3_RS_CMD_COMPLETION: usize = 216;
    pub(crate) const IDT3_RS_CMD_NAME: usize = 217;
    pub(crate) const IDT3_RS_CMD_TOKENIZE: usize = 218;
    pub(crate) const IDT3_RS_CMD_ARGC: usize = 219;
    pub(crate) const IDT3_RS_CMD_ARGV: usize = 220;
    pub(crate) const IDT3_RS_CMD_ARGS: usize = 221;
    pub(crate) const IDT3_RS_CMD_LINE: usize = 222;
    pub(crate) const IDT3_RS_CMD_SANITIZE: usize = 223;
    pub(crate) const IDT3_RS_CMD_EXECUTE: usize = 224;
    pub(crate) const IDT3_RS_CMD_EXEC_FILE: usize = 225;
    pub(crate) const IDT3_RS_CBUF_ADD: usize = 226;
    pub(crate) const IDT3_RS_CBUF_INSERT: usize = 227;
    pub(crate) const IDT3_RS_CBUF_NEXT: usize = 228;
    pub(crate) const IDT3_RS_CBUF_NOTE_NOW: usize = 229;
    pub(crate) const IDT3_RS_SV_HOST_INIT: usize = 230;
    pub(crate) const IDT3_RS_SV_HOST_SHUTDOWN: usize = 231;
    pub(crate) const IDT3_RS_SV_HOST_FRAME: usize = 232;
    pub(crate) const IDT3_RS_SV_HOST_FRAME_MSEC: usize = 233;
    pub(crate) const IDT3_RS_SV_HOST_PACKET_EVENT: usize = 234;
    pub(crate) const IDT3_RS_SV_HOST_SEND_QUEUED: usize = 235;
    pub(crate) const IDT3_RS_SV_HOST_GAME_COMMAND: usize = 236;
    pub(crate) const IDT3_RS_SV_HOST_SHUTDOWN_GAME_PROGS: usize = 237;
    pub(crate) const IDT3_RS_SV_HOST_RESUME: usize = 238;
    pub(crate) const IDT3_RS_SV_BOT_TRACE: usize = 239;
    pub(crate) const IDT3_RS_SV_BOT_ENTITY_TRACE: usize = 240;
    pub(crate) const IDT3_RS_SV_BOT_POINT_CONTENTS: usize = 241;
    pub(crate) const IDT3_RS_SV_BOT_IN_PVS: usize = 242;
    pub(crate) const IDT3_RS_SV_BOT_BSP_ENTITY_DATA: usize = 243;
    pub(crate) const IDT3_RS_SV_BOT_MODEL_BOUNDS: usize = 244;
}

pub(crate) const SEAM_COUNT: usize = 245;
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
