use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::crypto::{KEY_LEN, PinnedKey, dpapi_protect, dpapi_unprotect};
use crate::error::{PanomError, PanomResult};

pub(crate) const SETTINGS_KEY_VAULT_HELLO: &str = "crypto.vault_hello_json";
const HELLO_KEY_NAME: &str = "PanomWindowsVaultHelloV1";
const HELLO_ENVELOPE_MAGIC: &[u8; 8] = b"PNMHLO01";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelloHardwareInfo {
    pub consent_available: bool,
    pub consent_status: String,
    pub key_cred_supported: bool,
    pub tpm_available: bool,
    /// `"tpm_oaep"` | `"dpapi_consent"` | `"none"`
    pub backing_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WrappedHelloVaultEnvelope {
    pub version: u8,
    pub backing_mode: String,
    pub sealed_blob: Vec<u8>,
    pub created_at: i64,
    #[serde(default)]
    pub key_name: Option<String>,
    #[serde(default)]
    pub ui_policy_enforced: bool,
}

#[cfg(target_os = "windows")]
struct ComMtaGuard(bool);

#[cfg(target_os = "windows")]
impl ComMtaGuard {
    fn acquire() -> Self {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        #[allow(unsafe_code)]
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            use windows::Win32::System::Com::CoUninitialize;
            #[allow(unsafe_code)]
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn tpm_provider_available() -> bool {
    use windows::Win32::Security::Cryptography::{
        MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_HANDLE, NCRYPT_PROV_HANDLE, NCryptFreeObject,
        NCryptOpenStorageProvider,
    };
    let mut prov = NCRYPT_PROV_HANDLE::default();
    #[allow(unsafe_code)]
    let ok = unsafe { NCryptOpenStorageProvider(&raw mut prov, MS_PLATFORM_CRYPTO_PROVIDER, 0).is_ok() };
    if ok && prov.0 != 0 {
        #[allow(unsafe_code)]
        unsafe {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
        }
    }
    ok
}

/// Probes Windows Hello user verification, `KeyCredentialManager`, and hardware TPM availability.
#[must_use]
pub fn probe_hello_hardware() -> HelloHardwareInfo {
    #[cfg(target_os = "windows")]
    {
        use windows::Security::Credentials::KeyCredentialManager;
        use windows::Security::Credentials::UI::{
            UserConsentVerifier, UserConsentVerifierAvailability,
        };

        let _com = ComMtaGuard::acquire();
        let avail = UserConsentVerifier::CheckAvailabilityAsync()
            .and_then(|op| op.join())
            .unwrap_or(UserConsentVerifierAvailability::DeviceNotPresent);

        let (consent_available, consent_status) = match avail {
            UserConsentVerifierAvailability::Available => (true, "Available".to_owned()),
            UserConsentVerifierAvailability::DeviceBusy => (true, "DeviceBusy".to_owned()),
            UserConsentVerifierAvailability::DeviceNotPresent => {
                (false, "DeviceNotPresent".to_owned())
            }
            UserConsentVerifierAvailability::NotConfiguredForUser => {
                (false, "NotConfiguredForUser".to_owned())
            }
            UserConsentVerifierAvailability::DisabledByPolicy => {
                (false, "DisabledByPolicy".to_owned())
            }
            other => (false, format!("Status({})", other.0)),
        };

        let key_cred_supported = KeyCredentialManager::IsSupportedAsync()
            .and_then(|op| op.join())
            .unwrap_or(false);
        let tpm_available = tpm_provider_available();
        let backing_mode = if consent_available && tpm_available {
            "tpm_oaep".to_owned()
        } else if consent_available {
            "dpapi_consent".to_owned()
        } else {
            "none".to_owned()
        };

        HelloHardwareInfo {
            consent_available,
            consent_status,
            key_cred_supported,
            tpm_available,
            backing_mode,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        HelloHardwareInfo {
            consent_available: false,
            consent_status: "UnsupportedPlatform".to_owned(),
            key_cred_supported: false,
            tpm_available: false,
            backing_mode: "none".to_owned(),
        }
    }
}

/// Triggers the interactive native Windows Hello biometric/PIN verification modal,
/// parented to `parent_hwnd` when available (`IUserConsentVerifierInterop`).
pub fn prompt_windows_hello_consent(parent_hwnd: isize, prompt_tr: &str) -> PanomResult<bool> {
    #[cfg(target_os = "windows")]
    {
        use windows::Security::Credentials::UI::{
            UserConsentVerificationResult, UserConsentVerifier,
        };
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
        use windows_core::{HSTRING, factory};

        let _com = ComMtaGuard::acquire();
        let msg = HSTRING::from(prompt_tr);
        let op = if parent_hwnd != 0
            && let Ok(interop) = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
        {
            #[allow(unsafe_code)]
            unsafe {
                interop.RequestVerificationForWindowAsync(
                    HWND(parent_hwnd as *mut core::ffi::c_void),
                    &msg,
                )
            }
        } else {
            UserConsentVerifier::RequestVerificationAsync(&msg)
        }
        .map_err(|e| PanomError::Crypto(format!("Windows Hello istem hatası: {e}")))?;
        let result = op
            .join()
            .map_err(|e| PanomError::Crypto(format!("Windows Hello doğrulama hatası: {e}")))?;

        match result {
            UserConsentVerificationResult::Verified => Ok(true),
            UserConsentVerificationResult::Canceled => Ok(false),
            UserConsentVerificationResult::DeviceNotPresent
            | UserConsentVerificationResult::NotConfiguredForUser
            | UserConsentVerificationResult::DisabledByPolicy => Err(PanomError::Crypto(
                "Windows Hello bu cihazda/kullanıcıda yapılandırılmamış".to_owned(),
            )),
            other => Err(PanomError::Crypto(format!(
                "Windows Hello doğrulanamadı (durum={})",
                other.0
            ))),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (parent_hwnd, prompt_tr);
        Err(PanomError::Crypto(
            "Windows Hello yalnızca Windows üzerinde desteklenir".to_owned(),
        ))
    }
}

/// Checks whether a persisted hardware TPM Hello key exists without mutating it.
#[must_use]
pub fn tpm_key_exists(key_name_opt: Option<&str>) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Security::Cryptography::{
            CERT_KEY_SPEC, MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_FLAGS, NCRYPT_HANDLE,
            NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE, NCryptFreeObject, NCryptOpenKey,
            NCryptOpenStorageProvider,
        };
        use windows_core::HSTRING;

        let mut prov = NCRYPT_PROV_HANDLE::default();
        let mut key = NCRYPT_KEY_HANDLE::default();
        let key_name = HSTRING::from(key_name_opt.unwrap_or(HELLO_KEY_NAME));
        #[allow(unsafe_code)]
        unsafe {
            if NCryptOpenStorageProvider(&raw mut prov, MS_PLATFORM_CRYPTO_PROVIDER, 0).is_err() {
                return false;
            }
            let exists =
                NCryptOpenKey(prov, &raw mut key, &key_name, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0))
                    .is_ok();
            if exists && key.0 != 0 {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
            }
            if prov.0 != 0 {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            }
            exists
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = key_name_opt;
        false
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
unsafe fn apply_tpm_ui_policy(
    key: windows::Win32::Security::Cryptography::NCRYPT_KEY_HANDLE,
    parent_hwnd: Option<isize>,
) -> bool {
    use windows::Win32::Security::Cryptography::{
        NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_PERSIST_FLAG, NCRYPT_UI_FORCE_HIGH_PROTECTION_FLAG,
        NCRYPT_UI_POLICY, NCRYPT_UI_POLICY_PROPERTY, NCRYPT_WINDOW_HANDLE_PROPERTY,
        NCryptSetProperty,
    };
    use windows_core::HSTRING;

    if let Some(hwnd_val) = parent_hwnd.filter(|&h| h != 0) {
        let hwnd_bytes = hwnd_val.to_ne_bytes();
        let _ = unsafe {
            NCryptSetProperty(
                NCRYPT_HANDLE(key.0),
                NCRYPT_WINDOW_HANDLE_PROPERTY,
                &hwnd_bytes,
                NCRYPT_FLAGS(0),
            )
        };
    }

    let title = HSTRING::from("Panom Gizli Kasa");
    let desc = HSTRING::from("TPM kasa anahtarına erişim için Windows Hello doğrulaması gerekir");
    let ui_policy = NCRYPT_UI_POLICY {
        dwVersion: 1,
        dwFlags: NCRYPT_UI_FORCE_HIGH_PROTECTION_FLAG,
        pszCreationTitle: windows_core::PCWSTR(title.as_ptr()),
        pszFriendlyName: windows_core::PCWSTR(title.as_ptr()),
        pszDescription: windows_core::PCWSTR(desc.as_ptr()),
    };
    let policy_bytes = unsafe {
        std::slice::from_raw_parts(
            (&raw const ui_policy).cast::<u8>(),
            std::mem::size_of::<NCRYPT_UI_POLICY>(),
        )
    };
    unsafe {
        NCryptSetProperty(
            NCRYPT_HANDLE(key.0),
            NCRYPT_UI_POLICY_PROPERTY,
            policy_bytes,
            NCRYPT_PERSIST_FLAG,
        )
    }
    .inspect_err(|e| {
        tracing::warn!(
            error = %e,
            "TPM KSP NCRYPT_UI_POLICY desteklemedi; donanım RSA-OAEP + UserConsentVerifier devam ediyor"
        );
    })
    .is_ok()
}

#[cfg(target_os = "windows")]
fn tpm_seal_oaep(
    plain: &[u8],
    key_name_str: &str,
    parent_hwnd: Option<isize>,
) -> PanomResult<(Vec<u8>, bool)> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_OAEP_PADDING_INFO, BCRYPT_RSA_ALGORITHM, BCRYPT_SHA256_ALGORITHM, CERT_KEY_SPEC,
        MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_KEY_HANDLE,
        NCRYPT_OVERWRITE_KEY_FLAG, NCRYPT_PAD_OAEP_FLAG, NCRYPT_PROV_HANDLE,
        NCryptCreatePersistedKey, NCryptDeleteKey, NCryptEncrypt, NCryptFinalizeKey,
        NCryptFreeObject, NCryptOpenStorageProvider,
    };
    use windows_core::HSTRING;

    let mut prov = NCRYPT_PROV_HANDLE::default();
    let mut key = NCRYPT_KEY_HANDLE::default();
    let key_name = HSTRING::from(key_name_str);

    #[allow(unsafe_code)]
    unsafe {
        NCryptOpenStorageProvider(&raw mut prov, MS_PLATFORM_CRYPTO_PROVIDER, 0)
            .map_err(|e| PanomError::Crypto(format!("TPM sağlayıcı açılamadı: {e}")))?;

        let create_res = NCryptCreatePersistedKey(
            prov,
            &raw mut key,
            BCRYPT_RSA_ALGORITHM,
            &key_name,
            CERT_KEY_SPEC(0),
            NCRYPT_OVERWRITE_KEY_FLAG,
        );
        if let Err(e) = create_res {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            return Err(PanomError::Crypto(format!("TPM anahtarı oluşturulamadı: {e}")));
        }

        let ui_policy_enforced = apply_tpm_ui_policy(key, parent_hwnd);

        if let Err(e) = NCryptFinalizeKey(key, NCRYPT_FLAGS(0)) {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            return Err(PanomError::Crypto(format!("TPM anahtarı kesinleştirilemedi: {e}")));
        }

        let pad = BCRYPT_OAEP_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
            pbLabel: std::ptr::null_mut(),
            cbLabel: 0,
        };
        let mut needed = 0_u32;
        if let Err(e) = NCryptEncrypt(
            key,
            Some(plain),
            Some((&raw const pad).cast()),
            None,
            &raw mut needed,
            NCRYPT_PAD_OAEP_FLAG,
        ) {
            if NCryptDeleteKey(key, 0).is_err() {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
            }
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            return Err(PanomError::Crypto(format!("TPM OAEP boyut ölçümü başarısız: {e}")));
        }

        let mut cipher = vec![0_u8; usize::try_from(needed).unwrap_or(256)];
        let enc_res = NCryptEncrypt(
            key,
            Some(plain),
            Some((&raw const pad).cast()),
            Some(&mut cipher),
            &raw mut needed,
            NCRYPT_PAD_OAEP_FLAG,
        );
        if enc_res.is_err() {
            if NCryptDeleteKey(key, 0).is_err() {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
            }
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            enc_res.map_err(|e| PanomError::Crypto(format!("TPM şifreleme hatası: {e}")))?;
        }
        let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
        let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
        cipher.truncate(usize::try_from(needed).unwrap_or(cipher.len()));
        Ok((cipher, ui_policy_enforced))
    }
}

#[cfg(target_os = "windows")]
fn tpm_unseal_oaep(
    cipher: &[u8],
    key_name_str: &str,
    parent_hwnd: Option<isize>,
) -> PanomResult<Zeroizing<Vec<u8>>> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_OAEP_PADDING_INFO, BCRYPT_SHA256_ALGORITHM, CERT_KEY_SPEC,
        MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_KEY_HANDLE,
        NCRYPT_PAD_OAEP_FLAG, NCRYPT_PROV_HANDLE, NCRYPT_WINDOW_HANDLE_PROPERTY, NCryptDecrypt,
        NCryptFreeObject, NCryptOpenKey, NCryptOpenStorageProvider, NCryptSetProperty,
    };
    use windows_core::HSTRING;

    let mut prov = NCRYPT_PROV_HANDLE::default();
    let mut key = NCRYPT_KEY_HANDLE::default();
    let key_name = HSTRING::from(key_name_str);

    #[allow(unsafe_code)]
    unsafe {
        NCryptOpenStorageProvider(&raw mut prov, MS_PLATFORM_CRYPTO_PROVIDER, 0)
            .map_err(|e| PanomError::Crypto(format!("TPM sağlayıcı açılamadı: {e}")))?;

        let open_res = NCryptOpenKey(
            prov,
            &raw mut key,
            &key_name,
            CERT_KEY_SPEC(0),
            NCRYPT_FLAGS(0),
        );
        if let Err(e) = open_res {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            return Err(PanomError::Crypto(format!("TPM anahtarı açılamadı: {e}")));
        }

        if let Some(hwnd_val) = parent_hwnd.filter(|&h| h != 0) {
            let hwnd_bytes = hwnd_val.to_ne_bytes();
            let _ = NCryptSetProperty(
                NCRYPT_HANDLE(key.0),
                NCRYPT_WINDOW_HANDLE_PROPERTY,
                &hwnd_bytes,
                NCRYPT_FLAGS(0),
            );
        }

        let pad = BCRYPT_OAEP_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
            pbLabel: std::ptr::null_mut(),
            cbLabel: 0,
        };
        let mut needed = 0_u32;
        let sz_res = NCryptDecrypt(
            key,
            Some(cipher),
            Some((&raw const pad).cast()),
            None,
            &raw mut needed,
            NCRYPT_PAD_OAEP_FLAG,
        );
        if let Err(e) = sz_res {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
            let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            return Err(PanomError::Crypto(format!("TPM OAEP çözme boyutu hatası: {e}")));
        }

        let mut out = Zeroizing::new(vec![0_u8; usize::try_from(needed).unwrap_or(128)]);
        let dec_res = NCryptDecrypt(
            key,
            Some(cipher),
            Some((&raw const pad).cast()),
            Some(out.as_mut_slice()),
            &raw mut needed,
            NCRYPT_PAD_OAEP_FLAG,
        );
        let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
        let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
        dec_res.map_err(|e| PanomError::Crypto(format!("TPM şifre çözme hatası: {e}")))?;
        let fallback_len = out.len();
        out.truncate(usize::try_from(needed).unwrap_or(fallback_len));
        Ok(out)
    }
}

pub fn delete_hello_tpm_key(key_name_opt: Option<&str>) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Security::Cryptography::{
            CERT_KEY_SPEC, MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_FLAGS, NCRYPT_HANDLE,
            NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE, NCryptDeleteKey, NCryptFreeObject, NCryptOpenKey,
            NCryptOpenStorageProvider,
        };
        use windows_core::HSTRING;

        let mut prov = NCRYPT_PROV_HANDLE::default();
        let mut key = NCRYPT_KEY_HANDLE::default();
        let key_name = HSTRING::from(key_name_opt.unwrap_or(HELLO_KEY_NAME));
        #[allow(unsafe_code)]
        unsafe {
            if NCryptOpenStorageProvider(&raw mut prov, MS_PLATFORM_CRYPTO_PROVIDER, 0).is_ok() {
                if NCryptOpenKey(prov, &raw mut key, &key_name, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0))
                    .is_ok()
                    && NCryptDeleteKey(key, 0).is_err()
                    && key.0 != 0
                {
                    let _ = NCryptFreeObject(NCRYPT_HANDLE(key.0));
                }
                let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = key_name_opt;
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn wrap_vault_dek_with_hello(
    vault_dek: &PinnedKey,
    now_ms: i64,
    prefer_tpm: bool,
) -> PanomResult<WrappedHelloVaultEnvelope> {
    wrap_vault_dek_with_hello_hwnd(vault_dek, now_ms, prefer_tpm, None)
}

pub(crate) fn wrap_vault_dek_with_hello_hwnd(
    vault_dek: &PinnedKey,
    now_ms: i64,
    prefer_tpm: bool,
    parent_hwnd: Option<isize>,
) -> PanomResult<WrappedHelloVaultEnvelope> {
    let mut inner_plain = Zeroizing::new(Vec::with_capacity(HELLO_ENVELOPE_MAGIC.len() + KEY_LEN));
    inner_plain.extend_from_slice(HELLO_ENVELOPE_MAGIC);
    inner_plain.extend_from_slice(vault_dek.as_bytes());

    #[cfg(target_os = "windows")]
    if prefer_tpm && tpm_provider_available() {
        let unique_name = format!("{HELLO_KEY_NAME}_{}", uuid::Uuid::now_v7().simple());
        match tpm_seal_oaep(&inner_plain, &unique_name, parent_hwnd) {
            Ok((tpm_ct, ui_policy_enforced)) => {
                let outer = match dpapi_protect(&tpm_ct) {
                    Ok(o) => o,
                    Err(e) => {
                        delete_hello_tpm_key(Some(&unique_name));
                        return Err(e);
                    }
                };
                return Ok(WrappedHelloVaultEnvelope {
                    version: 1,
                    backing_mode: "tpm_oaep".to_owned(),
                    sealed_blob: outer,
                    created_at: now_ms,
                    key_name: Some(unique_name),
                    ui_policy_enforced,
                });
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "TPM 2.0 OAEP anahtar mühürleme başarısız; dpapi_consent yedeğine düşülüyor"
                );
            }
        }
    }

    let _ = (prefer_tpm, parent_hwnd);
    let sealed = dpapi_protect(&inner_plain)?;
    Ok(WrappedHelloVaultEnvelope {
        version: 1,
        backing_mode: "dpapi_consent".to_owned(),
        sealed_blob: sealed,
        created_at: now_ms,
        key_name: None,
        ui_policy_enforced: false,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn unwrap_vault_dek_with_hello(
    envelope: &WrappedHelloVaultEnvelope,
) -> PanomResult<PinnedKey> {
    unwrap_vault_dek_with_hello_hwnd(envelope, None)
}

pub(crate) fn unwrap_vault_dek_with_hello_hwnd(
    envelope: &WrappedHelloVaultEnvelope,
    parent_hwnd: Option<isize>,
) -> PanomResult<PinnedKey> {
    if envelope.version != 1 {
        return Err(PanomError::Crypto(format!(
            "Desteklenmeyen Windows Hello zarf sürümü: {}",
            envelope.version
        )));
    }
    let outer_plain = dpapi_unprotect(&envelope.sealed_blob)?;
    let inner_plain = if envelope.backing_mode == "tpm_oaep" {
        #[cfg(target_os = "windows")]
        {
            let kname = envelope.key_name.as_deref().unwrap_or(HELLO_KEY_NAME);
            tpm_unseal_oaep(&outer_plain, kname, parent_hwnd)?
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = parent_hwnd;
            return Err(PanomError::Crypto(
                "TPM Hello yalnızca Windows'ta desteklenir".to_owned(),
            ));
        }
    } else if envelope.backing_mode == "dpapi_consent" {
        let _ = parent_hwnd;
        outer_plain
    } else {
        return Err(PanomError::Crypto(format!(
            "Bilinmeyen Windows Hello koruma modu: {}",
            envelope.backing_mode
        )));
    };

    if inner_plain.len() != HELLO_ENVELOPE_MAGIC.len() + KEY_LEN
        || &inner_plain[..HELLO_ENVELOPE_MAGIC.len()] != HELLO_ENVELOPE_MAGIC
    {
        return Err(PanomError::Crypto(
            "Windows Hello kasa anahtarı bütünlük kontrolünden geçemedi".to_owned(),
        ));
    }
    let mut raw = [0_u8; KEY_LEN];
    raw.copy_from_slice(&inner_plain[HELLO_ENVELOPE_MAGIC.len()..]);
    Ok(PinnedKey::from_bytes(&mut raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_envelope_roundtrip_and_probe_do_not_fail() {
        let dek = PinnedKey::generate().expect("generate dek");
        let env = wrap_vault_dek_with_hello(&dek, 1_700_000_000, false).expect("wrap consent");
        assert_eq!(env.backing_mode, "dpapi_consent");
        let restored = unwrap_vault_dek_with_hello(&env).expect("unwrap");
        assert_eq!(restored.as_bytes(), dek.as_bytes());

        let mut tampered = env;
        tampered.version = 99;
        assert!(unwrap_vault_dek_with_hello(&tampered).is_err());

        let info = probe_hello_hardware();
        assert_ne!(info.consent_status, "");

        // Verify per-vault key_name optional default compatibility
        let legacy_json = br#"{"version":1,"backingMode":"dpapi_consent","sealedBlob":[1,2,3],"createdAt":1}"#;
        let parsed_legacy: WrappedHelloVaultEnvelope =
            serde_json::from_slice(legacy_json).expect("legacy envelope parse");
        assert!(parsed_legacy.key_name.is_none());

        let with_key = WrappedHelloVaultEnvelope {
            version: 1,
            backing_mode: "tpm_oaep".to_owned(),
            sealed_blob: vec![4, 5],
            created_at: 2,
            key_name: Some("PanomWindowsVaultHelloV1_custom123".to_owned()),
            ui_policy_enforced: true,
        };
        assert!(!parsed_legacy.ui_policy_enforced);
        let rt: WrappedHelloVaultEnvelope =
            serde_json::from_slice(&serde_json::to_vec(&with_key).expect("ser")).expect("de");
        assert_eq!(rt.key_name.as_deref(), Some("PanomWindowsVaultHelloV1_custom123"));
    }
}
