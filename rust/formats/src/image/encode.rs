//! JPEG encoding for screenshots and AVI motion frames
//! (Emscripten removal E3.1).
//!
//! Behavior contract is `RE_SaveJPGToBuffer` in
//! `engine/code/renderercommon/tr_image_jpg.c`: RGB input,
//! quality limited to baseline values, chroma subsampling
//! disabled at quality 85 and above, and rows flipped
//! because the renderer capture buffer is bottom-up.
//! Encoded bytes do not match libjpeg; acceptance is
//! decode-back equivalence and pixel tolerance.
//!
//! The encoder is `jpeg-encoder` 0.7.1, approved by Ryan
//! 2026-12-25, no default features: no_std plus alloc, no
//! generated JS, no transitive dependencies.

use alloc::vec::Vec;

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

/// Which row of the input buffer comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowOrder {
    /// Top row first, the order files store.
    TopDown,
    /// Bottom row first, the renderer capture order C flips.
    BottomUp,
}

/// Why encoding refused. Bad dimensions are values, never
/// panics: dimensions come from guests and configs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// Zero or over the JPEG limit of 65535 on a side.
    BadDimensions,
    /// Input shorter than height rows of stride bytes, or
    /// stride narrower than one RGB row.
    ShortInput,
    /// The encoder rejected the image.
    Encoder,
}

/// Encode RGB pixels as baseline JPEG. `stride` is bytes
/// per input row, at least `width * 3`; C passes row
/// padding through the same leg. Quality clamps to the
/// baseline range 1..=100 the way `jpeg_set_quality` with
/// limiting does. Subsampling is 2x2 below quality 85 and
/// 1x1 at 85 and above, matching `tr_image_jpg.c`.
pub fn encode_rgb(
    rgb: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    quality: i32,
    order: RowOrder,
) -> Result<Vec<u8>, EncodeError> {
    if width == 0 || height == 0 || width > 65535 || height > 65535 {
        return Err(EncodeError::BadDimensions);
    }
    let row = width as usize * 3;
    if stride < row || rgb.len() < stride * (height as usize - 1) + row {
        return Err(EncodeError::ShortInput);
    }
    let quality = quality.clamp(1, 100) as u8;

    // Normalize to packed top-down rows; the flip C does by
    // walking scanlines backwards happens here explicitly.
    let mut packed = Vec::with_capacity(row * height as usize);
    match order {
        RowOrder::TopDown => {
            for y in 0..height as usize {
                packed.extend_from_slice(&rgb[y * stride..y * stride + row]);
            }
        }
        RowOrder::BottomUp => {
            for y in (0..height as usize).rev() {
                packed.extend_from_slice(&rgb[y * stride..y * stride + row]);
            }
        }
    }

    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, quality);
    encoder.set_sampling_factor(if quality >= 85 {
        SamplingFactor::F_1_1
    } else {
        SamplingFactor::F_2_2
    });
    encoder
        .encode(&packed, width as u16, height as u16, ColorType::Rgb)
        .map_err(|_| EncodeError::Encoder)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::jpeg;

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgb.push((x * 255 / width.max(1)) as u8);
                rgb.push((y * 255 / height.max(1)) as u8);
                rgb.push(128);
            }
        }
        rgb
    }

    fn decode_back(jpeg_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let started = jpeg::start(jpeg_bytes);
        let picture = started.picture.expect("encoded jpeg starts");
        let (w, h) = (picture.width(), picture.height());
        let mut rgba = alloc::vec![0u8; w as usize * h as usize * 4];
        let finished = picture.finish(jpeg_bytes, &mut rgba);
        assert!(
            finished.error.is_none(),
            "decode error: {:?}",
            finished.error
        );
        (w, h, rgba)
    }

    fn max_channel_error(rgb: &[u8], rgba: &[u8]) -> u8 {
        rgb.as_chunks::<3>()
            .0
            .iter()
            .zip(rgba.as_chunks::<4>().0)
            .flat_map(|(a, b)| {
                [
                    a[0].abs_diff(b[0]),
                    a[1].abs_diff(b[1]),
                    a[2].abs_diff(b[2]),
                ]
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn round_trip_quality_90_within_tolerance() {
        let rgb = gradient(64, 48);
        let encoded = encode_rgb(&rgb, 64, 48, 64 * 3, 90, RowOrder::TopDown).unwrap();
        assert_eq!(&encoded[..2], &[0xFF, 0xD8], "SOI marker");
        let (w, h, rgba) = decode_back(&encoded);
        assert_eq!((w, h), (64, 48));
        // Smooth gradient at quality 90, no subsampling:
        // tolerance 8 per channel is generous for DCT
        // quantization on this input.
        assert!(max_channel_error(&rgb, &rgba) <= 8);
    }

    #[test]
    fn bottom_up_input_flips_rows() {
        // Top half red, bottom half blue, stored bottom-up:
        // encoded picture must show red on top.
        let (w, h) = (16u32, 16u32);
        let mut rgb = Vec::new();
        for y in 0..h {
            let color = if y < h / 2 { [0, 0, 255] } else { [255, 0, 0] };
            for _ in 0..w {
                rgb.extend_from_slice(&color);
            }
        }
        let encoded = encode_rgb(&rgb, w, h, w as usize * 3, 95, RowOrder::BottomUp).unwrap();
        let (_, _, rgba) = decode_back(&encoded);
        assert!(
            rgba[0] > 200 && rgba[2] < 55,
            "top-left is red: {:?}",
            &rgba[..4]
        );
        let bottom = (h as usize - 1) * w as usize * 4;
        assert!(
            rgba[bottom + 2] > 200 && rgba[bottom] < 55,
            "bottom-left is blue"
        );
    }

    #[test]
    fn quality_extremes_and_odd_dimensions() {
        let rgb = gradient(37, 23);
        for quality in [1, 50, 84, 85, 100, 0, 250] {
            let encoded = encode_rgb(&rgb, 37, 23, 37 * 3, quality, RowOrder::TopDown).unwrap();
            let (w, h, _) = decode_back(&encoded);
            assert_eq!((w, h), (37, 23), "quality {quality}");
        }
        // Higher quality encodes larger on this gradient.
        let low = encode_rgb(&rgb, 37, 23, 37 * 3, 10, RowOrder::TopDown).unwrap();
        let high = encode_rgb(&rgb, 37, 23, 37 * 3, 100, RowOrder::TopDown).unwrap();
        assert!(high.len() > low.len());
    }

    #[test]
    fn stride_padding_is_skipped() {
        let (w, h, stride) = (8u32, 8u32, 8 * 3 + 5);
        let mut rgb = alloc::vec![0xEEu8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let at = y * stride + x * 3;
                rgb[at..at + 3].copy_from_slice(&[200, 100, 50]);
            }
        }
        let encoded = encode_rgb(&rgb, w, h, stride, 95, RowOrder::TopDown).unwrap();
        let (_, _, rgba) = decode_back(&encoded);
        assert!(rgba[0].abs_diff(200) <= 8 && rgba[1].abs_diff(100) <= 8);
    }

    #[test]
    fn faults_are_values() {
        assert_eq!(
            encode_rgb(&[], 0, 8, 0, 90, RowOrder::TopDown),
            Err(EncodeError::BadDimensions)
        );
        assert_eq!(
            encode_rgb(&[0; 24], 8, 70000, 24, 90, RowOrder::TopDown),
            Err(EncodeError::BadDimensions)
        );
        assert_eq!(
            encode_rgb(&[0; 10], 8, 8, 24, 90, RowOrder::TopDown),
            Err(EncodeError::ShortInput)
        );
        assert_eq!(
            encode_rgb(&[0; 1000], 8, 8, 10, 90, RowOrder::TopDown),
            Err(EncodeError::ShortInput)
        );
    }
}
