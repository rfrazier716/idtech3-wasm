# Import variables from misc/lib-versions.sh
file(STRINGS ${CMAKE_SOURCE_DIR}/misc/lib-versions.sh LIB_VERSIONS_CONTENT
    REGEX "^[A-Z_]+=[^ ]+")
foreach(LINE ${LIB_VERSIONS_CONTENT})
    if(LINE MATCHES "^([A-Z_]+)=(.+)$")
        set(${CMAKE_MATCH_1} ${CMAKE_MATCH_2})
    endif()
endforeach()

include(libraries/curl)
include(libraries/freetype)
# Host-entry flip slice: libjpeg only for the C-renderer
# baseline; libogg/libopus/libvorbis/opusfile left the build
# with snd_codec_ogg.c/snd_codec_opus.c (Rust decoders).
if(IDT3_C_RENDERER)
    include(libraries/jpeg)
endif()
# idtech3-wasm: OpenAL is replaced by rust/audio software mixing via SDL2 audio output
include(libraries/sdl)
# idtech3-wasm: zlib was only used for pk3 files, which rust/vfs reads now
