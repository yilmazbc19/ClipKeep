use serde::Serialize;
use thiserror::Error;

/// Unified application error type serialized cleanly to the `SolidJS` frontend.
#[derive(Debug, Error)]
#[allow(dead_code)]
pub enum PanomError {
    #[error("Dosya/G-Ç hatası: {0}")]
    Io(#[from] std::io::Error),

    #[error("Win32 sistem çağrısı hatası: {0}")]
    Win32(String),

    #[error("UIA yazı alanı doğrulama zaman aşımı ({0} ms)")]
    UiaTimeout(u64),

    #[error("Kriptografi / kasa hatası: {0}")]
    Crypto(String),

    #[error("Veritabanı hatası: {0}")]
    Database(String),

    #[error("Gizli kasa kilitli")]
    VaultLocked,

    #[error("Ana Kasa henüz kurulmamış")]
    VaultNotConfigured,

    #[error("Senkronizasyon hatası: {0}")]
    Sync(String),

    #[error("Pencere yaşam döngüsü hatası: {0}")]
    Window(String),

    #[error("Yapılandırma / dizin hatası: {0}")]
    Config(String),
}

#[derive(Debug, Serialize)]
struct SerializedError<'a> {
    code: &'a str,
    message: String,
}

impl PanomError {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "E_IO",
            Self::Win32(_) => "E_WIN32",
            Self::UiaTimeout(_) => "E_UIA_TIMEOUT",
            Self::Crypto(_) => "E_CRYPTO",
            Self::Database(_) => "E_DATABASE",
            Self::VaultLocked => "E_VAULT_LOCKED",
            Self::VaultNotConfigured => "E_VAULT_NOT_CONFIGURED",
            Self::Sync(_) => "E_SYNC",
            Self::Window(_) => "E_WINDOW",
            Self::Config(_) => "E_CONFIG",
        }
    }
}

impl Serialize for PanomError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SerializedError {
            code: self.code(),
            message: self.to_string(),
        }
        .serialize(serializer)
    }
}

pub type PanomResult<T> = Result<T, PanomError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_serializes_with_stable_code_and_message() {
        let errs = [
            (PanomError::Win32("test".into()), "E_WIN32"),
            (PanomError::UiaTimeout(150), "E_UIA_TIMEOUT"),
            (PanomError::Crypto("k".into()), "E_CRYPTO"),
            (PanomError::Database("d".into()), "E_DATABASE"),
            (PanomError::VaultLocked, "E_VAULT_LOCKED"),
            (PanomError::VaultNotConfigured, "E_VAULT_NOT_CONFIGURED"),
            (PanomError::Sync("s".into()), "E_SYNC"),
        ];
        for (err, expected_code) in errs {
            let json = serde_json::to_string(&err).expect("serialize error");
            assert!(json.contains(expected_code));
        }
    }
}
