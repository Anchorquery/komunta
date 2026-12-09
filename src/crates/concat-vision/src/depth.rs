// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! How far each part of a photo is, and the photo cut into planes by it.
//!
//! Depth Anything V2 (the small one) reads a picture and answers, pixel by
//! pixel, how near it is - relative, not in metres: higher is nearer. The
//! answer is kept as a [`Mask`], eight bits from the farthest (0) to the
//! nearest (255), so it samples and softens like any mask.
//!
//! A photo's parallax wants planes: the whole photo at the back, then the
//! nearer parts of it, each a copy with only what is at least that near
//! left opaque. The cuts are quantiles of the depth, so each plane holds a
//! like share of the picture whatever its range, and the edge of a plane
//! is a ramp, not a step, so it does not cut a hair in two.

use concat_core::frame::{BYTES_PER_PIXEL, Frame};

use crate::mask::Mask;

/// The long side the model reads at: what it was trained on.
pub const SIDE: u32 = 518;

/// The model's patch: both sides of its input are a multiple of this.
const PATCH: u32 = 14;

/// ImageNet's mean and spread, per channel, as the model was trained with.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// How wide a plane's soft edge is, in the `0..=1` of depth.
pub const SOFT: f32 = 0.06;

/// The size the model reads a `width` × `height` picture at: the long side
/// [`SIDE`], the short one following the picture's shape, both rounded to
/// the patch.
pub fn input_size(width: u32, height: u32) -> (u32, u32) {
    let (width, height) = (width.max(1), height.max(1));
    let scale = f64::from(SIDE) / f64::from(width.max(height));
    let side = |length: u32| {
        let scaled = (f64::from(length) * scale / f64::from(PATCH)).round() as u32;
        scaled.max(1) * PATCH
    };
    (side(width), side(height))
}

/// The frame as the model reads it: three planes, red then green then
/// blue, normalised as ImageNet, at `width` × `height`, bilinear from the
/// frame.
pub fn planes(frame: &Frame, width: u32, height: u32) -> Vec<f32> {
    let (fw, fh) = (frame.width() as usize, frame.height() as usize);
    let (width, height) = (width as usize, height as usize);
    let pixels = frame.pixels();
    let at = |x: usize, y: usize, c: usize| f32::from(pixels[(y * fw + x) * BYTES_PER_PIXEL + c]) / 255.0;
    let mut data = vec![0f32; 3 * width * height];
    for y in 0..height {
        let sy = ((y as f32 + 0.5) * fh as f32 / height as f32 - 0.5).clamp(0.0, (fh - 1) as f32);
        let (y0, fy) = (sy.floor() as usize, sy.fract());
        let y1 = (y0 + 1).min(fh - 1);
        for x in 0..width {
            let sx = ((x as f32 + 0.5) * fw as f32 / width as f32 - 0.5).clamp(0.0, (fw - 1) as f32);
            let (x0, fx) = (sx.floor() as usize, sx.fract());
            let x1 = (x0 + 1).min(fw - 1);
            for c in 0..3 {
                let top = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
                let bottom = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
                let value = top * (1.0 - fy) + bottom * fy;
                data[(c * height + y) * width + x] = (value - MEAN[c]) / STD[c];
            }
        }
    }
    data
}

/// The model's raw answer as a depth map: stretched so its nearest is 255
/// and its farthest 0. A flat answer is all far.
pub fn normalise(data: &[f32], width: u32, height: u32) -> Result<Mask, String> {
    let size = width as usize * height as usize;
    let values = data.get(..size).ok_or("depth: the model's answer is the wrong size")?;
    let (low, high) = values
        .iter()
        .filter(|v| v.is_finite())
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let range = high - low;
    let bytes = values
        .iter()
        .map(|&v| {
            if range > f32::EPSILON && v.is_finite() {
                (((v - low) / range).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            } else {
                0
            }
        })
        .collect();
    Mask::from_bytes(width, height, bytes).ok_or_else(|| "depth: the model's answer is the wrong size".to_owned())
}

/// Where to cut `depth` into `planes` planes: `planes - 1` depths in
/// `0..=1`, farthest first, each a quantile so the planes share the
/// picture alike.
pub fn cuts(depth: &Mask, planes: usize) -> Vec<f32> {
    let mut counts = [0usize; 256];
    for &value in depth.bytes() {
        counts[usize::from(value)] += 1;
    }
    let total = depth.bytes().len().max(1);
    (1..planes.max(1))
        .map(|plane| {
            let wanted = total * plane / planes;
            let mut seen = 0;
            let level = counts
                .iter()
                .position(|&count| {
                    seen += count;
                    seen > wanted
                })
                .unwrap_or(255);
            level as f32 / 255.0
        })
        .collect()
}

/// How opaque each pixel of a `width` × `height` plane is: what is nearer
/// than `cut` kept, what is farther gone, a ramp of [`SOFT`] between.
pub fn plane_alpha(depth: &Mask, cut: f32, width: u32, height: u32) -> Mask {
    let (low, high) = (cut - SOFT / 2.0, cut + SOFT / 2.0);
    let mut bytes = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        let v = (y as f32 + 0.5) / height as f32;
        for x in 0..width {
            let u = (x as f32 + 0.5) / width as f32;
            let t = ((depth.sample(u, v) - low) / (high - low)).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            bytes.push((smooth * 255.0 + 0.5) as u8);
        }
    }
    Mask::from_bytes(width, height, bytes).expect("sides and bytes agree")
}

/// `photo` with `alpha` as its alpha: one plane, ready to be a PNG.
pub fn plane(photo: &Frame, alpha: &Mask) -> Frame {
    let mut pixels = photo.pixels().to_vec();
    for (pixel, &a) in pixels.chunks_exact_mut(BYTES_PER_PIXEL).zip(alpha.bytes()) {
        pixel[3] = ((u16::from(pixel[3]) * u16::from(a) + 127) / 255) as u8;
    }
    Frame::from_rgba(photo.width(), photo.height(), pixels).expect("sides and bytes agree")
}

/// The planes of `photo` over `depth`, nearest last: the photo whole, then
/// one per cut. `planes` counts the whole photo.
pub fn split(photo: &Frame, depth: &Mask, planes: usize) -> Vec<Frame> {
    let mut out = vec![photo.clone()];
    for cut in cuts(depth, planes) {
        out.push(plane(photo, &plane_alpha(depth, cut, photo.width(), photo.height())));
    }
    out
}

/// The model, loaded once.
#[cfg(feature = "infer")]
pub struct Estimator {
    model: std::sync::Mutex<crate::runtime::Model>,
}

#[cfg(feature = "infer")]
impl Estimator {
    /// Loads the model from its file; see [`crate::models::ModelId::Depth`].
    pub fn load(file: &std::path::Path) -> Result<Estimator, String> {
        Ok(Estimator {
            model: std::sync::Mutex::new(crate::runtime::Model::from_file(file)?),
        })
    }

    /// How near each part of `frame` is, at the size the model read it.
    pub fn depth(&self, frame: &Frame) -> Result<Mask, String> {
        if frame.width() == 0 || frame.height() == 0 {
            return Err("depth: an empty picture".to_owned());
        }
        let (width, height) = input_size(frame.width(), frame.height());
        let mut model = self.model.lock().map_err(|_| "depth: model poisoned")?;
        let answer = model.run(
            vec![crate::runtime::Input {
                name: "pixel_values",
                dims: vec![1, 3, height as usize, width as usize],
                data: planes(frame, width, height).into(),
            }],
            &["predicted_depth"],
        )?;
        let depth = &answer[0];
        // [1, h, w] as exported; the last two are the map's sides.
        let sides: Vec<usize> = depth.dims.iter().rev().take(2).copied().collect();
        let (w, h) = match sides.as_slice() {
            [w, h] => (*w as u32, *h as u32),
            _ => return Err(format!("depth: an answer shaped {:?}", depth.dims)),
        };
        normalise(&depth.data, w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A left-to-right ramp: far on the left, near on the right.
    fn ramp(width: u32, height: u32) -> Mask {
        let bytes = (0..height)
            .flat_map(|_| (0..width).map(move |x| (x * 255 / (width - 1)) as u8))
            .collect();
        Mask::from_bytes(width, height, bytes).unwrap()
    }

    #[test]
    fn the_input_keeps_the_shape_on_the_patch() {
        assert_eq!(input_size(1920, 1080), (518, 294));
        assert_eq!(input_size(1080, 1920), (294, 518));
        assert_eq!(input_size(500, 500), (518, 518));
        let (w, h) = input_size(4000, 10);
        assert_eq!((w % PATCH, h % PATCH), (0, 0));
        assert!(h >= PATCH);
    }

    #[test]
    fn the_planes_are_normalised_as_imagenet() {
        let mut frame = Frame::black(4, 2);
        frame.fill([255, 255, 255, 255]);
        let data = planes(&frame, 2, 2);
        assert_eq!(data.len(), 12);
        for c in 0..3 {
            let expected = (1.0 - MEAN[c]) / STD[c];
            assert!((data[c * 4] - expected).abs() < 1e-5);
        }
    }

    #[test]
    fn the_answer_is_stretched_nearest_to_white() {
        let depth = normalise(&[2.0, 4.0, 6.0, 4.0], 2, 2).unwrap();
        assert_eq!(depth.bytes(), &[0, 128, 255, 128]);
        assert!(normalise(&[1.0; 4], 2, 2).unwrap().bytes().iter().all(|&v| v == 0));
        assert!(normalise(&[1.0; 3], 2, 2).is_err());
    }

    #[test]
    fn the_cuts_share_the_picture_alike() {
        let cuts = cuts(&ramp(256, 4), 3);
        assert_eq!(cuts.len(), 2);
        assert!((cuts[0] - 1.0 / 3.0).abs() < 0.02, "{cuts:?}");
        assert!((cuts[1] - 2.0 / 3.0).abs() < 0.02, "{cuts:?}");
        assert!(super::cuts(&ramp(8, 1), 1).is_empty());
    }

    #[test]
    fn a_plane_keeps_what_is_near_with_a_soft_edge() {
        let depth = ramp(100, 1);
        let alpha = plane_alpha(&depth, 0.5, 100, 1);
        assert_eq!(alpha.bytes()[0], 0, "the far left is gone");
        assert_eq!(alpha.bytes()[99], 255, "the near right is kept");
        let edge = alpha.bytes()[50];
        assert!(edge > 0 && edge < 255, "the edge is a ramp: {edge}");

        let mut photo = Frame::black(100, 1);
        photo.fill([10, 20, 30, 255]);
        let planes = split(&photo, &depth, 3);
        assert_eq!(planes.len(), 3);
        assert_eq!(planes[0].pixel(0, 0), Some([10, 20, 30, 255]), "the back is the photo whole");
        assert_eq!(planes[2].pixel(0, 0).unwrap()[3], 0);
        assert_eq!(planes[2].pixel(99, 0).unwrap()[3], 255);
        // Each plane nearer keeps less.
        let opaque = |frame: &Frame| frame.pixels().chunks(4).filter(|p| p[3] > 127).count();
        assert!(opaque(&planes[1]) > opaque(&planes[2]));
    }
}
