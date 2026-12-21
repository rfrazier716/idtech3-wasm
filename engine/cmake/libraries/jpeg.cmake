if(NOT BUILD_RENDERER_GL1 AND NOT BUILD_RENDERER_GL2)
    return()
endif()

include(utils/disable_warnings)
include(utils/find_include_dirs)

set(INTERNAL_JPEG_DIR ${SOURCE_DIR}/thirdparty/jpeg-${JPEG_VERSION})

if(USE_INTERNAL_JPEG)
    file(GLOB_RECURSE JPEG_SOURCES ${INTERNAL_JPEG_DIR}/j*.c)
    # idtech3-wasm: decoding is in rust/formats (tr_image_rust.c); only the
    # encoder (screenshots, video) is built. harness/oracles/image-jpeg builds
    # the decoder as the reference.
    list(FILTER JPEG_SOURCES EXCLUDE REGEX "/(jd(apimin|apistd|arith|atasrc|coefct|color|dctmgr|huff|input|mainct|marker|master|merge|postct|sample|trans)|jidct(flt|fst|int)|jquant[12])\\.c$")
    disable_warnings(${JPEG_SOURCES})
    find_include_dirs(JPEG_INCLUDE_DIRS ${INTERNAL_JPEG_DIR})
    set(JPEG_DEFINITIONS USE_INTERNAL_JPEG)
    list(APPEND RENDERER_LIBRARY_SOURCES ${JPEG_SOURCES})
else()
    find_package(JPEG REQUIRED)
endif()

list(APPEND RENDERER_LIBRARIES ${JPEG_LIBRARIES})
list(APPEND RENDERER_INCLUDE_DIRS ${JPEG_INCLUDE_DIRS})
list(APPEND RENDERER_DEFINITIONS ${JPEG_DEFINTIONS})
