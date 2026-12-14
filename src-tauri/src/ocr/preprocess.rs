use crate::clipboard_monitor::wic_codec::scale_bgra_wic;
use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone)]
pub struct OcrPreprocessResult {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    #[allow(dead_code)]
    pub inverted: bool,
    #[allow(dead_code)]
    pub upscaled_factor: u32,
}

/// Computes fast sampled ITU-R BT.601 luminance (`0..=255`) in `BGRA` pixels.
#[must_use]
pub fn compute_average_luma_bgra(bgra: &[u8]) -> u8 {
    let total_pixels = bgra.len() / 4;
    if total_pixels == 0 {
        return 255;
    }
    let step = (total_pixels / 16_384).max(1);
    let mut sum = 0_u64;
    let mut count = 0_u64;
    let mut idx = 0_usize;
    while idx < total_pixels {
        let base = idx * 4;
        let b = u32::from(bgra[base]);
        let g = u32::from(bgra[base + 1]);
        let r = u32::from(bgra[base + 2]);
        let luma = (29 * b + 150 * g + 77 * r) >> 8;
        sum += u64::from(luma);
        count += 1;
        idx += step;
    }
    u8::try_from((sum / count.max(1)).min(255)).unwrap_or(255)
}

/// Inverts RGB channels for dark-theme screenshots and guarantees opaque alpha (`255`).
pub fn invert_rgb_preserve_alpha(bgra: &mut [u8]) {
    for px in bgra.as_chunks_mut::<4>().0 {
        px[0] = 255 - px[0];
        px[1] = 255 - px[1];
        px[2] = 255 - px[2];
        px[3] = 255;
    }
}

/// Forces opaque alpha (`255`) so `Windows.Media.Ocr` (`Premultiplied`) never attenuates translucent regions.
pub fn force_opaque_alpha(bgra: &mut [u8]) {
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
}

/// Stretches narrow contrast dynamic range (`12 <= range <= 150`) to full `0..255` based on 1%-99% quantiles.
pub fn normalize_contrast_bgra(bgra: &mut [u8]) {
    let total_pixels = bgra.len() / 4;
    if total_pixels < 64 {
        return;
    }
    let step = (total_pixels / 32_768).max(1);
    let mut hist = [0_u32; 256];
    let mut sampled = 0_u32;
    let mut idx = 0_usize;
    while idx < total_pixels {
        let base = idx * 4;
        let b = u32::from(bgra[base]);
        let g = u32::from(bgra[base + 1]);
        let r = u32::from(bgra[base + 2]);
        let luma = ((29 * b + 150 * g + 77 * r) >> 8).min(255) as usize;
        hist[luma] += 1;
        sampled += 1;
        idx += step;
    }
    if sampled < 32 {
        return;
    }
    let low_target = (sampled / 100).max(1);
    let high_target = sampled.saturating_sub(low_target);
    let mut acc = 0_u32;
    let mut p_low = 0_usize;
    let mut p_high = 255_usize;
    let mut found_low = false;
    for (val, &cnt) in hist.iter().enumerate() {
        acc += cnt;
        if !found_low && acc >= low_target {
            p_low = val;
            found_low = true;
        }
        if acc >= high_target {
            p_high = val;
            break;
        }
    }
    let range = p_high.saturating_sub(p_low);
    if !(12..=150).contains(&range) {
        return;
    }
    let low_u32 = u32::try_from(p_low).unwrap_or(0);
    let range_u32 = u32::try_from(range).unwrap_or(1);
    let mut lut = [0_u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let iu = u32::try_from(i).unwrap_or(0);
        if iu <= low_u32 {
            *slot = 0;
        } else {
            let scaled = ((iu - low_u32) * 255) / range_u32;
            *slot = u8::try_from(scaled.min(255)).unwrap_or(255);
        }
    }
    for px in bgra.as_chunks_mut::<4>().0 {
        px[0] = lut[usize::from(px[0])];
        px[1] = lut[usize::from(px[1])];
        px[2] = lut[usize::from(px[2])];
    }
}

/// Applies adaptive scaling, dark-mode auto-inversion, and contrast normalization prior to OCR.
pub fn prepare_bgra_for_ocr(
    bgra: &[u8],
    width: u32,
    height: u32,
    max_dim: u32,
    auto_invert_dark: bool,
    upscale_small: bool,
) -> PanomResult<OcrPreprocessResult> {
    if width == 0 || height == 0 {
        return Err(PanomError::Config("Boş görsel OCR ile okunamaz".to_owned()));
    }
    let max_dim = max_dim.clamp(256, 4096);
    let expected_len = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| PanomError::Config("OCR görsel boyutu taşması".to_owned()))?;
    if bgra.len() < expected_len {
        return Err(PanomError::Config("BGRA piksel tamponu eksik".to_owned()));
    }

    let (mut buf, cur_w, cur_h, upscaled_factor) = if width > max_dim || height > max_dim {
        let scale = f64::from(max_dim) / f64::from(width.max(height));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let dst_w = ((f64::from(width) * scale).round() as u32).clamp(1, max_dim);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let dst_h = ((f64::from(height) * scale).round() as u32).clamp(1, max_dim);
        let scaled = scale_bgra_wic(&bgra[..expected_len], width, height, dst_w, dst_h)?;
        (scaled, dst_w, dst_h, 1)
    } else if upscale_small && (height < 120 || width < 180) {
        let factor = if (height < 48 || width < 96)
            && width.saturating_mul(3) <= max_dim
            && height.saturating_mul(3) <= max_dim
        {
            3
        } else if width.saturating_mul(2) <= max_dim && height.saturating_mul(2) <= max_dim {
            2
        } else {
            1
        };
        if factor > 1 {
            let dst_w = width * factor;
            let dst_h = height * factor;
            let scaled = scale_bgra_wic(&bgra[..expected_len], width, height, dst_w, dst_h)?;
            (scaled, dst_w, dst_h, factor)
        } else {
            (bgra[..expected_len].to_vec(), width, height, 1)
        }
    } else {
        (bgra[..expected_len].to_vec(), width, height, 1)
    };

    let avg_luma = compute_average_luma_bgra(&buf);
    let inverted = auto_invert_dark && avg_luma < 115;
    if inverted {
        invert_rgb_preserve_alpha(&mut buf);
    } else {
        force_opaque_alpha(&mut buf);
    }
    normalize_contrast_bgra(&mut buf);

    Ok(OcrPreprocessResult {
        bgra: buf,
        width: cur_w,
        height: cur_h,
        inverted,
        upscaled_factor,
    })
}
