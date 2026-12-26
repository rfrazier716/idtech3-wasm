//! How bright pictures come out: the gamma curve (`r_gamma`) and the
//! intensity lift (`r_intensity`) a colour texture gets before it is uploaded,
//! the ramp handed to a display that does gamma itself, and the gamma of a
//! screenshot when the display did it.
//!
//! Each case is one lookup table chosen once, then run over the colour bytes;
//! the lift and the gamma are folded into one table where both apply.

/// The brightness setting of the renderer, built when the gamma or intensity
/// changes.
pub struct Brightness {
    /// `r_gamma`: byte to byte, `255 * (b / 255) ^ (1 / gamma)`, rounded.
    gamma: [u8; 256],
    /// `r_intensity`: byte times intensity, cut at 255.
    lift: [u8; 256],
    /// The lift, then the gamma.
    both: [u8; 256],
}

/// Who applies the gamma curve to what the player sees.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gamma {
    /// The display's ramp (hardware gamma): pictures stay as they are.
    Display,
    /// The pictures themselves, before they are uploaded.
    Pictures,
}

/// Gamma as render postprocess values (E4.4): WebGL has no
/// gamma ramp, so the final pass applies `pow(color, exponent)`
/// scaled by intensity in shader, replacing `sdl_gamma.c`.
/// `ramp` remains for screenshot correction and native hosts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GammaPostprocess {
    pub exponent: f32,
    pub intensity: f32,
    pub enabled: bool,
}

pub fn gamma_postprocess(gamma: f32, intensity: f32) -> GammaPostprocess {
    let gamma = gamma.clamp(0.5, 3.0);
    GammaPostprocess {
        exponent: 1.0 / gamma,
        intensity,
        enabled: (gamma - 1.0).abs() > f32::EPSILON || (intensity - 1.0).abs() > f32::EPSILON,
    }
}

impl Brightness {
    /// `gamma` and `intensity` are taken as given (the caller clamps the
    /// cvars). `pow` is the platform's double `pow`, so the rounding matches.
    pub fn new(gamma: f32, intensity: f32, pow: impl Fn(f64, f64) -> f64) -> Self {
        let exponent = f64::from(1.0 / gamma);
        let gamma: [u8; 256] = core::array::from_fn(|b| {
            let level = f64::from(b as f32 / 255.0);
            // Truncation after adding a half (C assigns the double to an int).
            byte((255.0 * pow(level, exponent) + 0.5) as i32)
        });
        let lift: [u8; 256] = core::array::from_fn(|b| byte((b as f32 * intensity) as i32));
        let both = core::array::from_fn(|b| gamma[usize::from(lift[b])]);
        Self { gamma, lift, both }
    }

    /// The ramp a display that does gamma itself gets, the same for red,
    /// green and blue.
    pub fn ramp(&self) -> &[u8; 256] {
        &self.gamma
    }

    /// Gamma on raw screen bytes (a screenshot read back from a display that
    /// did gamma itself): every byte, whatever channel it is.
    pub fn screen(&self, bytes: &mut [u8]) {
        for b in bytes {
            *b = self.gamma[usize::from(*b)];
        }
    }

    /// Brightens the colour of RGBA pixels before upload; alpha stays. A
    /// mipmapped picture gets the intensity lift; one without mipmaps (menus,
    /// fonts, scaled pictures) only the gamma, and nothing when the display
    /// does gamma.
    pub fn picture(&self, rgba: &mut [u8], mipmapped: bool, gamma: Gamma) {
        let table = match (mipmapped, gamma) {
            (false, Gamma::Display) => return,
            (false, Gamma::Pictures) => &self.gamma,
            (true, Gamma::Display) => &self.lift,
            (true, Gamma::Pictures) => &self.both,
        };
        for pixel in rgba.as_chunks_mut::<4>().0 {
            for c in &mut pixel[..3] {
                *c = table[usize::from(*c)];
            }
        }
    }
}

fn byte(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[cfg(test)]
mod tests {
    use super::{Brightness, Gamma, gamma_postprocess};

    /// Enough of `pow` for the settings below (gamma 1 and 0.5).
    fn pow(x: f64, y: f64) -> f64 {
        if y == 2.0 { x * x } else { x }
    }

    #[test]
    fn neutral_setting_leaves_pictures_alone() {
        let b = Brightness::new(1.0, 1.0, pow);
        let mut px: [u8; 8] = [0, 17, 128, 9, 200, 254, 255, 3];
        let before = px;
        b.picture(&mut px, true, Gamma::Pictures);
        assert_eq!(px, before);
    }

    #[test]
    fn lift_saturates_and_alpha_stays() {
        let b = Brightness::new(1.0, 2.0, pow);
        let mut px = [100u8, 128, 200, 7];
        b.picture(&mut px, true, Gamma::Display);
        assert_eq!(px, [200, 255, 255, 7]);
        // without mipmaps a picture is not lifted
        let mut px = [100u8, 128, 200, 7];
        b.picture(&mut px, false, Gamma::Pictures);
        assert_eq!(px, [100, 128, 200, 7]);
    }

    #[test]
    fn gamma_moves_mid_tones_only() {
        let b = Brightness::new(0.5, 1.0, pow);
        assert_eq!(b.ramp()[0], 0);
        assert_eq!(b.ramp()[255], 255);
        assert_eq!(b.ramp()[128], 64);
        let mut shot = [64u8; 5];
        b.screen(&mut shot);
        assert_eq!(shot, [b.ramp()[64]; 5]);
    }

    #[test]
    fn gamma_postprocess_values_clamp_and_disable_at_neutral() {
        assert!(!gamma_postprocess(1.0, 1.0).enabled);
        let g = gamma_postprocess(2.0, 1.5);
        assert!(g.enabled);
        assert_eq!(g.exponent, 0.5);
        assert_eq!(gamma_postprocess(99.0, 1.0).exponent, 1.0 / 3.0);
    }
}
