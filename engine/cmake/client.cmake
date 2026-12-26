if(NOT BUILD_CLIENT)
    return()
endif()

include(utils/add_git_dependency)
include(utils/set_output_dirs)
include(shared_sources)

include(renderer_common)

set(CLIENT_SOURCES
    # idtech3-wasm M7.3: the Rust client host is the only product
    # client. cl_main.c, cl_parse.c, cl_input.c, cl_net_chan.c,
    # cl_cgame.c, cl_scrn.c and cl_keys.c left the build (source
    # stays as reference); cl_rust.c defines the CL_* entry points
    # and cl_retained.c carries only the interleaved retained
    # services (8.1/8.3/8.4/Phase 9, documented in that file).
    ${SOURCE_DIR}/client/cl_rust.c
    ${SOURCE_DIR}/client/cl_retained.c
    ${SOURCE_DIR}/client/cl_harness.c # idtech3-wasm: fixed scenes for harness/checks/renderer-scenes
    ${SOURCE_DIR}/client/cl_avi.c
    ${SOURCE_DIR}/client/libmumblelink.c
    ${SOURCE_DIR}/client/snd_rust.c # idtech3-wasm: replaces snd_main, snd_dma, snd_mix, snd_mem, snd_adpcm, snd_wavelet, snd_altivec, snd_codec, snd_codec_wav, snd_openal, qal
    # SDL stays until host entry flips: sdl_input/sdl_snd still
    # provide product input and audio under the Emscripten entry.
    ${SOURCE_DIR}/sdl/sdl_input.c
    ${SOURCE_DIR}/sdl/sdl_snd.c
    ${CLIENT_PLATFORM_SOURCES}
)

# idtech3-wasm E2 deletion (Ryan verdict 2026-12-25): cl_cin.c,
# cl_console.c, and cl_ui.c left the build; source stays as
# reference. cl_rust.c defines their entry points over the
# Rust cinematic player, ConsoleUi, and Rust-owned UI guest;
# the retained UI service trap handler lives in cl_retained.c
# with explicit guest base/mask.

# Host-entry flip slice (Ryan verdict 2026-12-26): snd_codec_ogg.c
# and snd_codec_opus.c left the build with libvorbis/libogg/
# libopus/opusfile; source stays as reference. Rust formats
# decode Ogg Vorbis and Ogg Opus (E3/E4.5 wiring).

# idtech3-wasm: cbot test instrument shim, only in IDT3_CBOT=ON
# profiling/harness builds. Distribution builds (the default) do not
# compile it, so there is no cl_cbot for a shipped client to enable.
if(IDT3_CBOT)
    list(APPEND CLIENT_SOURCES ${SOURCE_DIR}/client/cl_cbot.c)
endif()

# idtech3-wasm: off in normal play, so small matters more than fast
set_source_files_properties(${SOURCE_DIR}/client/cl_harness.c PROPERTIES COMPILE_OPTIONS "-Oz")

set(CLIENT_BINARY ${CLIENT_NAME})

list(APPEND CLIENT_DEFINITIONS BOTLIB)

if(BUILD_STANDALONE)
    list(APPEND CLIENT_DEFINITIONS STANDALONE)
endif()

if(USE_RENDERER_DLOPEN)
    list(APPEND CLIENT_DEFINITIONS USE_RENDERER_DLOPEN)
endif()

if(USE_HTTP)
    list(APPEND CLIENT_DEFINITIONS USE_HTTP)
endif()

if(USE_VOIP)
    list(APPEND CLIENT_DEFINITIONS USE_VOIP)
endif()

if(USE_MUMBLE)
    list(APPEND CLIENT_DEFINITIONS USE_MUMBLE)
    # libmumblelink.c is already in CLIENT_SOURCES above; the
    # duplicate append here was removed in the host-entry flip
    # slice (E4.5 held deletions).
endif()

list(APPEND CLIENT_BINARY_SOURCES
    ${SERVER_SOURCES}
    ${CLIENT_SOURCES}
    ${COMMON_SOURCES}
    ${BOTLIB_SOURCES}
    ${SYSTEM_SOURCES}
    ${ASM_SOURCES}
    ${CLIENT_ASM_SOURCES}
    ${CLIENT_LIBRARY_SOURCES})

add_executable(${CLIENT_BINARY} ${CLIENT_EXECUTABLE_OPTIONS} ${CLIENT_BINARY_SOURCES})

target_include_directories(     ${CLIENT_BINARY} PRIVATE ${CLIENT_INCLUDE_DIRS})
target_compile_definitions(     ${CLIENT_BINARY} PRIVATE ${CLIENT_DEFINITIONS})
target_compile_options(         ${CLIENT_BINARY} PRIVATE ${CLIENT_COMPILE_OPTIONS})
target_link_libraries(          ${CLIENT_BINARY} PRIVATE ${COMMON_LIBRARIES} ${CLIENT_LIBRARIES})
target_link_options(            ${CLIENT_BINARY} PRIVATE ${CLIENT_LINK_OPTIONS})

set_output_dirs(${CLIENT_BINARY})

if(NOT USE_RENDERER_DLOPEN)
    target_sources(${CLIENT_BINARY} PRIVATE
        # These are never simultaneously populated
        ${RENDERER_GL1_BINARY_SOURCES}
        ${RENDERER_GL2_BINARY_SOURCES})

    target_include_directories( ${CLIENT_BINARY} PRIVATE ${RENDERER_INCLUDE_DIRS})
    target_compile_definitions( ${CLIENT_BINARY} PRIVATE ${RENDERER_DEFINITIONS})
    target_compile_options(     ${CLIENT_BINARY} PRIVATE ${RENDERER_COMPILE_OPTIONS})
    target_link_libraries(      ${CLIENT_BINARY} PRIVATE ${RENDERER_LIBRARIES})
endif()

foreach(LIBRARY IN LISTS CLIENT_DEPLOY_LIBRARIES)
    add_custom_command(TARGET ${CLIENT_BINARY} POST_BUILD
        COMMAND ${CMAKE_COMMAND} -E copy
            ${LIBRARY}
            $<TARGET_FILE_DIR:${CLIENT_BINARY}>)

    install(FILES ${LIBRARY} DESTINATION
        # install() requires a relative path hence:
        $<PATH:RELATIVE_PATH,$<TARGET_FILE_DIR:${CLIENT_BINARY}>,${CMAKE_BINARY_DIR}/$<CONFIG>>)
endforeach()
