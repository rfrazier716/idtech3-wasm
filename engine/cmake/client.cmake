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
    ${SOURCE_DIR}/client/cl_cin.c
    ${SOURCE_DIR}/client/cl_console.c
    ${SOURCE_DIR}/client/cl_harness.c # idtech3-wasm: fixed scenes for harness/checks/renderer-scenes
    ${SOURCE_DIR}/client/cl_ui.c
    ${SOURCE_DIR}/client/cl_avi.c
    ${SOURCE_DIR}/client/libmumblelink.c
    ${SOURCE_DIR}/client/snd_rust.c # idtech3-wasm: replaces snd_main, snd_dma, snd_mix, snd_mem, snd_adpcm, snd_wavelet, snd_altivec, snd_codec, snd_codec_wav, snd_openal, qal
    ${SOURCE_DIR}/client/snd_codec_ogg.c
    ${SOURCE_DIR}/client/snd_codec_opus.c
    ${SOURCE_DIR}/sdl/sdl_input.c
    ${SOURCE_DIR}/sdl/sdl_snd.c
    ${CLIENT_PLATFORM_SOURCES}
)

# Retained files whose definitions the shim wraps (LAN trap routing
# in cl_ui.c, cinematic command/draw legs in cl_cin.c) rename *_C;
# cl_rust.c defines the public entry points.
set_source_files_properties(${SOURCE_DIR}/client/cl_ui.c PROPERTIES
    COMPILE_DEFINITIONS "CL_UISystemCalls=CL_UISystemCalls_C;CL_InitUI=CL_InitUI_C")
set_source_files_properties(${SOURCE_DIR}/client/cl_cin.c PROPERTIES
    COMPILE_DEFINITIONS "CL_PlayCinematic_f=CL_PlayCinematic_f_C;SCR_DrawCinematic=SCR_DrawCinematic_C;CIN_PlayCinematic=CIN_PlayCinematic_C;CIN_RunCinematic=CIN_RunCinematic_C;CIN_StopCinematic=CIN_StopCinematic_C;CIN_DrawCinematic=CIN_DrawCinematic_C;CIN_UploadCinematic=CIN_UploadCinematic_C;CIN_SetExtents=CIN_SetExtents_C;CIN_CloseAllVideos=CIN_CloseAllVideos_C;SCR_RunCinematic=SCR_RunCinematic_C;SCR_StopCinematic=SCR_StopCinematic_C")
# E2 wiring: cl_console.c stays in the build as fallback/reference;
# shim defines print/draw/close/run over Rust ConsoleUi.
set_source_files_properties(${SOURCE_DIR}/client/cl_console.c PROPERTIES
    COMPILE_DEFINITIONS "CL_ConsolePrint=CL_ConsolePrint_C;Con_DrawConsole=Con_DrawConsole_C;Con_Close=Con_Close_C;Con_RunConsole=Con_RunConsole_C;Con_ClearNotify=Con_ClearNotify_C")

# idtech3-wasm: cbot test instrument shim, only in IDT3_CBOT=ON
# profiling/harness builds. Distribution builds (the default) do not
# compile it, so there is no cl_cbot for a shipped client to enable.
if(IDT3_CBOT)
    list(APPEND CLIENT_SOURCES ${SOURCE_DIR}/client/cl_cbot.c)
endif()

add_git_dependency(${SOURCE_DIR}/client/cl_console.c)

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
    list(APPEND CLIENT_LIBRARY_SOURCES ${SOURCE_DIR}/client/libmumblelink.c)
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
