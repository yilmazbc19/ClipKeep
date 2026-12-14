#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::similar_names
)]
use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EcLevel {
    L = 1,
    M = 0,
    Q = 3,
    H = 2,
}

impl EcLevel {
    const fn from_bits(bits: u8) -> Self {
        match bits & 0x03 {
            0 => Self::M,
            1 => Self::L,
            2 => Self::H,
            _ => Self::Q,
        }
    }

    const fn table_idx(self) -> usize {
        match self {
            Self::L => 0,
            Self::M => 1,
            Self::Q => 2,
            Self::H => 3,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RsBlockSpec {
    ec_cw: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
}

const fn spec(ec_cw: usize, g1_blocks: usize, g1_data: usize, g2_blocks: usize, g2_data: usize) -> RsBlockSpec {
    RsBlockSpec {
        ec_cw,
        g1_blocks,
        g1_data,
        g2_blocks,
        g2_data,
    }
}

// ISO/IEC 18004 Table 9 for Versions 1..=15 (`[L, M, Q, H]`)
const VERSION_SPECS: [(usize, [RsBlockSpec; 4]); 15] = [
    (26, [spec(7, 1, 19, 0, 0), spec(10, 1, 16, 0, 0), spec(13, 1, 13, 0, 0), spec(17, 1, 9, 0, 0)]),
    (44, [spec(10, 1, 34, 0, 0), spec(16, 1, 28, 0, 0), spec(22, 1, 22, 0, 0), spec(28, 1, 16, 0, 0)]),
    (70, [spec(15, 1, 55, 0, 0), spec(26, 1, 44, 0, 0), spec(18, 2, 17, 0, 0), spec(22, 2, 13, 0, 0)]),
    (100, [spec(20, 1, 80, 0, 0), spec(18, 2, 32, 0, 0), spec(26, 2, 24, 0, 0), spec(16, 4, 9, 0, 0)]),
    (134, [spec(26, 1, 108, 0, 0), spec(24, 2, 43, 0, 0), spec(18, 2, 15, 2, 16), spec(22, 2, 11, 2, 12)]),
    (172, [spec(18, 2, 68, 0, 0), spec(16, 4, 27, 0, 0), spec(24, 4, 19, 0, 0), spec(28, 4, 15, 0, 0)]),
    (196, [spec(20, 2, 78, 0, 0), spec(18, 4, 31, 0, 0), spec(18, 2, 14, 4, 15), spec(26, 4, 13, 1, 14)]),
    (242, [spec(24, 2, 97, 0, 0), spec(22, 2, 38, 2, 39), spec(22, 4, 18, 2, 19), spec(26, 4, 14, 2, 15)]),
    (292, [spec(30, 2, 116, 0, 0), spec(22, 3, 36, 2, 37), spec(20, 4, 16, 4, 17), spec(24, 4, 12, 4, 13)]),
    (346, [spec(18, 2, 68, 2, 69), spec(26, 4, 43, 1, 44), spec(24, 6, 19, 2, 20), spec(28, 6, 15, 2, 16)]),
    (404, [spec(20, 4, 81, 0, 0), spec(30, 1, 50, 4, 51), spec(28, 4, 22, 4, 23), spec(24, 3, 12, 8, 13)]),
    (466, [spec(24, 2, 92, 2, 93), spec(22, 6, 36, 2, 37), spec(26, 4, 20, 6, 21), spec(28, 7, 14, 4, 15)]),
    (532, [spec(26, 4, 107, 0, 0), spec(22, 8, 37, 1, 38), spec(24, 8, 20, 4, 21), spec(22, 12, 11, 4, 12)]),
    (581, [spec(30, 3, 115, 1, 116), spec(24, 4, 40, 5, 41), spec(20, 11, 16, 5, 17), spec(24, 11, 12, 5, 13)]),
    (655, [spec(22, 5, 87, 1, 88), spec(24, 5, 41, 5, 42), spec(30, 5, 24, 7, 25), spec(24, 11, 12, 7, 13)]),
];

const ALIGN_POS: [&[usize]; 15] = [
    &[],
    &[6, 18],
    &[6, 22],
    &[6, 26],
    &[6, 30],
    &[6, 34],
    &[6, 22, 38],
    &[6, 24, 42],
    &[6, 26, 46],
    &[6, 28, 50],
    &[6, 30, 54],
    &[6, 32, 58],
    &[6, 34, 62],
    &[6, 26, 46, 66],
    &[6, 26, 48, 70],
];

// GF(256) with primitive polynomial x^8 + x^4 + x^3 + x^2 + 1 (0x11d)
struct Gf256 {
    exp: [u8; 512],
    log: [u8; 256],
}

impl Gf256 {
    const fn init() -> Self {
        let mut exp = [0_u8; 512];
        let mut log = [0_u8; 256];
        let mut x = 1_u16;
        let mut i = 0_usize;
        while i < 255 {
            exp[i] = x as u8;
            exp[i + 255] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x >= 256 {
                x ^= 0x11d;
            }
            i += 1;
        }
        Self { exp, log }
    }

    const fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            self.exp[(self.log[a as usize] as usize) + (self.log[b as usize] as usize)]
        }
    }

    const fn div(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            let diff = (self.log[a as usize] as usize) + 255 - (self.log[b as usize] as usize);
            self.exp[diff % 255]
        }
    }

    const fn pow(&self, base: u8, power: usize) -> u8 {
        if base == 0 {
            0
        } else {
            self.exp[((self.log[base as usize] as usize) * power) % 255]
        }
    }
}

const GF: Gf256 = Gf256::init();

fn poly_eval(poly: &[u8], x: u8) -> u8 {
    let mut acc = 0_u8;
    for &coef in poly {
        acc = GF.mul(acc, x) ^ coef;
    }
    acc
}

#[cfg(test)]
fn poly_scale(p: &[u8], s: u8) -> Vec<u8> {
    p.iter().map(|&c| GF.mul(c, s)).collect()
}

fn rs_correct_block(block: &mut [u8], ec_cw: usize) -> Result<(), ()> {
    let n = block.len();
    let mut syndromes = vec![0_u8; ec_cw];
    let mut has_error = false;
    for (i, syn) in syndromes.iter_mut().enumerate() {
        let x = GF.exp[i];
        let val = poly_eval(block, x);
        if val != 0 {
            has_error = true;
        }
        *syn = val;
    }
    if !has_error {
        return Ok(());
    }

    // Berlekamp-Massey for error locator polynomial Lambda (lowest power first in `bm_lambda`)
    let mut lambda = vec![1_u8];
    let mut old_lambda = vec![1_u8];
    let mut b_shift = 1_usize;
    let mut prev_delta = 1_u8;

    for k in 0..ec_cw {
        let mut delta = syndromes[k];
        for j in 1..lambda.len() {
            delta ^= GF.mul(lambda[j], syndromes[k - j]);
        }
        if delta == 0 {
            b_shift += 1;
        } else {
            let scale = GF.div(delta, prev_delta);
            let mut shifted = vec![0_u8; old_lambda.len() + b_shift];
            for (idx, &v) in old_lambda.iter().enumerate() {
                shifted[idx + b_shift] = GF.mul(v, scale);
            }
            let next_len = lambda.len().max(shifted.len());
            let mut next_lambda = vec![0_u8; next_len];
            for (i, &v) in lambda.iter().enumerate() {
                next_lambda[i] ^= v;
            }
            for (i, &v) in shifted.iter().enumerate() {
                next_lambda[i] ^= v;
            }
            if 2 * (lambda.len() - 1) <= k {
                old_lambda = lambda;
                prev_delta = delta;
                b_shift = 1;
            } else {
                b_shift += 1;
            }
            lambda = next_lambda;
        }
    }

    let err_count = lambda.len() - 1;
    if err_count * 2 > ec_cw || err_count == 0 {
        return Err(());
    }

    // Chien search for roots X_j^{-1} = alpha^{i} -> position from right = (255 - i) % 255
    let mut err_positions = Vec::with_capacity(err_count);
    let mut inv_roots = Vec::with_capacity(err_count);
    for i in 0..n {
        // Test alpha^{-(n-1-i)}? Standard convention: byte at index `pos` has locator X = alpha^{n-1-pos}.
        // Root of Lambda(x) is x = X^{-1} = alpha^{-(n-1-pos)} = alpha^{(255 - (n-1-pos) % 255) % 255}.
        let power = n - 1 - i;
        let x_inv = GF.pow(2, (255 - (power % 255)) % 255);
        // Evaluate Lambda(x_inv) where lambda[0] is constant term
        let mut eval = 0_u8;
        let mut x_pow = 1_u8;
        for &coef in &lambda {
            eval ^= GF.mul(coef, x_pow);
            x_pow = GF.mul(x_pow, x_inv);
        }
        if eval == 0 {
            err_positions.push(i);
            inv_roots.push(x_inv);
        }
    }
    if err_positions.len() != err_count {
        return Err(());
    }

    // Forney error magnitude evaluator: Omega(x) = S(x) * Lambda(x) mod x^{ec_cw}
    let mut omega = vec![0_u8; ec_cw];
    for i in 0..ec_cw {
        let mut acc = 0_u8;
        for j in 0..lambda.len().min(i + 1) {
            acc ^= GF.mul(lambda[j], syndromes[i - j]);
        }
        omega[i] = acc;
    }

    // Formal derivative Lambda'(x): odd indices j -> coef * x^{j-1}
    for (&pos, &x_inv) in err_positions.iter().zip(inv_roots.iter()) {
        let mut omega_val = 0_u8;
        let mut xp = 1_u8;
        for &c in &omega {
            omega_val ^= GF.mul(c, xp);
            xp = GF.mul(xp, x_inv);
        }

        let mut deriv_val = 0_u8;
        let mut xp_even = 1_u8;
        let x_sq = GF.mul(x_inv, x_inv);
        let mut j = 1_usize;
        while j < lambda.len() {
            deriv_val ^= GF.mul(lambda[j], xp_even);
            xp_even = GF.mul(xp_even, x_sq);
            j += 2;
        }
        if deriv_val == 0 {
            return Err(());
        }
        // Magnitude e_pos = X_pos * Omega(X^{-1}) / Lambda'(X^{-1}) = Omega(X^{-1}) / (X^{-1} * Lambda'(X^{-1})) for generator starting at alpha^0
        let mag = GF.div(omega_val, GF.mul(x_inv, deriv_val));
        block[pos] ^= mag;
    }

    // Verify all syndromes became zero
    for &x in GF.exp.iter().take(ec_cw) {
        if poly_eval(block, x) != 0 {
            return Err(());
        }
    }
    Ok(())
}

fn format_bch_decode(raw15: u16) -> Option<(EcLevel, u8)> {
    const FORMAT_MASK: u16 = 0x5412;
    let mut best: Option<(u32, EcLevel, u8)> = None;
    for data in 0_u16..32 {
        let mut code = data << 10;
        let gen_poly: u16 = 0b101_0011_0111;
        for bit in (10..=14).rev() {
            if (code & (1 << bit)) != 0 {
                code ^= gen_poly << (bit - 10);
            }
        }
        let valid15 = ((data << 10) | (code & 0x3ff)) ^ FORMAT_MASK;
        let dist = (raw15 ^ valid15).count_ones();
        if dist <= 3 && best.is_none_or(|(bd, _, _)| dist < bd) {
            let ec = EcLevel::from_bits(((data >> 3) & 0x03) as u8);
            let mask = (data & 0x07) as u8;
            best = Some((dist, ec, mask));
        }
    }
    best.map(|(_, ec, mask)| (ec, mask))
}

fn apply_mask(mask_id: u8, r: usize, c: usize, bit: bool) -> bool {
    let invert = match mask_id {
        0 => (r + c).is_multiple_of(2),
        1 => r.is_multiple_of(2),
        2 => c.is_multiple_of(3),
        3 => (r + c).is_multiple_of(3),
        4 => ((r / 2) + (c / 3)).is_multiple_of(2),
        5 => ((r * c) % 2 + (r * c) % 3) == 0,
        6 => (((r * c) % 2) + ((r * c) % 3)).is_multiple_of(2),
        _ => (((r + c) % 2) + ((r * c) % 3)).is_multiple_of(2),
    };
    bit ^ invert
}

fn build_function_mask(version: usize, size: usize) -> Vec<bool> {
    let mut f = vec![false; size * size];
    let mut mark_rect = |r0: usize, c0: usize, h: usize, w: usize| {
        for r in r0..(r0 + h).min(size) {
            for c in c0..(c0 + w).min(size) {
                f[r * size + c] = true;
            }
        }
    };
    // 3 finders + separators (8x8 at TL, 8x8 at TR, 8x8 at BL)
    mark_rect(0, 0, 9, 9); // includes format strip around TL
    mark_rect(0, size - 8, 9, 8); // TR + format
    mark_rect(size - 8, 0, 8, 9); // BL + format + dark module
    // Alignment patterns
    let coords = ALIGN_POS[version - 1];
    for &ar in coords {
        for &ac in coords {
            if (ac >= size - 9 || ac <= 8) && ar <= 8
                || (ar >= size - 9 && ac <= 8)
            {
                continue;
            }
            mark_rect(ar.saturating_sub(2), ac.saturating_sub(2), 5, 5);
        }
    }
    // Version information (`version >= 7`)
    if version >= 7 {
        mark_rect(0, size - 11, 6, 3);
        mark_rect(size - 11, 0, 3, 6);
    }
    // Timing patterns
    for i in 0..size {
        f[6 * size + i] = true;
        f[i * size + 6] = true;
    }
    f
}

struct BitReader<'a> {
    bytes: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_pos: 0 }
    }

    const fn remaining_bits(&self) -> usize {
        self.bytes.len().saturating_mul(8).saturating_sub(self.bit_pos)
    }

    fn read_bits(&mut self, n: usize) -> Option<u32> {
        if n > self.remaining_bits() || n > 32 {
            return None;
        }
        let mut val = 0_u32;
        for _ in 0..n {
            let byte = self.bytes[self.bit_pos / 8];
            let bit = (byte >> (7 - (self.bit_pos % 8))) & 1;
            val = (val << 1) | u32::from(bit);
            self.bit_pos += 1;
        }
        Some(val)
    }
}

fn char_count_bits(version: usize, mode: u32) -> usize {
    let idx = usize::from(version >= 10);
    match mode {
        1 => [10, 12][idx], // Numeric
        2 => [9, 11][idx],  // Alphanumeric
        4 => [8, 16][idx],  // Byte
        _ => 8,
    }
}

fn decode_qr_segments(data: &[u8], version: usize) -> Result<String, ()> {
    const ALNUM: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
    let mut br = BitReader::new(data);
    let mut out_bytes = Vec::new();

    while br.remaining_bits() >= 4 {
        let mode = br.read_bits(4).ok_or(())?;
        if mode == 0 {
            break;
        }
        match mode {
            7 => {
                // ECI mode indicator: consume assignment number
                let first = br.read_bits(8).ok_or(())?;
                if (first & 0x80) != 0 {
                    let extra = if (first & 0xc0) == 0x80 { 8 } else { 16 };
                    let _ = br.read_bits(extra).ok_or(())?;
                }
            }
            1 => {
                let n = br.read_bits(char_count_bits(version, 1)).ok_or(())? as usize;
                let mut rem = n;
                while rem >= 3 {
                    let v = br.read_bits(10).ok_or(())?;
                    out_bytes.extend_from_slice(format!("{v:03}").as_bytes());
                    rem -= 3;
                }
                if rem == 2 {
                    let v = br.read_bits(7).ok_or(())?;
                    out_bytes.extend_from_slice(format!("{v:02}").as_bytes());
                } else if rem == 1 {
                    let v = br.read_bits(4).ok_or(())?;
                    out_bytes.extend_from_slice(format!("{v:01}").as_bytes());
                }
            }
            2 => {
                let n = br.read_bits(char_count_bits(version, 2)).ok_or(())? as usize;
                let mut rem = n;
                while rem >= 2 {
                    let v = br.read_bits(11).ok_or(())? as usize;
                    out_bytes.push(*ALNUM.get(v / 45).ok_or(())?);
                    out_bytes.push(*ALNUM.get(v % 45).ok_or(())?);
                    rem -= 2;
                }
                if rem == 1 {
                    let v = br.read_bits(6).ok_or(())? as usize;
                    out_bytes.push(*ALNUM.get(v).ok_or(())?);
                }
            }
            4 => {
                let n = br.read_bits(char_count_bits(version, 4)).ok_or(())? as usize;
                for _ in 0..n {
                    let b = br.read_bits(8).ok_or(())? as u8;
                    out_bytes.push(b);
                }
            }
            _ => return Err(()),
        }
    }

    Ok(String::from_utf8(out_bytes)
        .unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
}

fn decode_module_matrix(modules: &[bool], size: usize) -> Result<String, ()> {
    if size < 21 || !(size - 17).is_multiple_of(4) {
        return Err(());
    }
    let version = (size - 17) / 4;
    if !(1..=15).contains(&version) {
        return Err(());
    }

    // Primary format info near TL finder
    let mut raw1 = 0_u16;
    for c in 0..=5 {
        raw1 = (raw1 << 1) | u16::from(modules[8 * size + c]);
    }
    raw1 = (raw1 << 1) | u16::from(modules[8 * size + 7]);
    raw1 = (raw1 << 1) | u16::from(modules[8 * size + 8]);
    raw1 = (raw1 << 1) | u16::from(modules[7 * size + 8]);
    for r in (0..=5).rev() {
        raw1 = (raw1 << 1) | u16::from(modules[r * size + 8]);
    }

    // Backup format info near BL + TR finders
    let mut raw2 = 0_u16;
    for r in (size - 7..size).rev() {
        raw2 = (raw2 << 1) | u16::from(modules[r * size + 8]);
    }
    for c in size - 8..size {
        raw2 = (raw2 << 1) | u16::from(modules[8 * size + c]);
    }

    let (ec_level, mask_id) = format_bch_decode(raw1)
        .or_else(|| format_bch_decode(raw2))
        .ok_or(())?;

    let (total_cw, specs) = VERSION_SPECS[version - 1];
    let spec = specs[ec_level.table_idx()];
    let func = build_function_mask(version, size);

    // Extract codewords in standard zigzag order
    let mut raw_cw = Vec::with_capacity(total_cw);
    let mut cur_byte = 0_u8;
    let mut cur_bits = 0_u8;
    let mut col = (size as isize) - 1;
    let mut dir_up = true;

    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let r = if dir_up { size - 1 - step } else { step };
            for dc in 0..=1_isize {
                let c = (col - dc) as usize;
                let idx = r * size + c;
                if func[idx] {
                    continue;
                }
                let bit = apply_mask(mask_id, r, c, modules[idx]);
                cur_byte = (cur_byte << 1) | u8::from(bit);
                cur_bits += 1;
                if cur_bits == 8 {
                    raw_cw.push(cur_byte);
                    cur_byte = 0;
                    cur_bits = 0;
                }
            }
        }
        dir_up = !dir_up;
        col -= 2;
    }

    if raw_cw.len() < total_cw {
        return Err(());
    }
    raw_cw.truncate(total_cw);

    // De-interleave blocks per ISO/IEC 18004
    let num_blocks = spec.g1_blocks + spec.g2_blocks;
    let mut data_blocks: Vec<Vec<u8>> = Vec::with_capacity(num_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(num_blocks);
    for _ in 0..spec.g1_blocks {
        data_blocks.push(Vec::with_capacity(spec.g1_data));
        ec_blocks.push(Vec::with_capacity(spec.ec_cw));
    }
    for _ in 0..spec.g2_blocks {
        data_blocks.push(Vec::with_capacity(spec.g2_data));
        ec_blocks.push(Vec::with_capacity(spec.ec_cw));
    }

    let mut pos = 0_usize;
    let max_data = spec.g1_data.max(spec.g2_data);
    for col_idx in 0..max_data {
        for (b_idx, block) in data_blocks.iter_mut().enumerate() {
            let cap = if b_idx < spec.g1_blocks {
                spec.g1_data
            } else {
                spec.g2_data
            };
            if col_idx < cap {
                block.push(*raw_cw.get(pos).ok_or(())?);
                pos += 1;
            }
        }
    }
    for _ in 0..spec.ec_cw {
        for ec in &mut ec_blocks {
            ec.push(*raw_cw.get(pos).ok_or(())?);
            pos += 1;
        }
    }

    let mut decoded_stream = Vec::with_capacity(total_cw);
    for (db, eb) in data_blocks.into_iter().zip(ec_blocks) {
        let data_len = db.len();
        let mut full = db;
        full.extend_from_slice(&eb);
        rs_correct_block(&mut full, spec.ec_cw)?;
        decoded_stream.extend_from_slice(&full[..data_len]);
    }

    decode_qr_segments(&decoded_stream, version)
}

#[derive(Debug, Clone, Copy)]
struct FinderCandidate {
    cx: f64,
    cy: f64,
    mod_size: f64,
}

fn otsu_threshold(luma: &[u8]) -> u8 {
    let mut hist = [0_u64; 256];
    for &p in luma {
        hist[usize::from(p)] += 1;
    }
    let total = luma.len() as f64;
    if total <= 0.0 {
        return 128;
    }
    let mut sum_all = 0.0_f64;
    for (i, &c) in hist.iter().enumerate() {
        sum_all += (i as f64) * (c as f64);
    }
    let mut sum_b = 0.0_f64;
    let mut w_b = 0.0_f64;
    let mut max_var = -1.0_f64;
    let mut thresh = 128_u8;
    for (t, &c) in hist.iter().enumerate() {
        w_b += c as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += (t as f64) * (c as f64);
        let m_b = sum_b / w_b;
        let m_f = (sum_all - sum_b) / w_f;
        let var = w_b * w_f * (m_b - m_f) * (m_b - m_f);
        if var > max_var {
            max_var = var;
            #[allow(clippy::cast_possible_truncation)]
            {
                thresh = t as u8;
            }
        }
    }
    thresh
}

fn ratios_match_finder(counts: &[u32; 5]) -> Option<f64> {
    let sum: u32 = counts.iter().sum();
    if sum < 7 {
        return None;
    }
    let mod_s = f64::from(sum) / 7.0;
    let max_var = mod_s * 0.6;
    let targets = [1.0, 1.0, 3.0, 1.0, 1.0];
    for (&c, target) in counts.iter().zip(targets.iter()) {
        if (f64::from(c) - target * mod_s).abs() > max_var * target.max(1.0) {
            return None;
        }
    }
    Some(mod_s)
}

fn check_vertical_finder(bin: &[bool], w: usize, h: usize, cx: usize, y0: usize) -> Option<(f64, f64)> {
    let mut counts = [0_u32; 5];
    let mut r = y0 as isize;
    while r >= 0 && bin[(r as usize) * w + cx] {
        counts[2] += 1;
        r -= 1;
    }
    if counts[2] == 0 || r < 0 {
        return None;
    }
    while r >= 0 && !bin[(r as usize) * w + cx] {
        counts[1] += 1;
        r -= 1;
    }
    if counts[1] == 0 || r < 0 {
        return None;
    }
    while r >= 0 && bin[(r as usize) * w + cx] {
        counts[0] += 1;
        r -= 1;
    }
    if counts[0] == 0 {
        return None;
    }

    let top_end = (r + 1) as f64;
    let mut r2 = y0 + 1;
    while r2 < h && bin[r2 * w + cx] {
        counts[2] += 1;
        r2 += 1;
    }
    if r2 >= h {
        return None;
    }
    while r2 < h && !bin[r2 * w + cx] {
        counts[3] += 1;
        r2 += 1;
    }
    if r2 >= h || counts[3] == 0 {
        return None;
    }
    while r2 < h && bin[r2 * w + cx] {
        counts[4] += 1;
        r2 += 1;
    }
    if counts[4] == 0 {
        return None;
    }

    let ms = ratios_match_finder(&counts)?;
    let sum: u32 = counts.iter().sum();
    let cy = top_end + f64::from(sum) * 0.5;
    Some((cy, ms))
}

fn adaptive_threshold_luma(luma: &[u8], w: usize, h: usize) -> Vec<bool> {
    let stride = w + 1;
    let mut integral = vec![0_u64; stride * (h + 1)];
    for y in 0..h {
        let mut row_sum = 0_u64;
        for x in 0..w {
            row_sum += u64::from(luma[y * w + x]);
            integral[(y + 1) * stride + (x + 1)] = integral[y * stride + (x + 1)] + row_sum;
        }
    }
    let radius = (w.min(h) / 16).clamp(8, 36);
    let mut bin = vec![false; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius).min(h - 1);
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(w - 1);
            let count = ((x1 - x0 + 1) * (y1 - y0 + 1)) as u64;
            let sum = integral[(y1 + 1) * stride + (x1 + 1)] + integral[y0 * stride + x0]
                - integral[(y1 + 1) * stride + x0]
                - integral[y0 * stride + (x1 + 1)];
            bin[y * w + x] = u64::from(luma[y * w + x]) * count * 100 < sum * 88;
        }
    }
    bin
}

fn detect_finders(
    bin: &[bool],
    w: usize,
    h: usize,
    step_override: Option<usize>,
) -> Vec<FinderCandidate> {
    let mut clusters: Vec<(f64, f64, f64, usize)> = Vec::new();
    let step_y = step_override.unwrap_or_else(|| if h <= 600 { 1 } else { (h / 480).max(1) });

    let mut y = 0_usize;
    while y < h {
        let row = &bin[y * w..(y + 1) * w];
        let mut counts = [0_u32; 5];
        let mut state = 0_usize;
        for (x, &is_dark) in row.iter().enumerate() {
            if is_dark {
                if !state.is_multiple_of(2) {
                    state += 1;
                }
                counts[state] += 1;
            } else if !state.is_multiple_of(2) {
                counts[state] += 1;
            } else if state == 0 && counts[0] == 0 {
                // Skip leading quiet-zone / white pixels before dark module #0
            } else if state == 4 {
                if let Some(h_ms) = ratios_match_finder(&counts) {
                    let sum: u32 = counts.iter().sum();
                    let cx = (x as f64) - f64::from(sum) * 0.5;
                    let cx_u = cx.round().clamp(0.0, (w - 1) as f64) as usize;
                    if let Some((cy, v_ms)) = check_vertical_finder(bin, w, h, cx_u, y)
                        && (h_ms - v_ms).abs() <= h_ms.max(v_ms) * 0.45
                    {
                        let ms = f64::midpoint(h_ms, v_ms);
                        let mut merged = false;
                        for c in &mut clusters {
                            let avg_x = c.0 / (c.3 as f64);
                            let avg_y = c.1 / (c.3 as f64);
                            if (avg_x - cx).abs() < ms * 2.5 && (avg_y - cy).abs() < ms * 2.5 {
                                c.0 += cx;
                                c.1 += cy;
                                c.2 += ms;
                                c.3 += 1;
                                merged = true;
                                break;
                            }
                        }
                        if !merged {
                            clusters.push((cx, cy, ms, 1));
                        }
                    }
                }
                counts = [counts[2], counts[3], counts[4], 1, 0];
                state = 3;
            } else {
                state += 1;
                counts[state] += 1;
            }
        }
        if state == 4
            && let Some(h_ms) = ratios_match_finder(&counts)
        {
            let sum: u32 = counts.iter().sum();
            let cx = (w as f64) - f64::from(sum) * 0.5;
            let cx_u = cx.round().clamp(0.0, (w - 1) as f64) as usize;
            if let Some((cy, v_ms)) = check_vertical_finder(bin, w, h, cx_u, y)
                && (h_ms - v_ms).abs() <= h_ms.max(v_ms) * 0.45
            {
                let ms = f64::midpoint(h_ms, v_ms);
                let mut merged = false;
                for c in &mut clusters {
                    let avg_x = c.0 / (c.3 as f64);
                    let avg_y = c.1 / (c.3 as f64);
                    if (avg_x - cx).abs() < ms * 2.5 && (avg_y - cy).abs() < ms * 2.5 {
                        c.0 += cx;
                        c.1 += cy;
                        c.2 += ms;
                        c.3 += 1;
                        merged = true;
                        break;
                    }
                }
                if !merged {
                    clusters.push((cx, cy, ms, 1));
                }
            }
        }
        y += step_y;
    }

    clusters.retain(|c| c.3 >= 2);
    clusters.sort_by_key(|c| std::cmp::Reverse(c.3));
    clusters
        .into_iter()
        .map(|(sx, sy, sm, cnt)| FinderCandidate {
            cx: sx / (cnt as f64),
            cy: sy / (cnt as f64),
            mod_size: sm / (cnt as f64),
        })
        .collect()
}

fn dist2(a: FinderCandidate, b: FinderCandidate) -> f64 {
    let dx = a.cx - b.cx;
    let dy = a.cy - b.cy;
    dx * dx + dy * dy
}

#[allow(clippy::many_single_char_names)]
fn solve_homography_4pt(src: [(f64, f64); 4], dst: [(f64, f64); 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0_f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = src[i];
        let (u, v) = dst[i];
        let r0 = i * 2;
        let r1 = r0 + 1;
        a[r0] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[r1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for col in 0..8 {
        let mut piv = col;
        let mut best = a[col][col].abs();
        for (row, r_arr) in a.iter().enumerate().skip(col + 1) {
            if r_arr[col].abs() > best {
                best = r_arr[col].abs();
                piv = row;
            }
        }
        if best < 1e-9 {
            return None;
        }
        a.swap(col, piv);
        let div = a[col][col];
        for item in a[col].iter_mut().skip(col) {
            *item /= div;
        }
        for row in 0..8 {
            if row == col {
                continue;
            }
            let factor = a[row][col];
            if factor.abs() > 1e-12 {
                for c in col..9 {
                    a[row][c] -= factor * a[col][c];
                }
            }
        }
    }
    Some([
        a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
    ])
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn locate_br_alignment_center(
    bin: &[bool],
    w: usize,
    h: usize,
    pred_x: f64,
    pred_y: f64,
    avg_ms: f64,
) -> Option<(f64, f64)> {
    let px0 = pred_x.round() as isize;
    let py0 = pred_y.round() as isize;
    let radius = (avg_ms * 5.0).clamp(6.0, 44.0).round() as isize;
    let r1 = avg_ms;
    let r2 = avg_ms * 2.0;
    let ring = [(1.0_f64, 0.0_f64), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];

    let sample_b = |fx: f64, fy: f64| -> Option<bool> {
        let ix = fx.round() as isize;
        let iy = fy.round() as isize;
        if ix < 0 || iy < 0 || (ix as usize) >= w || (iy as usize) >= h {
            None
        } else {
            Some(bin[(iy as usize) * w + (ix as usize)])
        }
    };

    let mut best_score = 0_u32;
    let mut sum_x = 0.0_f64;
    let mut sum_y = 0.0_f64;
    let mut best_cnt = 0_u32;

    for dy in -radius..=radius {
        let fy = (py0 + dy) as f64;
        for dx in -radius..=radius {
            let fx = (px0 + dx) as f64;
            if sample_b(fx, fy) != Some(true) {
                continue;
            }
            let mut score = 1_u32;
            for &(ux, uy) in &ring {
                if sample_b(fx + ux * r1, fy + uy * r1) == Some(false) {
                    score += 1;
                }
                if sample_b(fx + ux * r2, fy + uy * r2) == Some(true) {
                    score += 1;
                }
            }
            if score > best_score {
                best_score = score;
                sum_x = fx;
                sum_y = fy;
                best_cnt = 1;
            } else if score == best_score && score >= 14 {
                sum_x += fx;
                sum_y += fy;
                best_cnt += 1;
            }
        }
    }
    if best_score >= 14 && best_cnt > 0 {
        Some((sum_x / f64::from(best_cnt), sum_y / f64::from(best_cnt)))
    } else {
        None
    }
}

fn try_sample_and_decode(
    bin: &[bool],
    w: usize,
    h: usize,
    tl: FinderCandidate,
    tr: FinderCandidate,
    bl: FinderCandidate,
) -> Option<String> {
    let avg_ms = (tl.mod_size + tr.mod_size + bl.mod_size) / 3.0;
    if avg_ms < 1.2 {
        return None;
    }
    let span_mod = f64::midpoint(dist2(tl, tr).sqrt(), dist2(tl, bl).sqrt()) / avg_ms;
    let raw_size = (span_mod + 7.0).round() as isize;
    let best_ver = ((raw_size - 17 + 2) / 4).clamp(1, 15) as usize;

    for v in [best_ver, best_ver.saturating_sub(1).max(1), (best_ver + 1).min(15)] {
        let size = 4 * v + 17;
        let denom = (size - 7) as f64;
        #[allow(clippy::similar_names)]
        let (step_h_x, step_h_y, step_v_x, step_v_y) = (
            (tr.cx - tl.cx) / denom,
            (tr.cy - tl.cy) / denom,
            (bl.cx - tl.cx) / denom,
            (bl.cy - tl.cy) / denom,
        );

        // Try 4-point projective homography via bottom-right alignment pattern when v >= 2
        if v >= 2 {
            let align_shift = (size - 10) as f64;
            let pred_ax = tl.cx + align_shift * step_h_x + align_shift * step_v_x;
            let pred_ay = tl.cy + align_shift * step_h_y + align_shift * step_v_y;
            if let Some((ax, ay)) = locate_br_alignment_center(bin, w, h, pred_ax, pred_ay, avg_ms)
            {
                let m = (size as f64) - 6.5;
                let s_hi = (size as f64) - 3.5;
                if let Some(hm) = solve_homography_4pt(
                    [(3.5, 3.5), (s_hi, 3.5), (3.5, s_hi), (m, m)],
                    [(tl.cx, tl.cy), (tr.cx, tr.cy), (bl.cx, bl.cy), (ax, ay)],
                ) {
                    let mut modules = vec![false; size * size];
                    let mut oob = false;
                    for r in 0..size {
                        let sy = (r as f64) + 0.5;
                        for c in 0..size {
                            let sx = (c as f64) + 0.5;
                            let dz = hm[6] * sx + hm[7] * sy + hm[8];
                            if dz.abs() < 1e-9 {
                                oob = true;
                                break;
                            }
                            let px = ((hm[0] * sx + hm[1] * sy + hm[2]) / dz).floor() as isize;
                            let py = ((hm[3] * sx + hm[4] * sy + hm[5]) / dz).floor() as isize;
                            if px < 0 || py < 0 || (px as usize) >= w || (py as usize) >= h {
                                oob = true;
                                break;
                            }
                            modules[r * size + c] = bin[(py as usize) * w + (px as usize)];
                        }
                        if oob {
                            break;
                        }
                    }
                    if !oob && let Ok(decoded) = decode_module_matrix(&modules, size) {
                        return Some(decoded);
                    }
                }
            }
        }

        let origin_x = tl.cx - 3.5 * step_h_x - 3.5 * step_v_x;
        let origin_y = tl.cy - 3.5 * step_h_y - 3.5 * step_v_y;

        let mut modules = vec![false; size * size];
        let mut out_of_bounds = false;
        for r in 0..size {
            for c in 0..size {
                let px = (origin_x + ((c as f64) + 0.5) * step_h_x + ((r as f64) + 0.5) * step_v_x)
                    .floor() as isize;
                let py = (origin_y + ((c as f64) + 0.5) * step_h_y + ((r as f64) + 0.5) * step_v_y)
                    .floor() as isize;
                if px < 0 || py < 0 || (px as usize) >= w || (py as usize) >= h {
                    out_of_bounds = true;
                    break;
                }
                modules[r * size + c] = bin[(py as usize) * w + (px as usize)];
            }
            if out_of_bounds {
                break;
            }
        }
        if out_of_bounds {
            continue;
        }
        if let Ok(decoded) = decode_module_matrix(&modules, size) {
            return Some(decoded);
        }
    }
    None
}

fn try_decode_binary(bin: &[bool], w: usize, h: usize) -> Option<String> {
    let mut finders = detect_finders(bin, w, h, None);
    if finders.len() < 3 && h > 600 {
        finders = detect_finders(bin, w, h, Some(1));
    }
    if finders.len() < 3 {
        return None;
    }
    // Finders are sorted by cluster hit count DESC; keep up to 12 strongest candidates
    finders.truncate(12);

    for i in 0..finders.len() {
        for j in (i + 1)..finders.len() {
            for k in (j + 1)..finders.len() {
                let pts = [finders[i], finders[j], finders[k]];
                let d01 = dist2(pts[0], pts[1]);
                let d02 = dist2(pts[0], pts[2]);
                let d12 = dist2(pts[1], pts[2]);
                let (tl, a, b) = if d12 >= d01 && d12 >= d02 {
                    (pts[0], pts[1], pts[2])
                } else if d02 >= d01 && d02 >= d12 {
                    (pts[1], pts[0], pts[2])
                } else {
                    (pts[2], pts[0], pts[1])
                };
                let leg1 = dist2(tl, a).sqrt();
                let leg2 = dist2(tl, b).sqrt();
                if leg1 < 10.0 || leg2 < 10.0 || (leg1 / leg2 - 1.0).abs() > 0.35 {
                    continue;
                }
                // Cross product determines TR vs BL in screen coords (Y points down)
                let cross = (a.cx - tl.cx) * (b.cy - tl.cy) - (a.cy - tl.cy) * (b.cx - tl.cx);
                let (tr, bl) = if cross > 0.0 { (a, b) } else { (b, a) };
                if let Some(decoded) = try_sample_and_decode(bin, w, h, tl, tr, bl) {
                    return Some(decoded);
                }
            }
        }
    }
    None
}

/// Decodes a QR code (`Version 1..=15`) from an 8-bit grayscale image (`0 = black`, `255 = white`).
/// Tries global Otsu (normal & inverted) followed by integral-image adaptive thresholding (normal & inverted).
pub fn decode_qr_luma8(w: u32, h: u32, luma: &[u8]) -> PanomResult<String> {
    let w_u = w as usize;
    let h_u = h as usize;
    if w_u < 21 || h_u < 21 || luma.len() < w_u.saturating_mul(h_u) {
        return Err(PanomError::Config(
            "Görsel boyutu QR okuma için çok küçük".to_owned(),
        ));
    }
    let px = &luma[..w_u * h_u];
    let thresh = otsu_threshold(px);

    let bin_normal: Vec<bool> = px.iter().map(|&p| p <= thresh).collect();
    if let Some(text) = try_decode_binary(&bin_normal, w_u, h_u) {
        return Ok(text);
    }

    let bin_inverted: Vec<bool> = bin_normal.iter().map(|&b| !b).collect();
    if let Some(text) = try_decode_binary(&bin_inverted, w_u, h_u) {
        return Ok(text);
    }

    let bin_adapt = adaptive_threshold_luma(px, w_u, h_u);
    if let Some(text) = try_decode_binary(&bin_adapt, w_u, h_u) {
        return Ok(text);
    }

    let bin_adapt_inv: Vec<bool> = bin_adapt.iter().map(|&b| !b).collect();
    if let Some(text) = try_decode_binary(&bin_adapt_inv, w_u, h_u) {
        return Ok(text);
    }

    Err(PanomError::Config(
        "Görselde geçerli bir TOTP QR kodu algılanamadı".to_owned(),
    ))
}

#[cfg(test)]
pub(crate) fn encode_test_qr_luma8(text: &str, scale: usize) -> (u32, u32, Vec<u8>) {
    // Uses Version 1..=6 Byte mode EC Level M with mask 0
    let data_bytes = text.as_bytes();
    let version = VERSION_SPECS
        .iter()
        .position(|(_, specs)| {
            let s = specs[EcLevel::M.table_idx()];
            let cap = s.g1_blocks * s.g1_data + s.g2_blocks * s.g2_data;
            cap >= data_bytes.len() + 3
        })
        .map_or(10, |i| i + 1);
    let size = 4 * version + 17;
    let (total_cw, specs) = VERSION_SPECS[version - 1];
    let spec = specs[EcLevel::M.table_idx()];
    let total_data_cw = spec.g1_blocks * spec.g1_data + spec.g2_blocks * spec.g2_data;

    // Bitstream: Byte mode (0100), len (8 or 16 bits), payload, terminator, pad bytes
    let mut bits: Vec<bool> = Vec::new();
    let push_bits = |bits_vec: &mut Vec<bool>, val: usize, n: usize| {
        for b in (0..n).rev() {
            bits_vec.push(((val >> b) & 1) != 0);
        }
    };
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, data_bytes.len(), char_count_bits(version, 4));
    for &b in data_bytes {
        push_bits(&mut bits, usize::from(b), 8);
    }
    let term = (total_data_cw * 8).saturating_sub(bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut data_cw = Vec::with_capacity(total_data_cw);
    for chunk in bits.as_chunks::<8>().0 {
        let mut b = 0_u8;
        for (i, &bit) in chunk.iter().enumerate() {
            if bit {
                b |= 1 << (7 - i);
            }
        }
        data_cw.push(b);
    }
    let pad_cycle = [0xec_u8, 0x11_u8];
    let mut p_idx = 0_usize;
    while data_cw.len() < total_data_cw {
        data_cw.push(pad_cycle[p_idx % 2]);
        p_idx += 1;
    }

    // RS generator polynomial of degree spec.ec_cw (highest power first in vec)
    let mut rs_gen = vec![1_u8];
    for &alpha in GF.exp.iter().take(spec.ec_cw) {
        let term = [1_u8, alpha];
        let mut prod = vec![0_u8; rs_gen.len() + 1];
        for (a_i, &a) in rs_gen.iter().enumerate() {
            for (b_i, &b) in term.iter().enumerate() {
                prod[a_i + b_i] ^= GF.mul(a, b);
            }
        }
        rs_gen = prod;
    }

    let mut d_blocks: Vec<Vec<u8>> = Vec::new();
    let mut e_blocks: Vec<Vec<u8>> = Vec::new();
    let mut off = 0_usize;
    for b_idx in 0..(spec.g1_blocks + spec.g2_blocks) {
        let cap = if b_idx < spec.g1_blocks {
            spec.g1_data
        } else {
            spec.g2_data
        };
        let slice = data_cw[off..off + cap].to_vec();
        off += cap;
        let mut work = slice.clone();
        work.resize(cap + spec.ec_cw, 0);
        for i in 0..cap {
            let coef = work[i];
            if coef != 0 {
                let scaled = poly_scale(&rs_gen, coef);
                for (j, &sv) in scaled.iter().enumerate() {
                    work[i + j] ^= sv;
                }
            }
        }
        let ec = work[cap..].to_vec();
        d_blocks.push(slice);
        e_blocks.push(ec);
    }

    let mut interleaved = Vec::with_capacity(total_cw);
    let max_d = spec.g1_data.max(spec.g2_data);
    for col in 0..max_d {
        for db in &d_blocks {
            if let Some(&v) = db.get(col) {
                interleaved.push(v);
            }
        }
    }
    for col in 0..spec.ec_cw {
        for eb in &e_blocks {
            interleaved.push(eb[col]);
        }
    }

    // Build module grid
    let mut modules = vec![false; size * size];
    let func = build_function_mask(version, size);
    let draw_finder = |m: &mut [bool], r0: usize, c0: usize| {
        for dr in 0..7 {
            for dc in 0..7 {
                let dark = dr == 0 || dr == 6 || dc == 0 || dc == 6 || ((2..=4).contains(&dr) && (2..=4).contains(&dc));
                m[(r0 + dr) * size + (c0 + dc)] = dark;
            }
        }
    };
    draw_finder(&mut modules, 0, 0);
    draw_finder(&mut modules, 0, size - 7);
    draw_finder(&mut modules, size - 7, 0);
    for i in 8..size - 8 {
        let dark = i.is_multiple_of(2);
        modules[6 * size + i] = dark;
        modules[i * size + 6] = dark;
    }
    modules[(4 * version + 9) * size + 8] = true; // Dark module
    for &ar in ALIGN_POS[version - 1] {
        for &ac in ALIGN_POS[version - 1] {
            if (ac >= size - 9 || ac <= 8) && ar <= 8 || (ar >= size - 9 && ac <= 8) {
                continue;
            }
            for dr in -2_isize..=2 {
                for dc in -2_isize..=2 {
                    let dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
                    let rr = (ar as isize + dr) as usize;
                    let cc = (ac as isize + dc) as usize;
                    modules[rr * size + cc] = dark;
                }
            }
        }
    }

    // Format info for M (00) + mask 0 (000) -> BCH(0b00000) ^ 0x5412 = 0x5412
    let fmt = 0x5412_u16;
    let fmt_bit = |k: usize| ((fmt >> (14 - k)) & 1) != 0;
    for c in 0..=5 {
        modules[8 * size + c] = fmt_bit(c);
    }
    modules[8 * size + 7] = fmt_bit(6);
    modules[8 * size + 8] = fmt_bit(7);
    modules[7 * size + 8] = fmt_bit(8);
    for (idx, r) in (0..=5).rev().enumerate() {
        modules[r * size + 8] = fmt_bit(9 + idx);
    }
    for (idx, r) in (size - 7..size).rev().enumerate() {
        modules[r * size + 8] = fmt_bit(idx);
    }
    for (idx, c) in (size - 8..size).enumerate() {
        modules[8 * size + c] = fmt_bit(7 + idx);
    }

    if version >= 7 {
        let mut rem = (version as u32) << 12;
        let ver_poly = 0x1f25_u32;
        for shift in (0..6).rev() {
            if (rem & (1 << (12 + shift))) != 0 {
                rem ^= ver_poly << shift;
            }
        }
        let ver_info = ((version as u32) << 12) | rem;
        for i in 0..6 {
            for j in 0..3 {
                let dark = ((ver_info >> (i * 3 + j)) & 1) != 0;
                modules[i * size + (size - 11 + j)] = dark;
                modules[(size - 11 + j) * size + i] = dark;
            }
        }
    }

    // Place masked data bits in zigzag
    let mut bit_idx = 0_usize;
    let mut col = (size as isize) - 1;
    let mut dir_up = true;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let r = if dir_up { size - 1 - step } else { step };
            for dc in 0..=1_isize {
                let c = (col - dc) as usize;
                let idx = r * size + c;
                if func[idx] {
                    continue;
                }
                let raw_bit = if bit_idx / 8 < interleaved.len() {
                    ((interleaved[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) != 0
                } else {
                    false
                };
                modules[idx] = apply_mask(0, r, c, raw_bit);
                bit_idx += 1;
            }
        }
        dir_up = !dir_up;
        col -= 2;
    }

    // Render with 4-module white quiet zone
    let quiet = 4_usize;
    let img_mods = size + quiet * 2;
    let img_dim = img_mods * scale;
    let mut luma = vec![255_u8; img_dim * img_dim];
    for r in 0..size {
        for c in 0..size {
            if modules[r * size + c] {
                for py in 0..scale {
                    for px in 0..scale {
                        let y = (r + quiet) * scale + py;
                        let x = (c + quiet) * scale + px;
                        luma[y * img_dim + x] = 0;
                    }
                }
            }
        }
    }
    #[allow(clippy::cast_possible_truncation)]
    (img_dim as u32, img_dim as u32, luma)
}
