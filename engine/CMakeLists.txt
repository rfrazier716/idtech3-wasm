cmake_minimum_required(VERSION 3.25)

if(POLICY CMP0177)
    # Policy CMP0177: install() DESTINATION paths are normalized
    # Introduced in CMake 3.31
    cmake_policy(SET CMP0177 NEW)
endif()

list(APPEND CMAKE_MODULE_PATH ${CMAKE_SOURCE_DIR}/cmake)
include(identity)

project(${PROJECT_NAME} VERSION ${PROJECT_VERSION} LANGUAGES C)

option(BUILD_SERVER "Build dedicated server" ON)
option(BUILD_CLIENT "Build client" ON)
option(BUILD_RENDERER_GL1 "Build GL1 renderer" ON)
option(BUILD_RENDERER_GL2 "Build GL2 renderer" ON)
option(BUILD_GAME_LIBRARIES "Build game module libraries" ON)
option(BUILD_GAME_QVMS "Build game module qvms" ON)
option(BUILD_STANDALONE "Build binaries for standalone games" OFF)
# idtech3-wasm: the product draws with the Rust renderer (binder/src/renderer.rs
# behind renderergl2/tr_rust.c). ON builds the C renderergl2 instead: a baseline
# for harness comparisons only (tools/build-c-renderer.sh), never the product.
# idtech3-wasm: the Rust client host is the only product client
# (M7.3 deletion, Ryan verdict 2026-12-25); there is no C-client
# build flag. The C client sources stay in the tree as reference.
option(IDT3_C_RENDERER "Build the C renderergl2 (comparison baseline only)" OFF)
# idtech3-wasm: the cbot client-side bot is a profiling/harness test
# instrument, never part of a distributed build. OFF (the default, and
# what tools/build.sh produces unless IDT3_CBOT=1 is set explicitly)
# excludes cl_cbot.c and the binder/runtime cbot code entirely, so a
# shipped client has no cl_cbot to turn on. ON is for local profiling
# and harness runs only; even then cl_cbot defaults off.
option(IDT3_CBOT "Build the cbot test instrument (profiling/harness only, never distribution)" OFF)
if(IDT3_CBOT)
    add_compile_definitions(IDT3_CBOT)
    set(IDT3_CBOT_DEFINITIONS IDT3_CBOT)
else()
    set(IDT3_CBOT_DEFINITIONS "")
endif()
# idtech3-wasm: the server host is Rust (M3.13 deletion); the nine C
# server files are retired (binder/retired.toml) and sv_rust.c's SV_*
# wrappers serve callers (binder rule 8).

# idtech3-wasm: PC script parser flip. OFF keeps l_precomp.c behind the
# botlib export table; ON repoints it at rust/script (pc_rust.c). Build
# flag only, no runtime switch (binder rule 7). Default on after the
# differential evidence verdict, then the flag and C guest path delete.
option(IDT3_RUST_PC "Serve PC_* traps from the Rust script parser" OFF)
if(IDT3_RUST_PC)
    add_compile_definitions(IDT3_RUST_PC)
endif()
# idtech3-wasm: botlib mixed-lib dispatch flip (campaign M3). OFF keeps
# every botlib trap on the C adapter exactly as before; ON routes traps
# through bots::dispatch with a Rust botlib instance beside C. The
# product assignment is empty (all-C) until a config source exists, so
# ON changes no behavior yet; per-slot rust assignment is proven in
# harness/match-runner. Build flag only, no runtime switch (binder
# rule 7). Default on after the statistical evidence verdict, then the
# flag and the C guest path delete.
option(IDT3_RUST_BOTLIB "Serve botlib traps through Rust dispatch" OFF)
if(IDT3_RUST_BOTLIB)
    add_compile_definitions(IDT3_RUST_BOTLIB)
endif()
option(USE_RENDERER_DLOPEN "Dynamically load the renderer(s)" ON)
option(USE_OPENAL "OpenAL audio" ON)
option(USE_OPENAL_DLOPEN "Dynamically load OpenAL" ON)
option(USE_HTTP "HTTP download support" ON)
option(USE_CODEC_VORBIS "Ogg Vorbis support" ON)
option(USE_CODEC_OPUS "Ogg Opus support" ON)
option(USE_VOIP "Voice chat" ON)
option(USE_MUMBLE "Mumble support" ON)
option(USE_FREETYPE "Freetype font rendering" OFF)

option(USE_INTERNAL_LIBS "Use internally packaged libraries" ON)
option(USE_INTERNAL_SDL "Use internal SDL binary (if available)" ${USE_INTERNAL_LIBS})
option(USE_INTERNAL_ZLIB "Use internal copy of zlib" ${USE_INTERNAL_LIBS})
option(USE_INTERNAL_JPEG "Use internal copy of libjpeg" ${USE_INTERNAL_LIBS})
option(USE_INTERNAL_OGG "Use internal copy of ogg" ${USE_INTERNAL_LIBS})
option(USE_INTERNAL_VORBIS "Use internal copy of vorbis" ${USE_INTERNAL_LIBS})
option(USE_INTERNAL_OPUS "Use internal copy of opus" ${USE_INTERNAL_LIBS})

# Release build by default, set externally if you want something else
if(NOT CMAKE_CONFIGURATION_TYPES AND NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

# Try to enable LTO by default
include(CheckIPOSupported)
check_ipo_supported(RESULT IPO_SUPPORTED)
if(IPO_SUPPORTED)
    set(CMAKE_INTERPROCEDURAL_OPTIMIZATION TRUE)
    set(CMAKE_INTERPROCEDURAL_OPTIMIZATION_DEBUG FALSE)
endif()

set(CMAKE_C_STANDARD 99)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_SHARED_LIBRARY_PREFIX "")

if(NOT PRODUCT_VERSION)
    set(PRODUCT_VERSION "${CMAKE_PROJECT_VERSION}")

    if(EXISTS "${CMAKE_SOURCE_DIR}/.git")
        execute_process(
            COMMAND git describe --tags --exact-match
            WORKING_DIRECTORY "${CMAKE_SOURCE_DIR}"
            OUTPUT_VARIABLE GIT_TAG
            OUTPUT_STRIP_TRAILING_WHITESPACE
            ERROR_QUIET)

        if(NOT GIT_TAG STREQUAL "${PRODUCT_VERSION}")
            execute_process(
                COMMAND git show -s --pretty=format:%h
                WORKING_DIRECTORY "${CMAKE_SOURCE_DIR}"
                OUTPUT_VARIABLE GIT_REV
                OUTPUT_STRIP_TRAILING_WHITESPACE
                ERROR_QUIET)

            if(GIT_REV)
                set(PRODUCT_VERSION "${PRODUCT_VERSION}_g${GIT_REV}")
            endif()
        endif()
    endif()
endif()

add_compile_definitions(PRODUCT_VERSION="${PRODUCT_VERSION}")

# For CI to read from
file(GENERATE OUTPUT ${CMAKE_BINARY_DIR}/version.txt CONTENT ${PRODUCT_VERSION})

if(DEFINED ENV{SOURCE_DATE_EPOCH})
    string(TIMESTAMP PRODUCT_DATE "%b %d %Y" UTC)
    add_compile_definitions(PRODUCT_DATE="${PRODUCT_DATE}")
endif()

set(SOURCE_DIR ${CMAKE_SOURCE_DIR}/code)

include(compilers/all)
include(platforms/all)
include(libraries/all)

include(server)
include(renderer_gl1)
include(renderer_gl2)
include(client)
include(basegame)
include(missionpack)

include(post_configure)
include(installer)
