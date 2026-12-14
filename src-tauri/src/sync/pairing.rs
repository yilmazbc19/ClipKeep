use zeroize::Zeroizing;

use super::crypto::decode_room_key_32;
use crate::error::{PanomError, PanomResult};
use crate::storage::SyncTransportKind;

#[derive(Debug, Clone)]
pub struct ParsedPairingTarget {
    pub name: String,
    pub transport_kind: SyncTransportKind,
    pub endpoint_url: String,
    pub fallback_url: Option<String>,
    pub room_id: Option<String>,
    pub room_key_b64url: Option<Zeroizing<String>>,
    pub pin: Option<Zeroizing<String>>,
}

fn valid_room_id(id: &str) -> bool {
    let len = id.len();
    (12..=64).contains(&len)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn extract_query_param(query: &str, wanted: &str) -> Option<String> {
    for part in query.split('&') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        if k.eq_ignore_ascii_case(wanted) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return Some(url_decode_simple(trimmed));
            }
        }
    }
    None
}

fn url_decode_simple(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(val) = u8::from_str_radix(&raw[i + 1..i + 3], 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[allow(clippy::too_many_lines)]
pub fn parse_pairing_input(raw_input: &str) -> PanomResult<ParsedPairingTarget> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        return Err(PanomError::Config(
            "Eşleştirme bağlantısı veya QR verisi boş olamaz.".to_owned(),
        ));
    }

    if trimmed.starts_with('{') {
        let val: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|e| PanomError::Config(format!("Geçersiz eşleştirme JSON verisi: {e}")))?;
        let primary = val
            .get("url")
            .or_else(|| val.get("endpointUrl"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| PanomError::Config("JSON içinde 'url' alanı eksik".to_owned()))?;
        let mut parsed = parse_pairing_input(primary)?;
        if let Some(name) = val.get("name").and_then(serde_json::Value::as_str)
            && !name.trim().is_empty()
        {
            name.trim().clone_into(&mut parsed.name);
        }
        if let Some(pin) = val.get("pin").and_then(serde_json::Value::as_str)
            && !pin.trim().is_empty()
        {
            parsed.pin = Some(Zeroizing::new(pin.trim().to_owned()));
        }
        if let Some(rk) = val.get("roomKey").and_then(serde_json::Value::as_str)
            && !rk.trim().is_empty()
        {
            let _ = decode_room_key_32(rk.trim())?;
            parsed.room_key_b64url = Some(Zeroizing::new(rk.trim().to_owned()));
        }
        if let Some(fb) = val.get("fallbackUrl").and_then(serde_json::Value::as_str)
            && !fb.trim().is_empty()
        {
            parsed.fallback_url = Some(fb.trim().to_owned());
        }
        return Ok(parsed);
    }

    if let Some(rest) = trimmed.strip_prefix("panom-sync://") {
        let query = rest.split_once('?').map_or(rest, |(_, q)| q);
        let lan = extract_query_param(query, "lan");
        let cloud = extract_query_param(query, "cloud");
        let pin = extract_query_param(query, "pin").map(Zeroizing::new);
        let key = extract_query_param(query, "k");
        let name = extract_query_param(query, "name").unwrap_or_else(|| "Android Panom".to_owned());

        if let Some(lan_url) = lan {
            let mut base = parse_pairing_input(&lan_url)?;
            base.name = name;
            if pin.is_some() {
                base.pin = pin;
            }
            if let Some(cloud_url) = cloud {
                let cloud_target = parse_pairing_input(&cloud_url)?;
                base.fallback_url = Some(cloud_target.endpoint_url);
                base.room_id = cloud_target.room_id;
                if let Some(rk) = cloud_target.room_key_b64url {
                    base.room_key_b64url = Some(rk);
                }
            }
            if let Some(k) = key {
                let _ = decode_room_key_32(&k)?;
                base.room_key_b64url = Some(Zeroizing::new(k));
            }
            return Ok(base);
        }
        if let Some(cloud_url) = cloud {
            let mut base = parse_pairing_input(&cloud_url)?;
            base.name = name;
            if pin.is_some() {
                base.pin = pin;
            }
            if let Some(k) = key {
                let _ = decode_room_key_32(&k)?;
                base.room_key_b64url = Some(Zeroizing::new(k));
            }
            return Ok(base);
        }
    }

    let normalized = if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("ws://")
        || trimmed.starts_with("wss://")
    {
        trimmed.to_owned()
    } else if trimmed.contains(':') {
        format!("http://{trimmed}")
    } else {
        return Err(PanomError::Config(
            "Tanınmayan eşleştirme bağlantısı biçimi (http://IP:Port veya https://.../b/ODA#k=ANAHTAR)".to_owned(),
        ));
    };

    let (before_hash, fragment) = normalized
        .split_once('#')
        .map_or((normalized.as_str(), ""), |(a, b)| (a, b));
    let (base_path, query) = before_hash
        .split_once('?')
        .map_or((before_hash, ""), |(a, b)| (a, b));

    let key_from_hash = extract_query_param(fragment, "k");
    let pin_from_query = extract_query_param(query, "pin");

    // Check Cloudflare Bridge `/b/<roomId>` or `/ws/<roomId>`
    if let Some(idx) = base_path
        .find("/b/")
        .or_else(|| base_path.find("/ws/"))
    {
        let prefix_len = if base_path[idx..].starts_with("/ws/") {
            4
        } else {
            3
        };
        let room_raw = base_path[idx + prefix_len..].trim_end_matches('/');
        let room_seg = room_raw.split('/').next().unwrap_or("");
        if !valid_room_id(room_seg) {
            return Err(PanomError::Config(
                "Cloudflare Köprü oda kimliği (roomId) geçersiz (12–64 karakter olmalıdır).".to_owned(),
            ));
        }
        let Some(ref k_str) = key_from_hash else {
            return Err(PanomError::Config(
                "E2EE tünel bağlantısında `#k=<anahtar>` eksik.".to_owned(),
            ));
        };
        let _ = decode_room_key_32(k_str)?;
        let scheme_end = base_path.find("://").unwrap_or(0);
        let origin_end = base_path[scheme_end + 3..]
            .find('/')
            .map_or(base_path.len(), |pos| scheme_end + 3 + pos);
        let origin = &base_path[..origin_end];
        let clean_url = format!("{origin}/b/{room_seg}");
        return Ok(ParsedPairingTarget {
            name: "Panom Bulut Köprüsü".to_owned(),
            transport_kind: SyncTransportKind::CloudflareWs,
            endpoint_url: clean_url,
            fallback_url: None,
            room_id: Some(room_seg.to_owned()),
            room_key_b64url: Some(Zeroizing::new(k_str.clone())),
            pin: pin_from_query.map(Zeroizing::new),
        });
    }

    // Check LAN URL (`8765..=8774` -> `LocalHttpSync`, otherwise `LanPortal` `:8443` or custom LAN port)
    let is_mesh_port = super::winhttp::parse_url_parts(base_path)
        .is_ok_and(|p| (8765..=8774).contains(&p.port));
    let kind = if is_mesh_port {
        SyncTransportKind::LanMesh
    } else {
        SyncTransportKind::LanPortal
    };
    let clean_lan = base_path.trim_end_matches('/').to_owned();
    Ok(ParsedPairingTarget {
        name: if is_mesh_port {
            "Android Pano Eşleştirme (8765)".to_owned()
        } else {
            "Android Panom LAN Portal".to_owned()
        },
        transport_kind: kind,
        endpoint_url: clean_lan,
        fallback_url: None,
        room_id: None,
        room_key_b64url: None,
        pin: pin_from_query.map(Zeroizing::new),
    })
}

/// Scans an encoded PNG/JPEG/BMP/WebP byte buffer for a QR code and parses it as a Panom pairing target.
pub fn scan_pairing_qr_from_image_bytes(image_bytes: &[u8]) -> PanomResult<ParsedPairingTarget> {
    let (w, h, luma) = crate::clipboard_monitor::wic_codec::decode_image_bytes_to_luma8(image_bytes)
        .map_err(PanomError::Sync)?;
    let qr_text = crate::totp::decode_qr_luma8(w, h, &luma)?;
    parse_pairing_input(&qr_text)
}

#[cfg(target_os = "windows")]
pub fn read_clipboard_qr_image_or_text() -> PanomResult<ParsedPairingTarget> {
    use crate::clipboard_monitor::wic_codec::process_clipboard_image;
    use crate::clipboard_monitor::win32_listener::platform::capture_clipboard_payload_fast;
    use crate::clipboard_monitor::win32_listener::{CapturedClipboardPayload, FastCaptureOutcome};

    match capture_clipboard_payload_fast(0, true, false, 64 * 1024, 10 * 1024 * 1024, None, None) {
        FastCaptureOutcome::Captured(cap) => match cap.payload {
            CapturedClipboardPayload::Image {
                png_bytes,
                dib_bytes,
            } => {
                let img = if let Some(p) = png_bytes {
                    p
                } else if let Some(d) = dib_bytes {
                    process_clipboard_image(None, Some(&d), 10 * 1024 * 1024)?.png_bytes
                } else {
                    return Err(PanomError::Config(
                        "Panoda QR çözümlenecek görsel verisi bulunamadı.".to_owned(),
                    ));
                };
                scan_pairing_qr_from_image_bytes(&img)
            }
            CapturedClipboardPayload::Text { text } => parse_pairing_input(&text),
            CapturedClipboardPayload::Files { .. } => Err(PanomError::Config(
                "Panoda dosya listesi var; QR görseli veya bağlantı kopyalayın.".to_owned(),
            )),
        },
        _ => Err(PanomError::Config(
            "Panoda geçerli bir Panom QR görseli veya eşleştirme bağlantısı bulunamadı."
                .to_owned(),
        )),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn read_clipboard_qr_image_or_text() -> PanomResult<ParsedPairingTarget> {
    Err(PanomError::Config(
        "Yalnız Windows ortamında pano QR okuma desteklenir.".to_owned(),
    ))
}

// ---------- Zero-Crate ISO/IEC 18004 Byte-Mode QR Code Encoder (V1..V8, EC Level M/L) ----------

#[derive(Clone, Copy)]
struct QrVersionSpec {
    version: u8,
    size: usize,
    data_bytes_1: usize,
    ec_bytes_per_block: usize,
    blocks_1: usize,
    data_bytes_2: usize,
    blocks_2: usize,
    alignment_centers: &'static [usize],
}

// Byte-mode Version 1..15 tables with Level L capacity up to 520 UTF-8 bytes
const QR_SPECS_L: &[QrVersionSpec] = &[
    QrVersionSpec { version: 1, size: 21, data_bytes_1: 19, ec_bytes_per_block: 7, blocks_1: 1, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[] },
    QrVersionSpec { version: 2, size: 25, data_bytes_1: 34, ec_bytes_per_block: 10, blocks_1: 1, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 18] },
    QrVersionSpec { version: 3, size: 29, data_bytes_1: 55, ec_bytes_per_block: 15, blocks_1: 1, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 22] },
    QrVersionSpec { version: 4, size: 33, data_bytes_1: 80, ec_bytes_per_block: 20, blocks_1: 1, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 26] },
    QrVersionSpec { version: 5, size: 37, data_bytes_1: 108, ec_bytes_per_block: 26, blocks_1: 1, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 30] },
    QrVersionSpec { version: 6, size: 41, data_bytes_1: 68, ec_bytes_per_block: 18, blocks_1: 2, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 34] },
    QrVersionSpec { version: 7, size: 45, data_bytes_1: 78, ec_bytes_per_block: 20, blocks_1: 2, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 22, 38] },
    QrVersionSpec { version: 8, size: 49, data_bytes_1: 97, ec_bytes_per_block: 24, blocks_1: 2, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 24, 42] },
    QrVersionSpec { version: 9, size: 53, data_bytes_1: 116, ec_bytes_per_block: 30, blocks_1: 2, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 26, 46] },
    QrVersionSpec { version: 10, size: 57, data_bytes_1: 68, ec_bytes_per_block: 18, blocks_1: 2, data_bytes_2: 69, blocks_2: 2, alignment_centers: &[6, 28, 50] },
    QrVersionSpec { version: 11, size: 61, data_bytes_1: 81, ec_bytes_per_block: 20, blocks_1: 4, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 30, 54] },
    QrVersionSpec { version: 12, size: 65, data_bytes_1: 92, ec_bytes_per_block: 24, blocks_1: 2, data_bytes_2: 93, blocks_2: 2, alignment_centers: &[6, 32, 58] },
    QrVersionSpec { version: 13, size: 69, data_bytes_1: 107, ec_bytes_per_block: 26, blocks_1: 4, data_bytes_2: 0, blocks_2: 0, alignment_centers: &[6, 34, 62] },
    QrVersionSpec { version: 14, size: 73, data_bytes_1: 115, ec_bytes_per_block: 30, blocks_1: 3, data_bytes_2: 116, blocks_2: 1, alignment_centers: &[6, 26, 46, 66] },
    QrVersionSpec { version: 15, size: 77, data_bytes_1: 87, ec_bytes_per_block: 22, blocks_1: 5, data_bytes_2: 88, blocks_2: 1, alignment_centers: &[6, 26, 48, 70] },
];

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0_u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            r ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    r
}

fn rs_generator_poly(deg: usize) -> Vec<u8> {
    let mut g = vec![1_u8];
    let mut root = 1_u8;
    for _ in 0..deg {
        let mut next = vec![0_u8; g.len() + 1];
        for (i, &coef) in g.iter().enumerate() {
            next[i] ^= coef;
            next[i + 1] ^= gf_mul(coef, root);
        }
        g = next;
        root = gf_mul(root, 2);
    }
    g
}

fn rs_remainder(data: &[u8], ec_len: usize) -> Vec<u8> {
    let g = rs_generator_poly(ec_len);
    let mut rem = vec![0_u8; ec_len];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for (i, &gc) in g.iter().skip(1).enumerate() {
            rem[i] ^= gf_mul(gc, factor);
        }
    }
    rem
}

fn format_bits_l(mask: u8) -> u16 {
    // EC Level L = 0b01; data = (0b01 << 3) | mask
    let data = u16::from((0b01 << 3) | (mask & 7));
    let mut rem = data << 10;
    for bit in (10..=14).rev() {
        if ((rem >> bit) & 1) != 0 {
            rem ^= 0b101_0011_0111 << (bit - 10);
        }
    }
    ((data << 10) | rem) ^ 0b101_0100_0001_0010
}

fn version_bits(version: u8) -> u32 {
    let v = u32::from(version);
    let mut rem = v << 12;
    for bit in (12..=17).rev() {
        if ((rem >> bit) & 1) != 0 {
            rem ^= 0b1_1111_0010_0101 << (bit - 12);
        }
    }
    (v << 12) | rem
}

fn place_finder(grid: &mut [Vec<i8>], r0: isize, c0: isize) {
    let n = isize::try_from(grid.len()).unwrap_or(0);
    for dr in -1_isize..=7 {
        for dc in -1_isize..=7 {
            let r = r0 + dr;
            let c = c0 + dc;
            if r < 0 || c < 0 || r >= n || c >= n {
                continue;
            }
            let dark = (0..=6).contains(&dr)
                && (0..=6).contains(&dc)
                && (dr == 0
                    || dr == 6
                    || dc == 0
                    || dc == 6
                    || ((2..=4).contains(&dr) && (2..=4).contains(&dc)));
            grid[usize::try_from(r).unwrap_or(0)][usize::try_from(c).unwrap_or(0)] =
                if dark { 3 } else { 2 };
        }
    }
}

fn place_alignment(grid: &mut [Vec<i8>], cr: usize, cc: usize) {
    for dr in -2_isize..=2 {
        for dc in -2_isize..=2 {
            let r = usize::try_from(isize::try_from(cr).unwrap_or(0) + dr).unwrap_or(0);
            let c = usize::try_from(isize::try_from(cc).unwrap_or(0) + dc).unwrap_or(0);
            let dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
            grid[r][c] = if dark { 3 } else { 2 };
        }
    }
}

fn apply_format_and_version(grid: &mut [Vec<i8>], version: u8, mask: u8) {
    let sz = grid.len();
    let fmt = format_bits_l(mask);
    for i in 0..15 {
        let dark = ((fmt >> i) & 1) != 0;
        let val = if dark { 3 } else { 2 };
        // Vertical top-left + bottom-left
        if i < 6 {
            grid[i][8] = val;
        } else if i < 8 {
            grid[i + 1][8] = val;
        } else {
            grid[sz - 15 + i][8] = val;
        }
        // Horizontal top-left + top-right
        if i < 8 {
            grid[8][sz - 1 - i] = val;
        } else if i < 9 {
            grid[8][15 - i] = val;
        } else {
            grid[8][14 - i] = val;
        }
    }
    grid[sz - 8][8] = 3; // dark module

    if version >= 7 {
        let vb = version_bits(version);
        for i in 0..18 {
            let dark = ((vb >> i) & 1) != 0;
            let val = if dark { 3 } else { 2 };
            let r = i / 3;
            let c = sz - 11 + (i % 3);
            grid[r][c] = val;
            grid[c][r] = val;
        }
    }
}

fn qr_penalty(grid: &[Vec<i8>]) -> usize {
    let n = grid.len();
    let is_dark = |r: usize, c: usize| (grid[r][c] & 1) != 0;
    let mut penalty = 0_usize;

    for r in 0..n {
        let mut run = 1_usize;
        for c in 1..n {
            if is_dark(r, c) == is_dark(r, c - 1) {
                run += 1;
                if run == 5 {
                    penalty += 3;
                } else if run > 5 {
                    penalty += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for c in 0..n {
        let mut run = 1_usize;
        for r in 1..n {
            if is_dark(r, c) == is_dark(r - 1, c) {
                run += 1;
                if run == 5 {
                    penalty += 3;
                } else if run > 5 {
                    penalty += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for r in 0..n.saturating_sub(1) {
        for c in 0..n.saturating_sub(1) {
            let d = is_dark(r, c);
            if is_dark(r, c + 1) == d && is_dark(r + 1, c) == d && is_dark(r + 1, c + 1) == d {
                penalty += 3;
            }
        }
    }
    penalty
}

#[allow(clippy::too_many_lines)]
pub fn encode_qr_modules(payload: &str) -> PanomResult<Vec<Vec<bool>>> {
    let bytes = payload.as_bytes();
    let spec = QR_SPECS_L
        .iter()
        .find(|s| {
            let total_cap = s.data_bytes_1 * s.blocks_1 + s.data_bytes_2 * s.blocks_2;
            // Mode (4 bits) + len (8 bits V1..=9 or 16 bits V10..=15) + 4 bits terminator
            let overhead_bytes = if s.version >= 10 { 3 } else { 2 };
            bytes.len() + overhead_bytes <= total_cap
        })
        .ok_or_else(|| {
            PanomError::Config("QR kod verisi çok uzun (> 520 byte desteklenmiyor).".to_owned())
        })?;

    let total_data_bytes = spec.data_bytes_1 * spec.blocks_1 + spec.data_bytes_2 * spec.blocks_2;
    let mut bits: Vec<u8> = Vec::with_capacity(total_data_bytes * 8);
    // Byte mode = 0100
    for shift in (0..4).rev() {
        bits.push((0b0100 >> shift) & 1);
    }
    let count_bits = if spec.version >= 10 { 16 } else { 8 };
    let count_u16 = u16::try_from(bytes.len()).unwrap_or(0);
    for shift in (0..count_bits).rev() {
        bits.push(u8::try_from((count_u16 >> shift) & 1).unwrap_or(0));
    }
    for &b in bytes {
        for shift in (0..8).rev() {
            bits.push((b >> shift) & 1);
        }
    }
    let rem_cap = (total_data_bytes * 8).saturating_sub(bits.len());
    bits.resize(bits.len() + rem_cap.min(4), 0);
    while !bits.len().is_multiple_of(8) {
        bits.push(0);
    }
    let mut data_codewords = Vec::with_capacity(total_data_bytes);
    for chunk in bits.chunks(8) {
        let mut v = 0_u8;
        for &bit in chunk {
            v = (v << 1) | bit;
        }
        data_codewords.push(v);
    }
    let mut pad_toggle = false;
    while data_codewords.len() < total_data_bytes {
        data_codewords.push(if pad_toggle { 0x11 } else { 0xEC });
        pad_toggle = !pad_toggle;
    }

    let mut data_blocks: Vec<&[u8]> = Vec::new();
    let mut ec_blocks: Vec<Vec<u8>> = Vec::new();
    let mut off = 0_usize;
    for _ in 0..spec.blocks_1 {
        let slice = &data_codewords[off..off + spec.data_bytes_1];
        data_blocks.push(slice);
        ec_blocks.push(rs_remainder(slice, spec.ec_bytes_per_block));
        off += spec.data_bytes_1;
    }
    for _ in 0..spec.blocks_2 {
        let slice = &data_codewords[off..off + spec.data_bytes_2];
        data_blocks.push(slice);
        ec_blocks.push(rs_remainder(slice, spec.ec_bytes_per_block));
        off += spec.data_bytes_2;
    }

    let mut interleaved = Vec::with_capacity(
        total_data_bytes + (spec.blocks_1 + spec.blocks_2) * spec.ec_bytes_per_block,
    );
    let max_d = spec.data_bytes_1.max(spec.data_bytes_2);
    for i in 0..max_d {
        for blk in &data_blocks {
            if i < blk.len() {
                interleaved.push(blk[i]);
            }
        }
    }
    for i in 0..spec.ec_bytes_per_block {
        for ec in &ec_blocks {
            if i < ec.len() {
                interleaved.push(ec[i]);
            }
        }
    }

    // Build base function matrix: 0 = unplaced light, 2 = function light, 3 = function dark
    let n = spec.size;
    let mut base = vec![vec![0_i8; n]; n];
    place_finder(&mut base, 0, 0);
    place_finder(&mut base, 0, isize::try_from(n).unwrap_or(0) - 7);
    place_finder(&mut base, isize::try_from(n).unwrap_or(0) - 7, 0);

    for &cr in spec.alignment_centers {
        for &cc in spec.alignment_centers {
            if base[cr][cc] == 0 {
                place_alignment(&mut base, cr, cc);
            }
        }
    }
    for i in 8..n.saturating_sub(8) {
        let val = if i % 2 == 0 { 3 } else { 2 };
        if base[6][i] == 0 {
            base[6][i] = val;
        }
        if base[i][6] == 0 {
            base[i][6] = val;
        }
    }
    apply_format_and_version(&mut base, spec.version, 0);

    let mut best_grid = base.clone();
    let mut best_pen = usize::MAX;
    for mask in 0_u8..8 {
        let mut g = base.clone();
        apply_format_and_version(&mut g, spec.version, mask);
        let mut bit_idx = 0_usize;
        let total_bits = interleaved.len() * 8;
        let mut col = isize::try_from(n).unwrap_or(0) - 1;
        let mut going_up = true;
        while col > 0 {
            if col == 6 {
                col -= 1;
            }
            for step in 0..n {
                let r = if going_up { n - 1 - step } else { step };
                for dc in [0_isize, -1] {
                    let c = usize::try_from(col + dc).unwrap_or(0);
                    if g[r][c] >= 2 {
                        continue;
                    }
                    let raw_bit = if bit_idx < total_bits {
                        let cw = interleaved[bit_idx / 8];
                        ((cw >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    bit_idx += 1;
                    let mask_invert = match mask {
                        0 => (r + c).is_multiple_of(2),
                        1 => r.is_multiple_of(2),
                        2 => c.is_multiple_of(3),
                        3 => (r + c).is_multiple_of(3),
                        4 => ((r / 2) + (c / 3)).is_multiple_of(2),
                        5 => ((r * c) % 2 + (r * c) % 3) == 0,
                        6 => (((r * c) % 2 + (r * c) % 3) % 2) == 0,
                        _ => ((((r + c) % 2) + ((r * c) % 3)) % 2) == 0,
                    };
                    let dark = raw_bit ^ mask_invert;
                    g[r][c] = i8::from(dark);
                }
            }
            col -= 2;
            going_up = !going_up;
        }
        let pen = qr_penalty(&g);
        if pen < best_pen {
            best_pen = pen;
            best_grid = g;
        }
    }

    Ok(best_grid
        .into_iter()
        .map(|row| row.into_iter().map(|v| (v & 1) != 0).collect())
        .collect())
}

pub fn generate_qr_svg(payload: &str) -> PanomResult<String> {
    let mods = encode_qr_modules(payload)?;
    let n = mods.len();
    let total = n + 4;
    let mut path_data = String::new();
    for (r, row) in mods.iter().enumerate() {
        for (c, &dark) in row.iter().enumerate() {
            if dark {
                use std::fmt::Write as _;
                let _ = write!(path_data, "M{},{}h1v1h-1z", c + 2, r + 2);
            }
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"220\" height=\"220\" viewBox=\"0 0 {total} {total}\" shape-rendering=\"crispEdges\"><rect width=\"{total}\" height=\"{total}\" fill=\"#ffffff\"/><path d=\"{path_data}\" fill=\"#000000\"/></svg>"
    ))
}
