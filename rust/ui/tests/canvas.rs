//! Canvas layout, inverse projection and shape drawing.
//!
//! Oracles: `oracle_ui_layout` transcribes `UI_Init` and
//! `UI_AdjustFrom640` in `engine/code/q3_ui/ui_atoms.c` in f32 (QVM);
//! `oracle_cg_adjust` transcribes `CG_AdjustFrom640`, and the shape
//! oracles `CG_FillRect`, `CG_DrawRect`, `CG_DrawTopBottom`,
//! `CG_DrawSides` and `CG_DrawPic`, in `engine/code/cgame/cg_drawtools.c`,
//! as `Call` sequences over `common::RecordingDraw`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: every common::DISPLAYS entry at 640x480 virtual: Center scale and bias bit-identical to oracle_ui_layout (wide branch and stretch branch)"]
fn center_matches_ui_adjust_from_640() {}

#[test]
#[ignore = "fill: every display: Stretch bit-identical to oracle_cg_adjust, bias 0"]
fn stretch_matches_cg_adjust_from_640() {}

#[test]
#[ignore = "fill: wide displays: Left bias 0, Right bias twice Center's, same uniform scale; virtual right edge of Right lands on the display edge"]
fn left_and_right_pin_the_edges() {}

#[test]
#[ignore = "fill: 1280x1024 and 720x1280: Left/Center/Right equal Stretch (stock q3_ui non-wide branch), no vertical letterbox"]
fn narrow_display_falls_back_to_stretch() {}

#[test]
#[ignore = "fill: 1280x720 and 320x240 virtual: the width test and factors follow the module-doc expressions; 640x480 reduces to the stock bits"]
fn other_virtual_sizes_generalize() {}

#[test]
#[ignore = "fill: seeded virtual points over every display and anchor: to_virtual(to_physical(p)) within 1 ulp-scale tolerance; display corners map onto visible()"]
fn to_virtual_inverts_to_physical() {}

#[test]
#[ignore = "fill: Center on 1600x900: visible x from -bias/scale to 640 + bias/scale, y 0..480; Stretch and 4:3: exactly the virtual rect"]
fn visible_covers_the_display() {}

#[test]
#[ignore = "fill: width or height 0, negative, and virtual 0 or NaN: zero scale, to_virtual answers the origin, drawing emits zero-size finite quads"]
fn degenerate_display_never_nans() {}

#[test]
#[ignore = "fill: Stretch: SetColor(c), one Pic with st all zero over the white shader, SetColor(None): equal to the oracle sequence"]
fn fill_rect_matches_cg_fill_rect() {}

#[test]
#[ignore = "fill: Stretch and Center on a wide display: four quads top, bottom, left, right with the stock per-axis thickness scaling, bracketed by set/reset"]
fn draw_border_matches_cg_draw_rect() {}

#[test]
#[ignore = "fill: st (0,0,1,1), no color calls; draw_pic_st passes st through untouched"]
fn draw_pic_matches_cg_draw_pic() {}

#[test]
#[ignore = "fill: fractions 0, 0.25, 1 in all four BarFill directions: back quad first when given, fill quad size and origin; 0 draws no fill quad"]
fn bar_fills_each_direction() {}

#[test]
#[ignore = "fill: fraction -1, 2, NaN, inf: clamped to [0, 1], NaN empty; never a negative or NaN size"]
fn bar_fraction_is_clamped() {}

#[test]
#[ignore = "fill: set_anchor Left/Right/Center in one frame: layouts equal CanvasLayout::new for each; Draw2d::display is read once at Canvas::new"]
fn set_anchor_rebuilds_without_host_reads() {}

#[test]
#[ignore = "fill: points on each edge and corner inside, just outside outside, NaN outside (UI_MouseEvent bounds test)"]
fn rect_contains_is_edge_inclusive() {}
