//! Camera-facing quads.
//!
//! C is the spec: `RB_SurfaceSprite` and `RB_AddQuadStampExt`
//! (`engine/code/renderergl1/tr_surface.c`) for the corner vectors
//! (left = view axis 1, up = view axis 2, rotated by the roll angle as
//! stock does), the corner order (`+left+up`, `-left+up`, `-left-up`,
//! `+left-up`) and texture coordinates (`(0,0)`, `(1,0)`, `(1,1)`,
//! `(0,1)`); `CG_AddParticleToScene`'s billboard arms
//! (`engine/code/cgame/cg_particles.c`) for separate width and height.
//!
//! Not carried over: `RT_SPRITE` refEntities built by the renderer back
//! end and the mirror-view flip. Here the game gets four
//! [`SceneVertex`]es submitted through `Scene::add_poly`, in the stock
//! corner order; a mirrored view passes its own axes.
//!
//! Roll uses `deterministic-math` sine and cosine, not libm, and the
//! angle is formed in f32 where the renderer forms it from `M_PI` in
//! double precision, so a rolled corner can differ from stock by an
//! ulp.

use contracts::{Scene, SceneVertex, ShaderHandle, Vec3};

/// One camera-facing quad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Billboard {
    pub origin: Vec3,
    /// Half extent along the view's left axis (stock sprite `radius`).
    pub half_width: f32,
    /// Half extent along the view's up axis (stock sprite `radius`).
    pub half_height: f32,
    /// Roll about the view direction in degrees (stock `rotation`);
    /// exactly 0 skips the trigonometry, as stock does.
    pub rotation_deg: f32,
    pub rgba: [u8; 4],
}

/// The quad's four vertices in stock corner order.
/// `view_axis` is the camera's forward, left, up rows.
pub fn billboard_quad(billboard: &Billboard, view_axis: &[Vec3; 3]) -> [SceneVertex; 4] {
    use deterministic_math::{ma, scale};
    let (left, up) = if billboard.rotation_deg == 0.0 {
        (
            scale(view_axis[1], billboard.half_width),
            scale(view_axis[2], billboard.half_height),
        )
    } else {
        // Stock: ang = M_PI * rotation / 180, then the left and up
        // vectors rotated in the view plane (RB_SurfaceSprite).
        let ang = core::f32::consts::PI * billboard.rotation_deg / 180.0;
        let (s, c) = deterministic_math::sin_cos(ang);
        (
            ma(
                scale(view_axis[1], c * billboard.half_width),
                -s * billboard.half_width,
                view_axis[2],
            ),
            ma(
                scale(view_axis[2], c * billboard.half_height),
                s * billboard.half_height,
                view_axis[1],
            ),
        )
    };
    let o = billboard.origin;
    let corner = |ls: f32, us: f32, st: [f32; 2]| SceneVertex {
        xyz: [
            o[0] + ls * left[0] + us * up[0],
            o[1] + ls * left[1] + us * up[1],
            o[2] + ls * left[2] + us * up[2],
        ],
        st,
        modulate: billboard.rgba,
    };
    // Stock corner order and st (RB_AddQuadStampExt). The sign
    // multiplies are exact, so unrotated corners keep stock bits.
    [
        corner(1.0, 1.0, [0.0, 0.0]),
        corner(-1.0, 1.0, [1.0, 0.0]),
        corner(-1.0, -1.0, [1.0, 1.0]),
        corner(1.0, -1.0, [0.0, 1.0]),
    ]
}

/// Builds [`billboard_quad`] and submits it as one polygon.
pub fn emit_billboard(
    scene: &mut dyn Scene,
    shader: ShaderHandle,
    billboard: &Billboard,
    view_axis: &[Vec3; 3],
) {
    scene.add_poly(shader, &billboard_quad(billboard, view_axis));
}
