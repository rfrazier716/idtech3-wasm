//! Fluid submersion: how deep the body stands in liquid, sampled at
//! three heights along its up direction.

use crate::Vec3;

/// Sample heights, measured from `origin` along `up_normal`. The game
/// derives them from its hull and view height (stances are its
/// policy); [`WaterProbe::stock`] gives the stock spacing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterProbe {
    pub feet: f32,
    pub waist: f32,
    pub head: f32,
}

impl WaterProbe {
    /// Stock spacing for a hull whose bottom is `mins_up` along up
    /// (negative, e.g. -24) and a view height of `view_height`: feet 1
    /// unit above the hull bottom, head at `view_height`, waist halfway
    /// between the hull bottom and the head.
    pub fn stock(mins_up: f32, view_height: f32) -> Self {
        let _ = (mins_up, view_height);
        todo!("fill: feet mins+1, head = view height, waist halfway")
    }
}

/// How submerged the body is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaterSample {
    /// 0 dry, 1 feet, 2 waist, 3 head under.
    pub level: u8,
    /// Liquid contents bits at the feet sample, 0 when dry.
    pub contents: i32,
}

/// Samples `contents` at the feet, then the waist, then the head, and
/// stops at the first sample outside `liquid_mask` (the game's liquid
/// bits, stock water, slime and lava). Never samples the waist unless
/// the feet are wet, nor the head unless the waist is.
pub fn sample_water_level<C, E>(
    origin: Vec3,
    up_normal: Vec3,
    probe: &WaterProbe,
    liquid_mask: i32,
    contents: &mut C,
) -> Result<WaterSample, E>
where
    C: FnMut(Vec3) -> Result<i32, E>,
{
    let _ = (origin, up_normal, probe, liquid_mask, contents);
    todo!("fill: three samples along up, early stop")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: sample_water_level"]
    fn water_levels_at_feet_waist_head() {
        // Liquid below a surface height h, hull mins z -24, view height
        // 26, origin z 0, stock probe: h = -30 gives level 0 and contents
        // 0; h = -20 gives level 1 with the liquid bits; h = 10 gives 2;
        // h = 40 gives 3. A dry feet sample takes exactly one contents
        // call.
        todo!()
    }

    #[test]
    #[ignore = "fill: sample_water_level"]
    fn water_samples_follow_up_normal() {
        // up_normal [1, 0, 0] with a liquid half-space x < 10 and origin
        // x 0 samples along +x: level 2 (feet and waist wet, head dry).
        todo!()
    }
}
