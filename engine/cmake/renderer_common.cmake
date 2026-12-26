include_guard(GLOBAL)

# Host-entry flip slice (Ryan verdict 2026-12-26):
# tr_image_jpg.c and the JPEG encoder subset left the product
# build; Rust formats encodes screenshots and AVI frames.
# The C-renderer comparison baseline still builds it.
if(NOT IDT3_C_RENDERER)
    set(RENDERER_COMMON_SOURCES)
else()
    set(RENDERER_COMMON_SOURCES
        ${SOURCE_DIR}/renderercommon/tr_font.c
        ${SOURCE_DIR}/renderercommon/tr_image_jpg.c
        ${SOURCE_DIR}/renderercommon/tr_image_rust.c # idtech3-wasm: replaces tr_image_bmp.c, tr_image_pcx.c, tr_image_png.c, tr_image_tga.c, tr_image_pvr.c, puff.c
        ${SOURCE_DIR}/renderercommon/tr_noise.c
    )
endif()

# Host-entry flip: sdl_gamma.c left the product build. The
# browser has no hardware gamma ramp; gamma is software in
# render::Brightness today and the gamma final pass at entry.
# The C-renderer baseline keeps sdl_gamma.c as reference.
if(IDT3_C_RENDERER)
    set(SDL_RENDERER_SOURCES
        ${SOURCE_DIR}/sdl/sdl_gamma.c
        ${SOURCE_DIR}/sdl/sdl_glimp.c
    )
else()
    set(SDL_RENDERER_SOURCES
        ${SOURCE_DIR}/sdl/sdl_glimp.c
    )
endif()

set(DYNAMIC_RENDERER_SOURCES
    ${SOURCE_DIR}/renderercommon/tr_subs.c
    ${SOURCE_DIR}/qcommon/q_shared.c
    ${SOURCE_DIR}/qcommon/q_math.c
)

if(USE_FREETYPE)
    list(APPEND RENDERER_DEFINITIONS BUILD_FREETYPE)
endif()

if(USE_RENDERER_DLOPEN)
    list(APPEND RENDERER_DEFINITIONS USE_RENDERER_DLOPEN)
elseif(BUILD_RENDERER_GL1 AND BUILD_RENDERER_GL2)
    message(FATAL_ERROR "Multiple static renderers enabled; choose one")
elseif(NOT BUILD_RENDERER_GL1 AND NOT BUILD_RENDERER_GL2)
    message(FATAL_ERROR "Zero static renderers enabled; choose one")
endif()

list(APPEND RENDERER_LIBRARIES ${COMMON_LIBRARIES})
