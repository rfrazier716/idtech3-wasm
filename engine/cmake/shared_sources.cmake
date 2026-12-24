include_guard(GLOBAL)

include(utils/add_git_dependency)
include(utils/disable_warnings)

set(COMMON_SOURCES
    ${SOURCE_DIR}/qcommon/cm_rust.c # idtech3-wasm: replaces cm_load.c, cm_patch.c, cm_polylib.c, cm_test.c, cm_trace.c
    ${SOURCE_DIR}/qcommon/common.c
    ${SOURCE_DIR}/qcommon/console_rust.c # idtech3-wasm: replaces cvar.c and cmd.c
    ${SOURCE_DIR}/qcommon/files.c # idtech3-wasm: rust/vfs replaces parts of it, unzip.c and ioapi.c
    # idtech3-wasm: md4.c and md5.c left; rust/vfs checksums maps and packs and hashes the client key
    ${SOURCE_DIR}/qcommon/msg_rust.c # idtech3-wasm: replaces msg.c and huffman.c
    ${SOURCE_DIR}/qcommon/net_chan.c
    ${SOURCE_DIR}/qcommon/net_ip.c
    ${SOURCE_DIR}/qcommon/q_math.c
    ${SOURCE_DIR}/qcommon/q_shared.c
    ${SOURCE_DIR}/qcommon/vm.c
    ${SOURCE_DIR}/qcommon/vm_armv7l.c
    ${SOURCE_DIR}/qcommon/vm_rust.c # idtech3-wasm: replaces vm_interpreted.c
    ${SOURCE_DIR}/qcommon/vm_powerpc.c
    ${SOURCE_DIR}/qcommon/vm_sparc.c
    ${SOURCE_DIR}/qcommon/vm_transcript.c # idtech3-wasm: Phase 2.3 QVM trap transcript
    ${SOURCE_DIR}/qcommon/vm_x86.c
)

add_git_dependency(${SOURCE_DIR}/qcommon/common.c)

# idtech3-wasm: in the C-renderer baseline, BoxOnPlaneSide asks rust/render through
# the legacy seams; q_math.c keeps its C as the reference (harness/checks/box-side).
# The product's renderer is Rust and nothing else in it calls BoxOnPlaneSide.
if(IDT3_C_RENDERER)
    set_source_files_properties(${SOURCE_DIR}/qcommon/q_math.c
        PROPERTIES COMPILE_DEFINITIONS IDT3_RUST_BOXSIDE)
endif()
# idtech3-wasm: COM_ParseExt asks rust/formats (binder/src/tokens.rs); q_shared.c
# keeps its C as the reference for builds without this (harness/checks/token-parse).
set_source_files_properties(${SOURCE_DIR}/qcommon/q_shared.c
    PROPERTIES COMPILE_DEFINITIONS IDT3_RUST_PARSE)

set(SYSTEM_SOURCES
    ${SOURCE_DIR}/sys/con_log.c
    ${SOURCE_DIR}/sys/sys_autoupdater.c
    ${SOURCE_DIR}/sys/sys_main.c
    ${SYSTEM_PLATFORM_SOURCES}
)

# idtech3-wasm: the flip (M3.11). sv_rust.c (shim), sv_bot_rust.c
# (botlib adapter) and the harness observers are always compiled;
# under IDT3_RUST_SERVER the nine C server files leave the build
# and the define is scoped to the kept files, never global, so
# reference-arm extraction text never sees it.
set(SERVER_SOURCES
    ${SOURCE_DIR}/server/sv_rust.c
    ${SOURCE_DIR}/server/sv_bot_rust.c
    ${SOURCE_DIR}/server/sv_harness.c # idtech3-wasm: live-match ledger for harness/checks/bot-match
    ${SOURCE_DIR}/server/sv_net_harness.c # idtech3-wasm: seeded loopback impairment for harness/checks/network-schedule
)
if(NOT IDT3_RUST_SERVER)
    list(APPEND SERVER_SOURCES
        ${SOURCE_DIR}/server/sv_bot.c
        ${SOURCE_DIR}/server/sv_client.c
        ${SOURCE_DIR}/server/sv_ccmds.c
        ${SOURCE_DIR}/server/sv_game.c
        ${SOURCE_DIR}/server/sv_init.c
        ${SOURCE_DIR}/server/sv_main.c
        ${SOURCE_DIR}/server/sv_net_chan.c
        ${SOURCE_DIR}/server/sv_snapshot.c
        ${SOURCE_DIR}/server/sv_world.c
    )
else()
    set_source_files_properties(
        ${SOURCE_DIR}/server/sv_rust.c
        ${SOURCE_DIR}/server/sv_bot_rust.c
        ${SOURCE_DIR}/server/sv_harness.c
        ${SOURCE_DIR}/server/sv_net_harness.c
        PROPERTIES COMPILE_DEFINITIONS IDT3_RUST_SERVER)
endif()

# idtech3-wasm: off in normal play, so small matters more than fast
set_source_files_properties(${SOURCE_DIR}/server/sv_harness.c ${SOURCE_DIR}/server/sv_net_harness.c PROPERTIES COMPILE_OPTIONS "-Oz")

set(BOTLIB_SOURCES
    ${SOURCE_DIR}/botlib/be_aas_bspq3.c
    ${SOURCE_DIR}/botlib/be_aas_cluster.c
    ${SOURCE_DIR}/botlib/be_aas_debug.c
    ${SOURCE_DIR}/botlib/be_aas_entity.c
    ${SOURCE_DIR}/botlib/be_aas_file.c
    ${SOURCE_DIR}/botlib/be_aas_main.c
    ${SOURCE_DIR}/botlib/be_aas_move.c
    ${SOURCE_DIR}/botlib/be_aas_optimize.c
    ${SOURCE_DIR}/botlib/be_aas_reach.c
    ${SOURCE_DIR}/botlib/be_aas_route.c
    ${SOURCE_DIR}/botlib/be_aas_routealt.c
    ${SOURCE_DIR}/botlib/be_aas_sample.c
    ${SOURCE_DIR}/botlib/be_ai_char.c
    ${SOURCE_DIR}/botlib/be_ai_chat.c
    ${SOURCE_DIR}/botlib/be_ai_gen.c
    ${SOURCE_DIR}/botlib/be_ai_goal.c
    ${SOURCE_DIR}/botlib/be_ai_move.c
    ${SOURCE_DIR}/botlib/be_ai_weap.c
    ${SOURCE_DIR}/botlib/be_ai_weight.c
    ${SOURCE_DIR}/botlib/be_ea.c
    ${SOURCE_DIR}/botlib/be_interface.c
    ${SOURCE_DIR}/botlib/l_crc.c
    ${SOURCE_DIR}/botlib/l_libvar.c
    ${SOURCE_DIR}/botlib/l_log.c
    ${SOURCE_DIR}/botlib/l_memory.c
    ${SOURCE_DIR}/botlib/l_precomp.c
    ${SOURCE_DIR}/botlib/l_script.c
    ${SOURCE_DIR}/botlib/l_struct.c
)
