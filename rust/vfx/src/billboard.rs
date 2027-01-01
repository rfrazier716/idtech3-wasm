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
//! Roll uses `deterministic-math` sine and cosine, not libm.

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
    let _ = (billboard, view_axis);
    todo!("fill: transcribe RB_SurfaceSprite + RB_AddQuadStampExt")
}

/// Builds [`billboard_quad`] and submits it as one polygon.
pub fn emit_billboard(
    scene: &mut dyn Scene,
    shader: ShaderHandle,
    billboard: &Billboard,
    view_axis: &[Vec3; 3],
) {
    let _ = (scene, shader, billboard, view_axis);
    todo!("fill: scene.add_poly(shader, &billboard_quad(..))")
}
