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
        Self {
            feet: mins_up + 1.0,
            waist: (mins_up + view_height) * 0.5,
            head: view_height,
        }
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
    let feet = contents(crate::math::ma(origin, probe.feet, up_normal))?;
    if feet & liquid_mask == 0 {
        return Ok(WaterSample {
            level: 0,
            contents: 0,
        });
    }
    let waist = contents(crate::math::ma(origin, probe.waist, up_normal))?;
    if waist & liquid_mask == 0 {
        return Ok(WaterSample {
            level: 1,
            contents: feet,
        });
    }
    let head = contents(crate::math::ma(origin, probe.head, up_normal))?;
    Ok(WaterSample {
        level: if head & liquid_mask == 0 { 2 } else { 3 },
        contents: feet,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::convert::Infallible;

    const WATER: i32 = 32;

    #[test]
    fn water_levels_at_feet_waist_head() {
        let probe = WaterProbe::stock(-24.0, 26.0);
        assert_eq!(probe.feet, -23.0);
        assert_eq!(probe.waist, 1.0);
        assert_eq!(probe.head, 26.0);
        for (surface, want_level) in [(-30.0, 0), (-20.0, 1), (10.0, 2), (40.0, 3)] {
            let mut calls = 0;
            let sample = sample_water_level(
                [0.0; 3],
                [0.0, 0.0, 1.0],
                &probe,
                WATER,
                &mut |point: Vec3| -> Result<i32, Infallible> {
                    calls += 1;
                    Ok(if point[2] < surface { WATER } else { 0 })
                },
            )
            .unwrap();
            assert_eq!(sample.level, want_level, "surface {surface}");
            assert_eq!(
                sample.contents,
                if want_level == 0 { 0 } else { WATER },
                "surface {surface}"
            );
            if want_level == 0 {
                assert_eq!(calls, 1, "dry feet sample stops early");
            }
        }
    }

    #[test]
    fn water_samples_follow_up_normal() {
        let probe = WaterProbe::stock(-24.0, 26.0);
        let sample = sample_water_level(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            &probe,
            WATER,
            &mut |point: Vec3| -> Result<i32, Infallible> {
                Ok(if point[0] < 10.0 { WATER } else { 0 })
            },
        )
        .unwrap();
        assert_eq!(sample.level, 2);
        assert_eq!(sample.contents, WATER);
    }
}
