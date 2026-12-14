use aes_gcm_siv::aead::AeadInOut;
use aes_gcm_siv::{Aes256GcmSiv, Key, KeyInit, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{PanomError, PanomResult};

pub const ENVELOPE_VERSION: u8 = 0x01;
pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;
pub const SALT_LEN: usize = 32;
pub const DEFAULT_ARGON2_M_KIB: u32 = 65_536;
pub const DEFAULT_ARGON2_T_COST: u32 = 3;
pub const DEFAULT_ARGON2_P_COST: u32 = 4;

const DPAPI_ENTROPY: &[u8] = b"panom-windows-v1-dpapi-entropy-2026";
const DEDUP_CONTEXT: &str = "panom-v1-dedup-key";

/// 256-bit key material pinned into physical RAM via Win32 `VirtualLock` where permitted
/// and deterministically zeroized before `VirtualUnlock` on `Drop`.
pub struct PinnedKey {
    bytes: Box<[u8; KEY_LEN]>,
    ram_locked: bool,
}

impl PinnedKey {
    /// Wraps raw key bytes into a `VirtualLock`-pinned heap box and zeroizes the caller's stack buffer.
    #[must_use]
    pub fn from_bytes(raw: &mut [u8; KEY_LEN]) -> Self {
        let mut bytes = Box::new(*raw);
        raw.zeroize();
        let ram_locked = lock_pages(bytes.as_mut_ptr(), KEY_LEN);
        Self { bytes, ram_locked }
    }

    pub fn generate() -> PanomResult<Self> {
        let mut raw = random_bytes::<KEY_LEN>()?;
        Ok(Self::from_bytes(&mut raw))
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.bytes
    }

    #[must_use]
    pub const fn is_ram_locked(&self) -> bool {
        self.ram_locked
    }
}

impl Clone for PinnedKey {
    fn clone(&self) -> Self {
        let mut copy = *self.bytes;
        Self::from_bytes(&mut copy)
    }
}

impl Drop for PinnedKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
        if self.ram_locked {
            unlock_pages(self.bytes.as_mut_ptr(), KEY_LEN);
        }
    }
}

#[cfg(target_os = "windows")]
fn lock_pages(ptr: *mut u8, len: usize) -> bool {
    use windows_sys::Win32::System::Memory::VirtualLock;
    #[allow(unsafe_code)]
    unsafe {
        VirtualLock(ptr.cast(), len) != 0
    }
}

#[cfg(target_os = "windows")]
fn unlock_pages(ptr: *mut u8, len: usize) {
    use windows_sys::Win32::System::Memory::VirtualUnlock;
    #[allow(unsafe_code)]
    unsafe {
        let _ = VirtualUnlock(ptr.cast(), len);
    }
}

#[cfg(not(target_os = "windows"))]
const fn lock_pages(_ptr: *mut u8, _len: usize) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
const fn unlock_pages(_ptr: *mut u8, _len: usize) {}

pub fn random_bytes<const N: usize>() -> PanomResult<[u8; N]> {
    let mut out = [0_u8; N];
    getrandom::fill(&mut out).map_err(|e| PanomError::Crypto(format!("CSPRNG hatası: {e}")))?;
    Ok(out)
}

/// Encrypts `plaintext` with `AES-256-GCM-SIV` (`RFC 8452`), returning `(nonce_12B, [version_0x01 || ct || tag])`.
pub fn encrypt_field(
    key: &PinnedKey,
    aad: &str,
    plaintext: &[u8],
) -> PanomResult<(Vec<u8>, Vec<u8>)> {
    let nonce_raw = random_bytes::<NONCE_LEN>()?;
    let key_buf = Zeroizing::new(*key.as_bytes());
    let cipher = Aes256GcmSiv::new(&Key::<Aes256GcmSiv>::from(*key_buf));
    let nonce = Nonce::from(nonce_raw);

    let mut payload = Zeroizing::new(Vec::with_capacity(plaintext.len() + 16));
    payload.extend_from_slice(plaintext);
    cipher
        .encrypt_in_place(&nonce, aad.as_bytes(), &mut *payload)
        .map_err(|_| PanomError::Crypto("AES-256-GCM-SIV şifreleme hatası".to_owned()))?;

    let mut versioned = Vec::with_capacity(1 + payload.len());
    versioned.push(ENVELOPE_VERSION);
    versioned.extend_from_slice(&payload);

    Ok((nonce_raw.to_vec(), versioned))
}

/// Decrypts a versioned `AES-256-GCM-SIV` envelope into a `Zeroizing<Vec<u8>>`, strictly validating the `aad` binding.
pub fn decrypt_field(
    key: &PinnedKey,
    aad: &str,
    nonce_bytes: &[u8],
    ciphertext_versioned: &[u8],
) -> PanomResult<Zeroizing<Vec<u8>>> {
    if nonce_bytes.len() != NONCE_LEN {
        return Err(PanomError::Crypto("Geçersiz nonce uzunluğu".to_owned()));
    }
    if ciphertext_versioned.len() < 1 + 16 || ciphertext_versioned[0] != ENVELOPE_VERSION {
        return Err(PanomError::Crypto(
            "Desteklenmeyen veya bozuk şifreli zarf sürümü".to_owned(),
        ));
    }
    let key_buf = Zeroizing::new(*key.as_bytes());
    let cipher = Aes256GcmSiv::new(&Key::<Aes256GcmSiv>::from(*key_buf));
    let nonce = Nonce::try_from(nonce_bytes)
        .map_err(|_| PanomError::Crypto("Geçersiz nonce uzunluğu".to_owned()))?;
    let mut buf = Zeroizing::new(ciphertext_versioned[1..].to_vec());
    cipher
        .decrypt_in_place(&nonce, aad.as_bytes(), &mut *buf)
        .map_err(|_| {
            PanomError::Crypto("AEAD doğrulama etiketi (AAD/anahtar) geçersiz".to_owned())
        })?;
    Ok(buf)
}

/// Computes keyed `BLAKE3` deduplication digest with domain separation over `content_type` + `data`
/// so offline dictionaries cannot invert short OTP/TCKN hashes.
#[must_use]
pub fn keyed_dedup_hash(local_dek: &PinnedKey, content_type: &str, data: &[u8]) -> [u8; 32] {
    let mut dedup_key = Zeroizing::new(blake3::derive_key(DEDUP_CONTEXT, local_dek.as_bytes()));
    let mut hasher = blake3::Hasher::new_keyed(&dedup_key);
    hasher.update(content_type.as_bytes());
    hasher.update(&[0_u8]);
    hasher.update(data);
    let digest = *hasher.finalize().as_bytes();
    dedup_key.zeroize();
    digest
}

/// Derives a 256-bit `KEK` from user password + salt via `Argon2id` using explicit versioned parameters.
pub fn derive_kek_argon2id_with_params(
    password: &[u8],
    salt: &[u8],
    m_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> PanomResult<PinnedKey> {
    if password.is_empty() {
        return Err(PanomError::Crypto("Ana parola boş olamaz".to_owned()));
    }
    if salt.len() < 16 {
        return Err(PanomError::Crypto(
            "Salt en az 16 bayt olmalıdır".to_owned(),
        ));
    }
    let params = Params::new(m_kib, t_cost, p_cost, Some(KEY_LEN))
        .map_err(|e| PanomError::Crypto(format!("Argon2id parametre hatası: {e}")))?;
    let hasher = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut raw = [0_u8; KEY_LEN];
    hasher
        .hash_password_into(password, salt, &mut raw)
        .map_err(|e| PanomError::Crypto(format!("Argon2id türetme hatası: {e}")))?;
    Ok(PinnedKey::from_bytes(&mut raw))
}

/// Derives a 256-bit `KEK` via OWASP `Argon2id` defaults (`m=64MiB, t=3, p=4`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn derive_kek_argon2id(password: &[u8], salt: &[u8]) -> PanomResult<PinnedKey> {
    derive_kek_argon2id_with_params(
        password,
        salt,
        DEFAULT_ARGON2_M_KIB,
        DEFAULT_ARGON2_T_COST,
        DEFAULT_ARGON2_P_COST,
    )
}

/// Generates a 256-bit recovery key and returns `(PinnedKey, Zeroizing<String>)`.
pub fn generate_recovery_key() -> PanomResult<(PinnedKey, Zeroizing<String>)> {
    let mut raw = random_bytes::<KEY_LEN>()?;
    let mut formatted = Zeroizing::new(String::with_capacity(64 + 7));
    for (idx, chunk) in raw.chunks(4).enumerate() {
        if idx > 0 {
            formatted.push('-');
        }
        for b in chunk {
            use std::fmt::Write;
            let _ = write!(formatted, "{b:02X}");
        }
    }
    let key = PinnedKey::from_bytes(&mut raw);
    Ok((key, formatted))
}

/// Parses a formatted recovery key (`8x8 hex`, ignoring dashes and whitespace) into a 256-bit `PinnedKey`.
pub fn parse_recovery_key(input: &str) -> PanomResult<PinnedKey> {
    let cleaned = Zeroizing::new(
        input
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect::<String>(),
    );
    if cleaned.len() != KEY_LEN * 2 {
        return Err(PanomError::Crypto(
            "Kurtarma anahtarı 64 hex karakter (256-bit) olmalıdır".to_owned(),
        ));
    }
    let mut raw = [0_u8; KEY_LEN];
    for (i, slot) in raw.iter_mut().enumerate() {
        let pair = &cleaned[i * 2..i * 2 + 2];
        if let Ok(val) = u8::from_str_radix(pair, 16) {
            *slot = val;
        } else {
            raw.zeroize();
            return Err(PanomError::Crypto(
                "Kurtarma anahtarı geçersiz hex içeriyor".to_owned(),
            ));
        }
    }
    Ok(PinnedKey::from_bytes(&mut raw))
}

#[cfg(target_os = "windows")]
pub fn dpapi_protect(plain: &[u8]) -> PanomResult<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    if plain.len() > u32::MAX as usize {
        return Err(PanomError::Crypto("DPAPI girdisi çok büyük".to_owned()));
    }
    let mut data_in = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plain.len()).unwrap_or(0),
        pbData: plain.as_ptr().cast_mut(),
    };
    let entropy_in = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(DPAPI_ENTROPY.len()).unwrap_or(0),
        pbData: DPAPI_ENTROPY.as_ptr().cast_mut(),
    };
    let mut data_out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    #[allow(unsafe_code)]
    let ok = unsafe {
        CryptProtectData(
            &raw mut data_in,
            std::ptr::null(),
            &raw const entropy_in,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut data_out,
        )
    };
    if ok == 0 || data_out.pbData.is_null() {
        return Err(PanomError::Crypto(format!(
            "CryptProtectData başarısız oldu: {}",
            std::io::Error::last_os_error()
        )));
    }
    #[allow(unsafe_code)]
    let wrapped = unsafe {
        let slice = std::slice::from_raw_parts(data_out.pbData, data_out.cbData as usize);
        let copy = slice.to_vec();
        let _ = LocalFree(data_out.pbData.cast());
        copy
    };
    Ok(wrapped)
}

#[cfg(target_os = "windows")]
pub fn dpapi_unprotect(wrapped: &[u8]) -> PanomResult<Zeroizing<Vec<u8>>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let mut data_in = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(wrapped.len()).unwrap_or(0),
        pbData: wrapped.as_ptr().cast_mut(),
    };
    let entropy_in = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(DPAPI_ENTROPY.len()).unwrap_or(0),
        pbData: DPAPI_ENTROPY.as_ptr().cast_mut(),
    };
    let mut data_out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    #[allow(unsafe_code)]
    let ok = unsafe {
        CryptUnprotectData(
            &raw mut data_in,
            std::ptr::null_mut(),
            &raw const entropy_in,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut data_out,
        )
    };
    if ok == 0 || data_out.pbData.is_null() {
        return Err(PanomError::Crypto(format!(
            "CryptUnprotectData başarısız oldu: {}",
            std::io::Error::last_os_error()
        )));
    }
    #[allow(unsafe_code)]
    let plain = unsafe {
        let slice = std::slice::from_raw_parts_mut(data_out.pbData, data_out.cbData as usize);
        let copy = Zeroizing::new(slice.to_vec());
        // Wipe OS-allocated plaintext buffer before LocalFree so heap/pagefile never retains DEK bytes.
        slice.zeroize();
        let _ = LocalFree(data_out.pbData.cast());
        copy
    };
    Ok(plain)
}

#[cfg(not(target_os = "windows"))]
pub fn dpapi_protect(_plain: &[u8]) -> PanomResult<Vec<u8>> {
    Err(PanomError::Crypto(
        "DPAPI yalnızca Windows üzerinde desteklenir".to_owned(),
    ))
}

#[cfg(not(target_os = "windows"))]
pub fn dpapi_unprotect(_wrapped: &[u8]) -> PanomResult<Zeroizing<Vec<u8>>> {
    Err(PanomError::Crypto(
        "DPAPI yalnızca Windows üzerinde desteklenir".to_owned(),
    ))
}
