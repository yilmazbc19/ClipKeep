use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{PanomError, PanomResult};

pub const AES_KEY_BYTES: usize = 32;
pub const GCM_IV_BYTES: usize = 12;
pub const GCM_TAG_BYTES: usize = 16;

const URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[must_use]
pub fn encode_base64url(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    let mut i = 0_usize;
    while i < bytes.len() {
        let b0 = bytes[i];
        let has_b1 = i + 1 < bytes.len();
        let has_b2 = i + 2 < bytes.len();
        let b1 = if has_b1 { bytes[i + 1] } else { 0 };
        let b2 = if has_b2 { bytes[i + 2] } else { 0 };

        out.push(URL_ALPHABET[usize::from(b0 >> 2)] as char);
        out.push(URL_ALPHABET[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))] as char);
        if has_b1 {
            out.push(URL_ALPHABET[usize::from(((b1 & 0x0F) << 2) | (b2 >> 6))] as char);
        }
        if has_b2 {
            out.push(URL_ALPHABET[usize::from(b2 & 0x3F)] as char);
        }
        i += 3;
    }
    out
}

fn decode_b64_char(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'-' | b'+' => Some(62),
        b'_' | b'/' => Some(63),
        _ => None,
    }
}

#[must_use]
pub fn decode_base64url(input: &str) -> Option<Vec<u8>> {
    let clean = input.trim().trim_end_matches('=');
    if clean.is_empty() {
        return Some(Vec::new());
    }
    if clean.len() % 4 == 1 {
        return None;
    }
    let bytes = clean.as_bytes();
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut i = 0_usize;
    while i < bytes.len() {
        let c0 = decode_b64_char(bytes[i])?;
        let c1 = if i + 1 < bytes.len() {
            decode_b64_char(bytes[i + 1])?
        } else {
            return None;
        };
        let c2 = if i + 2 < bytes.len() {
            Some(decode_b64_char(bytes[i + 2])?)
        } else {
            None
        };
        let c3 = if i + 3 < bytes.len() {
            Some(decode_b64_char(bytes[i + 3])?)
        } else {
            None
        };

        out.push((c0 << 2) | (c1 >> 4));
        if let Some(v2) = c2 {
            out.push(((c1 & 0x0F) << 4) | (v2 >> 2));
            if let Some(v3) = c3 {
                out.push(((v2 & 0x03) << 6) | v3);
            }
        }
        i += 4;
    }
    Some(out)
}

pub fn decode_room_key_32(b64url: &str) -> PanomResult<Zeroizing<[u8; AES_KEY_BYTES]>> {
    let mut raw = decode_base64url(b64url)
        .ok_or_else(|| PanomError::Crypto("E2EE oda anahtarı geçersiz base64url".to_owned()))?;
    if raw.len() != AES_KEY_BYTES {
        raw.zeroize();
        return Err(PanomError::Crypto(
            "E2EE oda anahtarı tam 32 byte (256-bit) olmalıdır".to_owned(),
        ));
    }
    let mut key = Zeroizing::new([0_u8; AES_KEY_BYTES]);
    key.copy_from_slice(&raw);
    raw.zeroize();
    Ok(key)
}

pub fn generate_room_material() -> PanomResult<(String, Zeroizing<[u8; AES_KEY_BYTES]>, String)> {
    let mut sid = [0_u8; 16];
    let mut key = Zeroizing::new([0_u8; AES_KEY_BYTES]);
    getrandom::fill(&mut sid).map_err(|e| PanomError::Crypto(format!("CSPRNG hatası: {e}")))?;
    getrandom::fill(&mut *key).map_err(|e| PanomError::Crypto(format!("CSPRNG hatası: {e}")))?;
    let session_id = encode_base64url(&sid);
    let key_b64 = encode_base64url(&*key);
    sid.zeroize();
    Ok((session_id, key, key_b64))
}

#[cfg(target_os = "windows")]
mod bcrypt_gcm {
    use std::sync::OnceLock;
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_KEY_HANDLE,
        BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt, BCryptGenerateSymmetricKey,
        BCryptOpenAlgorithmProvider, BCryptSetProperty,
    };

    use super::{AES_KEY_BYTES, GCM_IV_BYTES, GCM_TAG_BYTES};
    use crate::error::{PanomError, PanomResult};

    const BCRYPT_AES_ALG_W: &[u16] = &[b'A' as u16, b'E' as u16, b'S' as u16, 0];
    const BCRYPT_CHAINING_MODE_W: &[u16] = &[
        b'C' as u16,
        b'h' as u16,
        b'a' as u16,
        b'i' as u16,
        b'n' as u16,
        b'i' as u16,
        b'n' as u16,
        b'g' as u16,
        b'M' as u16,
        b'o' as u16,
        b'd' as u16,
        b'e' as u16,
        0,
    ];
    const BCRYPT_CHAIN_MODE_GCM_W: &[u16] = &[
        b'C' as u16,
        b'h' as u16,
        b'a' as u16,
        b'i' as u16,
        b'n' as u16,
        b'i' as u16,
        b'n' as u16,
        b'g' as u16,
        b'M' as u16,
        b'o' as u16,
        b'd' as u16,
        b'e' as u16,
        b'G' as u16,
        b'C' as u16,
        b'M' as u16,
        0,
    ];

    static AES_GCM_ALG_CACHE: OnceLock<Result<usize, String>> = OnceLock::new();

    #[allow(unsafe_code)]
    fn cached_aes_gcm_alg() -> PanomResult<BCRYPT_ALG_HANDLE> {
        let res = AES_GCM_ALG_CACHE.get_or_init(|| {
            let mut alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
            let st = unsafe {
                BCryptOpenAlgorithmProvider(
                    &raw mut alg,
                    BCRYPT_AES_ALG_W.as_ptr(),
                    std::ptr::null(),
                    0,
                )
            };
            if st != 0 || alg.is_null() {
                return Err(format!("BCrypt AES sağlayıcısı açılamadı (0x{st:08X})"));
            }
            let mode_bytes_len =
                u32::try_from(std::mem::size_of_val(BCRYPT_CHAIN_MODE_GCM_W)).unwrap_or(32);
            let st_mode = unsafe {
                BCryptSetProperty(
                    alg.cast(),
                    BCRYPT_CHAINING_MODE_W.as_ptr(),
                    BCRYPT_CHAIN_MODE_GCM_W.as_ptr().cast::<u8>().cast_mut(),
                    mode_bytes_len,
                    0,
                )
            };
            if st_mode != 0 {
                return Err(format!("BCrypt GCM modu ayarlanamadı (0x{st_mode:08X})"));
            }
            Ok(alg as usize)
        });
        match res {
            Ok(raw) => Ok((*raw) as BCRYPT_ALG_HANDLE),
            Err(e) => Err(PanomError::Crypto(e.clone())),
        }
    }

    struct KeyGuard(BCRYPT_KEY_HANDLE);
    impl Drop for KeyGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = BCryptDestroyKey(self.0);
                }
            }
        }
    }

    #[allow(unsafe_code)]
    fn open_aes_gcm_key(key: &[u8; AES_KEY_BYTES]) -> PanomResult<KeyGuard> {
        let alg = cached_aes_gcm_alg()?;
        let mut hkey: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
        let st_key = unsafe {
            BCryptGenerateSymmetricKey(
                alg,
                &raw mut hkey,
                std::ptr::null_mut(),
                0,
                key.as_ptr().cast_mut(),
                u32::try_from(key.len()).unwrap_or(32),
                0,
            )
        };
        if st_key != 0 || hkey.is_null() {
            return Err(PanomError::Crypto(format!(
                "BCrypt simetrik anahtar oluşturulamadı (0x{st_key:08X})"
            )));
        }
        Ok(KeyGuard(hkey))
    }

    /// Standard NIST `AES-256-GCM` encryption returning `ciphertext || 16-byte tag`
    /// matching Android `AES/GCM/NoPadding` (`LanPortalE2eeCrypto`) and `WebCrypto` `AES-GCM` bit-for-bit.
    #[allow(unsafe_code)]
    pub fn encrypt(
        key: &[u8; AES_KEY_BYTES],
        iv: &[u8; GCM_IV_BYTES],
        aad: &[u8],
        plaintext: &[u8],
    ) -> PanomResult<Vec<u8>> {
        let hkey = open_aes_gcm_key(key)?;
        let mut tag = [0_u8; GCM_TAG_BYTES];
        let mut auth_info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: u32::try_from(std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>())
                .unwrap_or(0),
            dwInfoVersion: 1,
            pbNonce: iv.as_ptr().cast_mut(),
            cbNonce: u32::try_from(GCM_IV_BYTES).unwrap_or(12),
            pbAuthData: if aad.is_empty() {
                std::ptr::null_mut()
            } else {
                aad.as_ptr().cast_mut()
            },
            cbAuthData: u32::try_from(aad.len()).unwrap_or(0),
            pbTag: tag.as_mut_ptr(),
            cbTag: u32::try_from(GCM_TAG_BYTES).unwrap_or(16),
            pbMacContext: std::ptr::null_mut(),
            cbMacContext: 0,
            cbAAD: 0,
            cbData: 0,
            dwFlags: 0,
        };

        let mut cipher = vec![0_u8; plaintext.len()];
        let mut out_len = 0_u32;
        let pt_ptr = if plaintext.is_empty() {
            std::ptr::null_mut()
        } else {
            plaintext.as_ptr().cast_mut()
        };
        let ct_ptr = if cipher.is_empty() {
            std::ptr::null_mut()
        } else {
            cipher.as_mut_ptr()
        };
        let st = unsafe {
            BCryptEncrypt(
                hkey.0,
                pt_ptr,
                u32::try_from(plaintext.len()).unwrap_or(0),
                (&raw mut auth_info).cast(),
                std::ptr::null_mut(),
                0,
                ct_ptr,
                u32::try_from(cipher.len()).unwrap_or(0),
                &raw mut out_len,
                0,
            )
        };
        if st != 0 {
            return Err(PanomError::Crypto(format!(
                "BCrypt AES-256-GCM şifreleme hatası (0x{st:08X})"
            )));
        }
        cipher.truncate(usize::try_from(out_len).unwrap_or(cipher.len()));
        cipher.extend_from_slice(&tag);
        Ok(cipher)
    }

    #[allow(unsafe_code)]
    pub fn decrypt(
        key: &[u8; AES_KEY_BYTES],
        iv: &[u8; GCM_IV_BYTES],
        aad: &[u8],
        ciphertext_with_tag: &[u8],
    ) -> PanomResult<Vec<u8>> {
        if ciphertext_with_tag.len() < GCM_TAG_BYTES {
            return Err(PanomError::Crypto(
                "Şifreli çerçeve 16-byte GCM etiketinden kısa".to_owned(),
            ));
        }
        let split_at = ciphertext_with_tag.len() - GCM_TAG_BYTES;
        let (cipher_part, tag_part) = ciphertext_with_tag.split_at(split_at);
        let mut tag = [0_u8; GCM_TAG_BYTES];
        tag.copy_from_slice(tag_part);

        let hkey = open_aes_gcm_key(key)?;
        let mut auth_info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: u32::try_from(std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>())
                .unwrap_or(0),
            dwInfoVersion: 1,
            pbNonce: iv.as_ptr().cast_mut(),
            cbNonce: u32::try_from(GCM_IV_BYTES).unwrap_or(12),
            pbAuthData: if aad.is_empty() {
                std::ptr::null_mut()
            } else {
                aad.as_ptr().cast_mut()
            },
            cbAuthData: u32::try_from(aad.len()).unwrap_or(0),
            pbTag: tag.as_mut_ptr(),
            cbTag: u32::try_from(GCM_TAG_BYTES).unwrap_or(16),
            pbMacContext: std::ptr::null_mut(),
            cbMacContext: 0,
            cbAAD: 0,
            cbData: 0,
            dwFlags: 0,
        };

        let mut plain = vec![0_u8; cipher_part.len()];
        let mut out_len = 0_u32;
        let ct_ptr = if cipher_part.is_empty() {
            std::ptr::null_mut()
        } else {
            cipher_part.as_ptr().cast_mut()
        };
        let pt_ptr = if plain.is_empty() {
            std::ptr::null_mut()
        } else {
            plain.as_mut_ptr()
        };
        let st = unsafe {
            BCryptDecrypt(
                hkey.0,
                ct_ptr,
                u32::try_from(cipher_part.len()).unwrap_or(0),
                (&raw mut auth_info).cast(),
                std::ptr::null_mut(),
                0,
                pt_ptr,
                u32::try_from(plain.len()).unwrap_or(0),
                &raw mut out_len,
                0,
            )
        };
        if st != 0 {
            return Err(PanomError::Crypto(format!(
                "BCrypt AES-256-GCM doğrulama/çözme başarısız (0x{st:08X})"
            )));
        }
        plain.truncate(usize::try_from(out_len).unwrap_or(plain.len()));
        Ok(plain)
    }
}

#[cfg(not(target_os = "windows"))]
mod bcrypt_gcm {
    use super::{AES_KEY_BYTES, GCM_IV_BYTES};
    use crate::error::{PanomError, PanomResult};

    pub fn encrypt(
        _key: &[u8; AES_KEY_BYTES],
        _iv: &[u8; GCM_IV_BYTES],
        _aad: &[u8],
        _plaintext: &[u8],
    ) -> PanomResult<Vec<u8>> {
        Err(PanomError::Crypto(
            "Windows dışı ortamda BCrypt AES-256-GCM desteklenmez".to_owned(),
        ))
    }

    pub fn decrypt(
        _key: &[u8; AES_KEY_BYTES],
        _iv: &[u8; GCM_IV_BYTES],
        _aad: &[u8],
        _ciphertext_with_tag: &[u8],
    ) -> PanomResult<Vec<u8>> {
        Err(PanomError::Crypto(
            "Windows dışı ortamda BCrypt AES-256-GCM desteklenmez".to_owned(),
        ))
    }
}

pub fn encrypt_e2ee_payload(
    key: &[u8; AES_KEY_BYTES],
    session_id: &str,
    plaintext: &str,
) -> PanomResult<(String, String)> {
    let mut iv = [0_u8; GCM_IV_BYTES];
    getrandom::fill(&mut iv).map_err(|e| PanomError::Crypto(format!("IV CSPRNG hatası: {e}")))?;
    let cipher = bcrypt_gcm::encrypt(key, &iv, session_id.as_bytes(), plaintext.as_bytes())?;
    let iv_b64 = encode_base64url(&iv);
    let ct_b64 = encode_base64url(&cipher);
    iv.zeroize();
    Ok((iv_b64, ct_b64))
}

pub fn decrypt_e2ee_payload(
    key: &[u8; AES_KEY_BYTES],
    session_id: &str,
    iv_b64url: &str,
    ct_b64url: &str,
) -> PanomResult<Zeroizing<String>> {
    let iv_vec = decode_base64url(iv_b64url)
        .ok_or_else(|| PanomError::Crypto("E2EE IV base64url geçersiz".to_owned()))?;
    if iv_vec.len() != GCM_IV_BYTES {
        return Err(PanomError::Crypto(
            "E2EE IV tam 12 byte olmalıdır".to_owned(),
        ));
    }
    let mut iv = [0_u8; GCM_IV_BYTES];
    iv.copy_from_slice(&iv_vec);
    let cipher = decode_base64url(ct_b64url)
        .ok_or_else(|| PanomError::Crypto("E2EE şifreli metin base64url geçersiz".to_owned()))?;
    let mut raw_plain = Zeroizing::new(bcrypt_gcm::decrypt(
        key,
        &iv,
        session_id.as_bytes(),
        &cipher,
    )?);
    iv.zeroize();
    let s = std::str::from_utf8(&raw_plain)
        .map_err(|e| PanomError::Crypto(format!("E2EE UTF-8 çözümleme hatası: {e}")))?
        .to_owned();
    raw_plain.zeroize();
    Ok(Zeroizing::new(s))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedWireFrame {
    pub v: u8,
    pub iv: String,
    pub ct: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Debug)]
pub enum DecodedTunnelFrame {
    Pong,
    PeerStatus {
        hosts: usize,
        clients: usize,
        host_offline: bool,
    },
    Decrypted {
        from: Option<String>,
        payload_json: Zeroizing<String>,
    },
}

pub fn seal_tunnel_wire_frame(
    key: &[u8; AES_KEY_BYTES],
    session_id: &str,
    inner_json: &str,
    to_cid: Option<&str>,
) -> PanomResult<String> {
    let (iv, ct) = encrypt_e2ee_payload(key, session_id, inner_json)?;
    let frame = EncryptedWireFrame {
        v: 1,
        iv,
        ct,
        to: to_cid.map(ToOwned::to_owned),
        from: None,
    };
    serde_json::to_string(&frame)
        .map_err(|e| PanomError::Crypto(format!("Zarf serileştirme hatası: {e}")))
}

pub fn open_tunnel_wire_frame(
    key: &[u8; AES_KEY_BYTES],
    session_id: &str,
    raw_ws_text: &str,
) -> PanomResult<Option<DecodedTunnelFrame>> {
    let val: serde_json::Value = serde_json::from_str(raw_ws_text)
        .map_err(|e| PanomError::Crypto(format!("Geçersiz WS JSON çerçevesi: {e}")))?;
    if let Some(kind) = val.get("type").and_then(serde_json::Value::as_str) {
        if kind == "pong" {
            return Ok(Some(DecodedTunnelFrame::Pong));
        }
        if kind == "peer_status" {
            let hosts = usize::try_from(
                val.get("hosts")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            )
            .unwrap_or(0);
            let clients = usize::try_from(
                val.get("clients")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            )
            .unwrap_or(0);
            let host_offline = val
                .get("hostOffline")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            return Ok(Some(DecodedTunnelFrame::PeerStatus {
                hosts,
                clients,
                host_offline,
            }));
        }
        return Ok(None);
    }

    let frame: EncryptedWireFrame = serde_json::from_value(val)
        .map_err(|e| PanomError::Crypto(format!("Şifreli zarf şeması geçersiz: {e}")))?;
    if frame.v != 1 {
        return Err(PanomError::Crypto(format!(
            "Desteklenmeyen zarf sürümü: {}",
            frame.v
        )));
    }
    let payload_json = decrypt_e2ee_payload(key, session_id, &frame.iv, &frame.ct)?;
    Ok(Some(DecodedTunnelFrame::Decrypted {
        from: frame.from,
        payload_json,
    }))
}
