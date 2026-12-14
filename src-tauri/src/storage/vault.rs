use std::time::{Duration, Instant};

use zeroize::Zeroize;

use super::crypto::{
    DEFAULT_ARGON2_M_KIB, DEFAULT_ARGON2_P_COST, DEFAULT_ARGON2_T_COST, PinnedKey, SALT_LEN,
    decrypt_field, derive_kek_argon2id_with_params, encrypt_field, generate_recovery_key,
    parse_recovery_key, random_bytes,
};
use super::hello_crypto::{
    HelloHardwareInfo, delete_hello_tpm_key, probe_hello_hardware, prompt_windows_hello_consent,
    unwrap_vault_dek_with_hello_hwnd, wrap_vault_dek_with_hello_hwnd,
};
use super::notes::hydrate_vault_search_index;
use super::totp_store::migrate_local_totp_to_vault;
use super::{
    MIN_VAULT_PASSWORD_CHARS, SETTINGS_KEY_VAULT_HELLO, SETTINGS_KEY_VAULT_META, StorageEngine,
    StorageInner, VaultEnvelopeMeta, WrappedHelloVaultEnvelope, get_setting, has_setting,
    load_vault_meta, now_epoch_ms, persist_failed_unlock_attempts, persist_vault_locked_until_ms,
    put_setting,
};
use crate::error::{PanomError, PanomResult};

/// Exponential backoff duration in seconds after `attempts` consecutive failed vault unlocks.
/// Attempts 1..=2 allow instant retry; 3 -> 2s, 4 -> 4s, 5 -> 8s, 6 -> 16s, 7+ -> 30s max.
#[must_use]
pub const fn compute_backoff_secs(attempts: u32) -> u64 {
    if attempts < 3 {
        return 0;
    }
    let exp = attempts - 2;
    let shift = if exp > 5 { 5 } else { exp };
    let secs = 1_u64 << shift;
    if secs > 30 { 30 } else { secs }
}

pub(crate) fn has_vault_configured(conn: &rusqlite::Connection) -> bool {
    has_setting(conn, SETTINGS_KEY_VAULT_META)
}

pub(crate) fn validate_vault_password(password: &str) -> PanomResult<()> {
    if password.chars().count() < MIN_VAULT_PASSWORD_CHARS {
        return Err(PanomError::Crypto(format!(
            "Ana parola en az {MIN_VAULT_PASSWORD_CHARS} karakter olmalıdır"
        )));
    }
    Ok(())
}

fn ensure_not_locked_out(guard: &StorageInner) -> PanomResult<()> {
    if let Some(until) = guard.unlock_locked_until {
        let now = Instant::now();
        if now < until {
            let wait = until.duration_since(now).as_secs().max(1);
            return Err(PanomError::Crypto(format!(
                "Çok fazla hatalı deneme: {wait} saniye bekleyin"
            )));
        }
    }
    Ok(())
}

fn record_failed_unlock(guard: &mut StorageInner) {
    guard.failed_unlock_attempts = guard.failed_unlock_attempts.saturating_add(1);
    let backoff = compute_backoff_secs(guard.failed_unlock_attempts);
    if backoff > 0 {
        guard.unlock_locked_until = Some(Instant::now() + Duration::from_secs(backoff));
        let locked_until_ms = now_epoch_ms().saturating_add(
            i64::try_from(backoff)
                .unwrap_or(30)
                .saturating_mul(1000),
        );
        persist_vault_locked_until_ms(&guard.conn, locked_until_ms);
    } else {
        guard.unlock_locked_until = None;
        persist_vault_locked_until_ms(&guard.conn, 0);
    }
    persist_failed_unlock_attempts(&guard.conn, guard.failed_unlock_attempts);
}

fn clear_failed_unlocks(guard: &mut StorageInner) {
    guard.failed_unlock_attempts = 0;
    guard.unlock_locked_until = None;
    persist_failed_unlock_attempts(&guard.conn, 0);
    persist_vault_locked_until_ms(&guard.conn, 0);
}

impl StorageEngine {
    /// Initializes the Master Vault outside the storage mutex during Argon2id key derivation.
    /// Returns the one-time human-readable Recovery Key (`8x8 hex`).
    pub fn setup_vault(&self, password: &str) -> PanomResult<String> {
        validate_vault_password(password)?;
        {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if has_setting(&guard.conn, SETTINGS_KEY_VAULT_META) {
                return Err(PanomError::Crypto(
                    "Gizli kasa zaten kurulmuş; şifreyi açın veya kurtarma anahtarı kullanın"
                        .to_owned(),
                ));
            }
        }

        // Heavy Argon2id (64 MiB) + random wrapping runs WITHOUT holding `self.inner` mutex.
        let vault_dek = PinnedKey::generate()?;
        let salt = random_bytes::<SALT_LEN>()?;
        let kek = derive_kek_argon2id_with_params(
            password.as_bytes(),
            &salt,
            DEFAULT_ARGON2_M_KIB,
            DEFAULT_ARGON2_T_COST,
            DEFAULT_ARGON2_P_COST,
        )?;
        let (pw_nonce, pw_wrapped_dek) =
            encrypt_field(&kek, "panom-v1|vault_dek|pw", vault_dek.as_bytes())?;

        let (recovery_key, recovery_display) = generate_recovery_key()?;
        let (rec_nonce, rec_wrapped_dek) = encrypt_field(
            &recovery_key,
            "panom-v1|vault_dek|recovery",
            vault_dek.as_bytes(),
        )?;

        let meta = VaultEnvelopeMeta {
            kdf_version: 1,
            argon2_m_kib: DEFAULT_ARGON2_M_KIB,
            argon2_t_cost: DEFAULT_ARGON2_T_COST,
            argon2_p_cost: DEFAULT_ARGON2_P_COST,
            salt: salt.to_vec(),
            pw_nonce,
            pw_wrapped_dek,
            recovery_nonce: rec_nonce,
            recovery_wrapped_dek: rec_wrapped_dek,
        };
        let meta_bytes = serde_json::to_vec(&meta)
            .map_err(|e| PanomError::Crypto(format!("Vault meta hatası: {e}")))?;

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if has_setting(&guard.conn, SETTINGS_KEY_VAULT_META) {
            return Err(PanomError::Crypto(
                "Gizli kasa eşzamanlı olarak başka bir istek tarafından kuruldu".to_owned(),
            ));
        }
        put_setting(&guard.conn, SETTINGS_KEY_VAULT_META, &meta_bytes)?;
        clear_failed_unlocks(&mut guard);
        guard.vault_dek = Some(vault_dek);
        guard.vault_last_activity = Some(Instant::now());
        guard.vault_unlocked_via_hello = false;
        guard.hello_unlocked_at = None;
        let _ = migrate_local_totp_to_vault(&mut guard)?;
        hydrate_vault_search_index(&mut guard)?;
        Ok(recovery_display.to_string())
    }

    /// Unlocks the Master Vault using `Argon2id` outside the storage mutex and enforces backoff on failures.
    pub fn unlock_vault_with_password(&self, password: &str) -> PanomResult<()> {
        if password.is_empty() {
            return Err(PanomError::Crypto("Ana parola boş olamaz".to_owned()));
        }
        let meta = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            ensure_not_locked_out(&guard)?;
            load_vault_meta(&guard.conn)?
        };

        let kek = derive_kek_argon2id_with_params(
            password.as_bytes(),
            &meta.salt,
            meta.argon2_m_kib,
            meta.argon2_t_cost,
            meta.argon2_p_cost,
        )?;
        let Ok(dek_plain) = decrypt_field(
            &kek,
            "panom-v1|vault_dek|pw",
            &meta.pw_nonce,
            &meta.pw_wrapped_dek,
        ) else {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            record_failed_unlock(&mut guard);
            return Err(PanomError::Crypto("Ana parola hatalı".to_owned()));
        };

        let mut dek_arr: [u8; 32] = dek_plain
            .as_slice()
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk Vault DEK uzunluğu".to_owned()))?;
        let vault_dek = PinnedKey::from_bytes(&mut dek_arr);

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_failed_unlocks(&mut guard);
        guard.vault_dek = Some(vault_dek);
        guard.vault_last_activity = Some(Instant::now());
        guard.vault_unlocked_via_hello = false;
        guard.hello_unlocked_at = None;
        if let Err(err) = hydrate_vault_search_index(&mut guard) {
            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.search.clear_vault();
            return Err(err);
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn unlock_vault_with_recovery(
        &self,
        recovery_key: &str,
        new_password: Option<&str>,
    ) -> PanomResult<()> {
        if let Some(next_pw) = new_password {
            validate_vault_password(next_pw)?;
        }
        let mut meta = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            ensure_not_locked_out(&guard)?;
            load_vault_meta(&guard.conn)?
        };

        let rec_kek = match parse_recovery_key(recovery_key) {
            Ok(k) => k,
            Err(e) => {
                let mut guard = self
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                record_failed_unlock(&mut guard);
                return Err(e);
            }
        };
        let Ok(dek_plain) = decrypt_field(
            &rec_kek,
            "panom-v1|vault_dek|recovery",
            &meta.recovery_nonce,
            &meta.recovery_wrapped_dek,
        ) else {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            record_failed_unlock(&mut guard);
            return Err(PanomError::Crypto("Kurtarma anahtarı geçersiz".to_owned()));
        };
        let mut dek_arr: [u8; 32] = dek_plain
            .as_slice()
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk Vault DEK uzunluğu".to_owned()))?;
        let vault_dek = PinnedKey::from_bytes(&mut dek_arr);

        let updated_meta_bytes = if let Some(next_pw) = new_password {
            let next_salt = random_bytes::<SALT_LEN>()?;
            let next_kek = derive_kek_argon2id_with_params(
                next_pw.as_bytes(),
                &next_salt,
                DEFAULT_ARGON2_M_KIB,
                DEFAULT_ARGON2_T_COST,
                DEFAULT_ARGON2_P_COST,
            )?;
            let (pw_nonce, pw_wrapped_dek) =
                encrypt_field(&next_kek, "panom-v1|vault_dek|pw", vault_dek.as_bytes())?;
            meta.kdf_version = 1;
            meta.argon2_m_kib = DEFAULT_ARGON2_M_KIB;
            meta.argon2_t_cost = DEFAULT_ARGON2_T_COST;
            meta.argon2_p_cost = DEFAULT_ARGON2_P_COST;
            meta.salt = next_salt.to_vec();
            meta.pw_nonce = pw_nonce;
            meta.pw_wrapped_dek = pw_wrapped_dek;
            Some(
                serde_json::to_vec(&meta)
                    .map_err(|e| PanomError::Crypto(format!("Vault meta hatası: {e}")))?,
            )
        } else {
            None
        };

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(meta_bytes) = updated_meta_bytes {
            put_setting(&guard.conn, SETTINGS_KEY_VAULT_META, &meta_bytes)?;
        }
        clear_failed_unlocks(&mut guard);
        guard.vault_dek = Some(vault_dek);
        guard.vault_last_activity = Some(Instant::now());
        guard.vault_unlocked_via_hello = false;
        guard.hello_unlocked_at = None;
        if let Err(err) = hydrate_vault_search_index(&mut guard) {
            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.search.clear_vault();
            return Err(err);
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn change_vault_password(&self, current_password: &str, new_password: &str) -> PanomResult<()> {
        validate_vault_password(new_password)?;
        let (mut meta, vault_dek) = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            ensure_not_locked_out(&guard)?;
            let dek = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            let meta = load_vault_meta(&guard.conn)?;
            (meta, dek)
        };

        // Verify current password off-lock via Argon2id
        let old_kek = derive_kek_argon2id_with_params(
            current_password.as_bytes(),
            &meta.salt,
            meta.argon2_m_kib,
            meta.argon2_t_cost,
            meta.argon2_p_cost,
        )?;
        let verified = decrypt_field(
            &old_kek,
            "panom-v1|vault_dek|pw",
            &meta.pw_nonce,
            &meta.pw_wrapped_dek,
        );
        if verified.is_err() {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            record_failed_unlock(&mut guard);
            return Err(PanomError::Crypto("Mevcut parola hatalı".to_owned()));
        }

        let next_salt = random_bytes::<SALT_LEN>()?;
        let next_kek = derive_kek_argon2id_with_params(
            new_password.as_bytes(),
            &next_salt,
            DEFAULT_ARGON2_M_KIB,
            DEFAULT_ARGON2_T_COST,
            DEFAULT_ARGON2_P_COST,
        )?;
        let (pw_nonce, pw_wrapped_dek) =
            encrypt_field(&next_kek, "panom-v1|vault_dek|pw", vault_dek.as_bytes())?;
        meta.kdf_version = 1;
        meta.argon2_m_kib = DEFAULT_ARGON2_M_KIB;
        meta.argon2_t_cost = DEFAULT_ARGON2_T_COST;
        meta.argon2_p_cost = DEFAULT_ARGON2_P_COST;
        meta.salt = next_salt.to_vec();
        meta.pw_nonce = pw_nonce;
        meta.pw_wrapped_dek = pw_wrapped_dek;
        let mut meta_bytes = serde_json::to_vec(&meta)
            .map_err(|e| PanomError::Crypto(format!("Vault meta hatası: {e}")))?;

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.vault_dek.is_none() {
            meta_bytes.zeroize();
            return Err(PanomError::VaultLocked);
        }
        put_setting(&guard.conn, SETTINGS_KEY_VAULT_META, &meta_bytes)?;
        meta_bytes.zeroize();
        clear_failed_unlocks(&mut guard);
        guard.vault_last_activity = Some(Instant::now());
        Ok(())
    }

    pub fn rotate_recovery_key(&self) -> PanomResult<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_dek = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
        let mut meta = load_vault_meta(&guard.conn)?;
        let (recovery_key, recovery_display) = generate_recovery_key()?;
        let (rec_nonce, rec_wrapped_dek) = encrypt_field(
            &recovery_key,
            "panom-v1|vault_dek|recovery",
            vault_dek.as_bytes(),
        )?;
        meta.recovery_nonce = rec_nonce;
        meta.recovery_wrapped_dek = rec_wrapped_dek;
        let meta_bytes = serde_json::to_vec(&meta)
            .map_err(|e| PanomError::Crypto(format!("Vault meta hatası: {e}")))?;
        put_setting(&guard.conn, SETTINGS_KEY_VAULT_META, &meta_bytes)?;
        guard.vault_last_activity = Some(Instant::now());
        Ok(recovery_display.to_string())
    }

    pub fn lock_vault(&self) {
        self.lock_vault_memory_only();
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Zeroizes `Vault DEK` and clears vault RAM search index immediately without disk WAL blocking.
    /// Safe to invoke on latency-sensitive Windows power/suspend callbacks.
    pub fn lock_vault_memory_only(&self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.vault_dek.take(); // Drops PinnedKey -> zeroize() + VirtualUnlock()
        guard.vault_last_activity = None;
        guard.vault_unlocked_via_hello = false;
        guard.hello_unlocked_at = None;
        guard.search.clear_vault();
        drop(guard);
        self.bump_mutation_gen();
    }

    /// Flushes and truncates SQLite WAL frames off-thread after an emergency memory-only lock.
    pub fn checkpoint_wal_truncate(&self) {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Enables Windows Hello quick unlock (no interactive prompt; used in headless unit tests).
    #[allow(dead_code)]
    pub fn enable_windows_hello(&self, prefer_tpm: bool) -> PanomResult<HelloHardwareInfo> {
        self.enable_windows_hello_verified(0, prefer_tpm, false)
    }

    /// Enables Windows Hello quick unlock after optionally verifying live OS user consent off-lock.
    pub fn enable_windows_hello_verified(
        &self,
        parent_hwnd: isize,
        prefer_tpm: bool,
        verify_consent: bool,
    ) -> PanomResult<HelloHardwareInfo> {
        let info = probe_hello_hardware();
        if !info.consent_available {
            return Err(PanomError::Crypto(format!(
                "Windows Hello bu cihazda kullanılabilir değil (durum={})",
                info.consent_status
            )));
        }
        let vault_dek = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = load_vault_meta(&guard.conn)?;
            guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?
        };
        if verify_consent {
            let verified = prompt_windows_hello_consent(
                parent_hwnd,
                "Windows Hello hızlı kasa kilidini etkinleştirmek için doğrulayın",
            )?;
            if !verified {
                return Err(PanomError::Crypto(
                    "Windows Hello kurulum doğrulaması kullanıcı tarafından iptal edildi".to_owned(),
                ));
            }
        }
        let env = wrap_vault_dek_with_hello_hwnd(
            &vault_dek,
            now_epoch_ms(),
            prefer_tpm,
            Some(parent_hwnd),
        )?;
        let mut bytes = serde_json::to_vec(&env)
            .map_err(|e| PanomError::Crypto(format!("Hello zarf serileştirme hatası: {e}")))?;
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.vault_dek.is_none() {
            bytes.zeroize();
            drop(guard);
            if let Some(ref new_kname) = env.key_name {
                delete_hello_tpm_key(Some(new_kname));
            }
            return Err(PanomError::VaultLocked);
        }
        let old_key_name = get_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_slice::<WrappedHelloVaultEnvelope>(&raw).ok())
            .and_then(|prev_env| prev_env.key_name);
        if let Err(err) = put_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO, &bytes) {
            bytes.zeroize();
            drop(guard);
            if let Some(ref new_kname) = env.key_name {
                delete_hello_tpm_key(Some(new_kname));
            }
            return Err(err);
        }
        bytes.zeroize();
        guard.vault_last_activity = Some(Instant::now());
        drop(guard);
        if let Some(prev) = old_key_name
            && env.key_name.as_deref() != Some(prev.as_str())
        {
            delete_hello_tpm_key(Some(&prev));
        }
        self.bump_mutation_gen();
        Ok(HelloHardwareInfo {
            backing_mode: env.backing_mode,
            ..info
        })
    }

    /// Disables Windows Hello quick unlock and deletes any TPM-persisted RSA key.
    pub fn disable_windows_hello(&self) -> PanomResult<()> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if has_setting(&guard.conn, SETTINGS_KEY_VAULT_META) && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let old_key_name = get_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_slice::<WrappedHelloVaultEnvelope>(&raw).ok())
            .and_then(|env| env.key_name);
        guard
            .conn
            .execute(
                "DELETE FROM settings WHERE key = ?1",
                rusqlite::params![SETTINGS_KEY_VAULT_HELLO],
            )
            .map_err(|e| PanomError::Database(format!("Hello ayarı silinemedi: {e}")))?;
        delete_hello_tpm_key(old_key_name.as_deref());
        if guard.vault_dek.is_some() {
            guard.vault_last_activity = Some(Instant::now());
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    #[must_use]
    pub fn windows_hello_backing(&self) -> Option<String> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let raw = get_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO).ok().flatten()?;
        serde_json::from_slice::<WrappedHelloVaultEnvelope>(&raw)
            .ok()
            .map(|e| e.backing_mode)
    }

    #[must_use]
    pub fn windows_hello_ui_policy_enforced(&self) -> bool {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(raw) = get_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO)
            .ok()
            .flatten()
        else {
            return false;
        };
        serde_json::from_slice::<WrappedHelloVaultEnvelope>(&raw).is_ok_and(|e| e.ui_policy_enforced)
    }

    /// Prompts native Windows Hello (`IUserConsentVerifierInterop`) off-lock and unwraps `Vault DEK`.
    pub fn unlock_vault_with_hello(&self, parent_hwnd: isize) -> PanomResult<String> {
        let envelope = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            ensure_not_locked_out(&guard)?;
            let raw = get_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO)?
                .ok_or_else(|| PanomError::Crypto("Windows Hello kasa kilidi yapılandırılmamış".to_owned()))?;
            serde_json::from_slice::<WrappedHelloVaultEnvelope>(&raw)
                .map_err(|e| PanomError::Crypto(format!("Hello zarf okuma hatası: {e}")))?
        };

        let verified = prompt_windows_hello_consent(
            parent_hwnd,
            "Panom Gizli Kasa kilidini açmak için Windows Hello ile doğrulayın",
        )?;
        if !verified {
            return Err(PanomError::Crypto(
                "Windows Hello doğrulaması kullanıcı tarafından iptal edildi".to_owned(),
            ));
        }

        let Ok(vault_dek) = unwrap_vault_dek_with_hello_hwnd(&envelope, Some(parent_hwnd)) else {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            record_failed_unlock(&mut guard);
            return Err(PanomError::Crypto(
                "Windows Hello kasa anahtarı çözülemedi (TPM/DPAPI uyumsuz veya bozuk)".to_owned(),
            ));
        };
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ensure_not_locked_out(&guard)?;
        let current_env = get_setting(&guard.conn, SETTINGS_KEY_VAULT_HELLO)?
            .and_then(|raw| serde_json::from_slice::<WrappedHelloVaultEnvelope>(&raw).ok());
        if current_env.as_ref().is_none_or(|cur| {
            cur.created_at != envelope.created_at || cur.key_name != envelope.key_name
        }) {
            return Err(PanomError::Crypto(
                "Windows Hello yapılandırması işlem sırasında değişti; yeniden deneyin".to_owned(),
            ));
        }
        clear_failed_unlocks(&mut guard);
        guard.vault_dek = Some(vault_dek);
        guard.vault_last_activity = Some(Instant::now());
        guard.vault_unlocked_via_hello = true;
        guard.hello_unlocked_at = Some(Instant::now());
        if let Err(err) = hydrate_vault_search_index(&mut guard) {
            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.vault_unlocked_via_hello = false;
            guard.hello_unlocked_at = None;
            guard.search.clear_vault();
            return Err(err);
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(envelope.backing_mode)
    }

    /// Re-locks the vault if it was unlocked via Windows Hello and `HelloReauthPolicy::Always` applies on popup hide.
    pub fn lock_if_unlocked_via_hello(&self) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.vault_dek.is_some() && guard.vault_unlocked_via_hello {
            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.vault_unlocked_via_hello = false;
            guard.hello_unlocked_at = None;
            guard.search.clear_vault();
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            drop(guard);
            self.bump_mutation_gen();
            return true;
        }
        false
    }

    /// Enforces `HelloReauthPolicy::Per30Mins` by locking Hello-unlocked sessions after `max_age_secs`.
    pub fn check_hello_reauth_ttl(&self, max_age_secs: u64) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.vault_dek.is_some()
            && guard.vault_unlocked_via_hello
            && guard
                .hello_unlocked_at
                .is_some_and(|at| at.elapsed().as_secs() >= max_age_secs)
        {
            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.vault_unlocked_via_hello = false;
            guard.hello_unlocked_at = None;
            guard.search.clear_vault();
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            tracing::info!("FAZ-10 Windows Hello 30-dakika yeniden doğrulama süresi doldu; kasa kilitlendi");
            drop(guard);
            self.bump_mutation_gen();
            return true;
        }
        false
    }

    /// Checks vault idle timeout and automatically locks + zeroizes `Vault DEK` if expired.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn check_auto_lock(&self) -> bool {
        self.check_auto_lock_with_system_idle(None)
    }

    /// Checks vault idle timeout optionally incorporating Win32 `GetLastInputInfo` OS idle seconds.
    pub fn check_auto_lock_with_system_idle(&self, system_idle_secs: Option<u64>) -> bool {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(last) = guard.vault_last_activity else {
            return false;
        };
        if guard.vault_dek.is_none() {
            guard.vault_last_activity = None;
            guard.vault_unlocked_via_hello = false;
            guard.hello_unlocked_at = None;
            return false;
        }
        let limit_secs = u64::from(guard.config.vault_auto_lock_mins) * 60;
        let app_idle = last.elapsed().as_secs();
        let should_lock = match system_idle_secs {
            Some(sys_idle) => sys_idle >= limit_secs || app_idle >= limit_secs,
            None => app_idle >= limit_secs,
        };
        if should_lock {
            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.vault_unlocked_via_hello = false;
            guard.hello_unlocked_at = None;
            guard.search.clear_vault();
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            tracing::info!("FAZ-10 Vault auto-locked due to inactivity; keys zeroized");
            drop(guard);
            self.bump_mutation_gen();
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn force_expire_hello_for_test(&self, age: Duration) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(past) = Instant::now().checked_sub(age) {
            guard.vault_unlocked_via_hello = true;
            guard.hello_unlocked_at = Some(past);
        }
    }

    #[cfg(test)]
    pub(crate) fn force_expire_vault_for_test(&self, age: Duration) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(past) = Instant::now().checked_sub(age) {
            guard.vault_last_activity = Some(past);
        }
        guard.unlock_locked_until = None;
    }
}
