pub mod crypto_hmac;
pub mod qr;
pub mod uri;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clipboard_monitor::wic_codec::decode_image_bytes_to_luma8;
use crate::error::{PanomError, PanomResult};

#[allow(unused_imports)]
pub use self::crypto_hmac::{
    TotpAlgorithm, TotpLiveValues, decode_base32, encode_base32, generate_totp,
};
#[allow(unused_imports)]
pub use self::qr::decode_qr_luma8;
#[allow(unused_imports)]
pub use self::uri::{
    ParsedTotpAccount, parse_otpauth_migration_uri, parse_otpauth_uri, parse_totp_import_input,
};

pub const TOTP_CONFIG_FILENAME: &str = "totp_config.json";

fn default_true() -> bool {
    true
}

fn default_auto_wipe_secs() -> u32 {
    30
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpConfig {
    #[serde(default)]
    pub clock_skew_secs: i32,
    #[serde(default = "default_true")]
    pub prefer_next_code_under_3s: bool,
    #[serde(default = "default_auto_wipe_secs")]
    pub auto_wipe_secs: u32,
}

impl Default for TotpConfig {
    fn default() -> Self {
        Self {
            clock_skew_secs: 0,
            prefer_next_code_under_3s: true,
            auto_wipe_secs: 30,
        }
    }
}

impl TotpConfig {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.clock_skew_secs = self.clock_skew_secs.clamp(-120, 120);
        self.auto_wipe_secs = self.auto_wipe_secs.clamp(5, 120);
        self
    }

    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        if let Ok(parsed) = serde_json::from_str::<Self>(&raw) {
            return parsed.sanitized();
        }
        let corrupt = path.with_extension("corrupt.json");
        let _ = fs::rename(path, corrupt);
        Self::default()
    }

    pub fn save_atomic(&self, path: &Path) -> PanomResult<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| PanomError::Config(format!("2FA ayar dizini hatası: {e}")))?;
        }
        let payload = serde_json::to_string_pretty(&self.clone().sanitized())
            .map_err(|e| PanomError::Config(format!("2FA ayar serileştirme hatası: {e}")))?;
        let tmp = path.with_extension("tmp.json");
        fs::write(&tmp, payload)
            .map_err(|e| PanomError::Config(format!("2FA ayar yazma hatası: {e}")))?;
        fs::rename(&tmp, path)
            .map_err(|e| PanomError::Config(format!("2FA ayar kaydetme hatası: {e}")))?;
        Ok(())
    }
}

/// Decodes raw PNG/JPEG/BMP/GIF image bytes via Windows WIC -> Pure-Rust QR -> raw UTF-8 text.
pub fn decode_qr_from_image_bytes(bytes: &[u8]) -> PanomResult<String> {
    let (w, h, luma) = decode_image_bytes_to_luma8(bytes).map_err(PanomError::Window)?;
    decode_qr_luma8(w, h, &luma)
}

/// Converts captured BGRA pixels (`width * height * 4`) to BT.601 luma8 and decodes raw QR text.
pub fn decode_qr_from_bgra(width: u32, height: u32, bgra: &[u8]) -> PanomResult<String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| PanomError::Window("QR piksel boyutları geçersiz".to_owned()))?;
    if width == 0 || height == 0 || bgra.len() < expected {
        return Err(PanomError::Window(
            "Ekran görüntüsü piksel tamponu geçersiz".to_owned(),
        ));
    }
    let px_count = (width as usize).saturating_mul(height as usize);
    let mut luma = Vec::with_capacity(px_count);
    for px in bgra[..expected].as_chunks::<4>().0 {
        let b = u32::from(px[0]);
        let g = u32::from(px[1]);
        let r = u32::from(px[2]);
        let y = (299 * r + 587 * g + 114 * b) / 1000;
        luma.push(u8::try_from(y.min(255)).unwrap_or(255));
    }
    decode_qr_luma8(width, height, &luma)
}

/// Decodes raw PNG/JPEG/BMP/GIF image bytes via Windows WIC -> Pure-Rust QR -> `otpauth://` / `otpauth-migration://`.
pub fn decode_qr_totp_from_image_bytes(bytes: &[u8]) -> PanomResult<Vec<ParsedTotpAccount>> {
    let qr_text = decode_qr_from_image_bytes(bytes)?;
    parse_totp_import_input(&qr_text, None, None)
}

/// Converts captured BGRA pixels (`width * height * 4`) to BT.601 luma8 and decodes TOTP QR URIs.
pub fn decode_qr_totp_from_bgra(
    width: u32,
    height: u32,
    bgra: &[u8],
) -> PanomResult<Vec<ParsedTotpAccount>> {
    let qr_text = decode_qr_from_bgra(width, height, bgra)?;
    parse_totp_import_input(&qr_text, None, None)
}
