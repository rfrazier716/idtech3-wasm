if(NOT BUILD_CLIENT)
    return()
endif()

include(utils/add_git_dependency)
include(utils/set_output_dirs)
include(shared_sources)

include(renderer_common)

set(CLIENT_SOURCES
    ${SOURCE_DIR}/client/cl_cgame.c
    ${SOURCE_DIR}/client/cl_cin.c
    ${SOURCE_DIR}/client/cl_console.c
    ${SOURCE_DIR}/client/cl_harness.c # idtech3-wasm: fixed scenes for harness/checks/renderer-scenes
    ${SOURCE_DIR}/client/cl_input.c
    ${SOURCE_DIR}/client/cl_keys.c
    ${SOURCE_DIR}/client/cl_main.c
    ${SOURCE_DIR}/client/cl_net_chan.c
    ${SOURCE_DIR}/client/cl_parse.c
    ${SOURCE_DIR}/client/cl_scrn.c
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

# idtech3-wasm M7.1: Rust client host behind a build flag. C client
# definitions rename *_C and stay linked as retained services until
# M7.3 deletion; cl_rust.c defines the CL_* entry points.
if(IDT3_RUST_CLIENT)
    list(APPEND CLIENT_SOURCES ${SOURCE_DIR}/client/cl_rust.c)
    list(APPEND CLIENT_DEFINITIONS IDT3_RUST_CLIENT)
    set_source_files_properties(${SOURCE_DIR}/client/cl_main.c PROPERTIES
        COMPILE_DEFINITIONS "CL_Init=CL_Init_C;CL_Frame=CL_Frame_C;CL_Disconnect=CL_Disconnect_C;CL_Shutdown=CL_Shutdown_C;CL_PacketEvent=CL_PacketEvent_C;CL_MapLoading=CL_MapLoading_C;CL_FlushMemory=CL_FlushMemory_C;CL_ShutdownAll=CL_ShutdownAll_C;CL_StartHunkUsers=CL_StartHunkUsers_C;CL_Vid_Restart_f=CL_Vid_Restart_f_C;CL_Snd_Restart_f=CL_Snd_Restart_f_C;CL_AddReliableCommand=CL_AddReliableCommand_C;CL_ForwardCommandToServer=CL_ForwardCommandToServer_C;CL_ReadDemoMessage=CL_ReadDemoMessage_C;CL_NextDemo=CL_NextDemo_C;CL_StartDemoLoop=CL_StartDemoLoop_C;CL_ServerStatus=CL_ServerStatus_C;CL_GetPing=CL_GetPing_C;CL_GetPingInfo=CL_GetPingInfo_C;CL_ClearPing=CL_ClearPing_C;CL_GetPingQueueCount=CL_GetPingQueueCount_C;CL_UpdateVisiblePings_f=CL_UpdateVisiblePings_f_C;CL_CheckPaused=CL_CheckPaused_C;CL_InitDownloads=CL_InitDownloads_C;CL_NextDownload=CL_NextDownload_C;CL_VerifyCode=CL_VerifyCode_C;CL_Disconnect_f=CL_Disconnect_f_C;CL_Record_f=CL_Record_f_C;CL_StopRecord_f=CL_StopRecord_f_C;CL_PlayDemo_f=CL_PlayDemo_f_C;CL_Connect_f=CL_Connect_f_C;CL_Reconnect_f=CL_Reconnect_f_C;CL_LocalServers_f=CL_LocalServers_f_C;CL_GlobalServers_f=CL_GlobalServers_f_C;CL_Rcon_f=CL_Rcon_f_C;CL_Ping_f=CL_Ping_f_C;CL_ServerStatus_f=CL_ServerStatus_f_C;CL_ShowIP_f=CL_ShowIP_f_C;CL_OpenedPK3List_f=CL_OpenedPK3List_f_C;CL_ReferencedPK3List_f=CL_ReferencedPK3List_f_C;CL_Configstrings_f=CL_Configstrings_f_C;CL_Clientinfo_f=CL_Clientinfo_f_C;CL_ForwardToServer_f=CL_ForwardToServer_f_C;CL_Sayto_f=CL_Sayto_f_C;CL_Voip_f=CL_Voip_f_C;CL_SetModel_f=CL_SetModel_f_C;CL_Video_f=CL_Video_f_C;CL_StopVideo_f=CL_StopVideo_f_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_keys.c PROPERTIES
        COMPILE_DEFINITIONS "CL_KeyEvent=CL_KeyEvent_C;CL_CharEvent=CL_CharEvent_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_input.c PROPERTIES
        COMPILE_DEFINITIONS "CL_MouseEvent=CL_MouseEvent_C;CL_WritePacket=CL_WritePacket_C;CL_JoystickEvent=CL_JoystickEvent_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_scrn.c PROPERTIES
        COMPILE_DEFINITIONS "SCR_UpdateScreen=SCR_UpdateScreen_C;SCR_DrawDemoRecording=SCR_DrawDemoRecording_C;SCR_DrawVoipMeter=SCR_DrawVoipMeter_C;SCR_DrawDebugGraph=SCR_DrawDebugGraph_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_cgame.c PROPERTIES
        COMPILE_DEFINITIONS "CL_CgameSystemCalls=CL_CgameSystemCalls_C;CL_GameCommand=CL_GameCommand_C;CL_CGameRendering=CL_CGameRendering_C;CL_SetCGameTime=CL_SetCGameTime_C;CL_FirstSnapshot=CL_FirstSnapshot_C;CL_ShaderStateChanged=CL_ShaderStateChanged_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_parse.c PROPERTIES
        COMPILE_DEFINITIONS "CL_SystemInfoChanged=CL_SystemInfoChanged_C;CL_ParseServerMessage=CL_ParseServerMessage_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_ui.c PROPERTIES
        COMPILE_DEFINITIONS "CL_UISystemCalls=CL_UISystemCalls_C;CL_InitUI=CL_InitUI_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_cin.c PROPERTIES
        COMPILE_DEFINITIONS "CL_PlayCinematic_f=CL_PlayCinematic_f_C;SCR_DrawCinematic=SCR_DrawCinematic_C")
    set_source_files_properties(${SOURCE_DIR}/client/cl_avi.c PROPERTIES
        COMPILE_DEFINITIONS "CL_Video_f=CL_Video_f_C;CL_StopVideo_f=CL_StopVideo_f_C")
endif()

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
