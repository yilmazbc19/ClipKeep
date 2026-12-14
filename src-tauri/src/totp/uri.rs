use zeroize::Zeroizing;

use super::crypto_hmac::{TotpAlgorithm, decode_base32, decode_base64_flex, encode_base32};
use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone)]
pub struct ParsedTotpAccount {
    pub issuer: String,
    pub account_name: String,
    pub secret_base32: Zeroizing<String>,
    pub algorithm: TotpAlgorithm,
    pub digits: u8,
    pub period: u32,
}

fn percent_decode_mode(raw: &str, plus_as_space: bool) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (
                    char::from(bytes[i + 1]).to_digit(16),
                    char::from(bytes[i + 2]).to_digit(16),
                ) {
                    #[allow(clippy::cast_possible_truncation)]
                    out.push(((h << 4) | l) as u8);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_decode(raw: &str) -> String {
    percent_decode_mode(raw, true)
}

fn percent_decode_strict(raw: &str) -> String {
    percent_decode_mode(raw, false)
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix))
        .then(|| &s[prefix.len()..])
}

/// Parses a standard `otpauth://totp/...` URI (`RFC` / Google Authenticator / GitHub / Authy).
pub fn parse_otpauth_uri(raw: &str) -> PanomResult<ParsedTotpAccount> {
    let trimmed = raw.trim();
    let rest = strip_ascii_prefix(trimmed, "otpauth://")
        .ok_or_else(|| PanomError::Config("Geçersiz otpauth:// öneki".to_owned()))?;
    let (kind_raw, after_kind) = rest
        .split_once('/')
        .ok_or_else(|| PanomError::Config("Geçersiz otpauth URI yapısı".to_owned()))?;
    if !kind_raw.eq_ignore_ascii_case("totp") {
        return Err(PanomError::Config(format!(
            "Yalnızca TOTP hesapları desteklenir (gelen: {kind_raw})"
        )));
    }
    let (label_raw, query_raw) = after_kind
        .split_once('?')
        .ok_or_else(|| PanomError::Config("otpauth URI parametreleri eksik".to_owned()))?;
    let label_dec = percent_decode(label_raw);
    let (mut issuer, mut account_name) = if let Some((iss, acc)) = label_dec.split_once(':') {
        (iss.trim().to_owned(), acc.trim().to_owned())
    } else {
        (String::new(), label_dec.trim().to_owned())
    };

    let mut secret_raw: Option<Zeroizing<String>> = None;
    let mut alg = TotpAlgorithm::Sha1;
    let mut digits = 6_u8;
    let mut period = 30_u32;

    for pair in query_raw.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = percent_decode(v.trim());
        match key.as_str() {
            "secret" => {
                let normalized: String = val
                    .chars()
                    .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
                    .collect::<String>()
                    .to_ascii_uppercase();
                let _ = decode_base32(&normalized)?;
                secret_raw = Some(Zeroizing::new(normalized));
            }
            "issuer" if !val.trim().is_empty() => {
                val.trim().clone_into(&mut issuer);
            }
            "algorithm" => {
                alg = TotpAlgorithm::parse_strict(&val)?;
            }
            "digits" => {
                digits = match val.trim() {
                    "8" => 8,
                    "6" | "" => 6,
                    other => {
                        return Err(PanomError::Config(format!(
                            "Desteklenmeyen TOTP hane sayısı: {other}"
                        )));
                    }
                };
            }
            "period" => {
                period = match val.trim() {
                    "60" => 60,
                    "30" | "" => 30,
                    other => {
                        return Err(PanomError::Config(format!(
                            "Desteklenmeyen TOTP periyodu: {other} sn"
                        )));
                    }
                };
            }
            _ => {}
        }
    }

    let secret_base32 =
        secret_raw.ok_or_else(|| PanomError::Config("otpauth URI içinde `secret` bulunamadı".to_owned()))?;
    if issuer.is_empty() {
        issuer = if account_name.is_empty() {
            "2FA Hesap".to_owned()
        } else {
            account_name.clone()
        };
    }
    if account_name.is_empty() {
        account_name.clone_from(&issuer);
    }

    Ok(ParsedTotpAccount {
        issuer,
        account_name,
        secret_base32,
        algorithm: alg,
        digits,
        period,
    })
}

fn read_varint(buf: &[u8], pos: &mut usize) -> PanomResult<u64> {
    let mut res = 0_u64;
    let mut shift = 0_u32;
    while *pos < buf.len() {
        let b = buf[*pos];
        *pos += 1;
        res |= u64::from(b & 0x7f) << shift;
        if (b & 0x80) == 0 {
            return Ok(res);
        }
        shift += 7;
        if shift >= 64 {
            break;
        }
    }
    Err(PanomError::Config("Bozuk Protobuf varint verisi".to_owned()))
}

fn read_bytes<'a>(buf: &'a [u8], pos: &mut usize) -> PanomResult<&'a [u8]> {
    let len = usize::try_from(read_varint(buf, pos)?)
        .map_err(|_| PanomError::Config("Protobuf uzunluk taşması".to_owned()))?;
    let end = pos
        .checked_add(len)
        .filter(|e| *e <= buf.len())
        .ok_or_else(|| PanomError::Config("Kesik Protobuf bloğu".to_owned()))?;
    let slice = &buf[*pos..end];
    *pos = end;
    Ok(slice)
}

fn skip_pb_field(buf: &[u8], pos: &mut usize, wire_type: u64) -> PanomResult<()> {
    match wire_type {
        0 => {
            let _ = read_varint(buf, pos)?;
            Ok(())
        }
        1 => {
            let next = pos.checked_add(8).filter(|e| *e <= buf.len())
                .ok_or_else(|| PanomError::Config("Kesik PB fixed64".to_owned()))?;
            *pos = next;
            Ok(())
        }
        2 => {
            let _ = read_bytes(buf, pos)?;
            Ok(())
        }
        5 => {
            let next = pos.checked_add(4).filter(|e| *e <= buf.len())
                .ok_or_else(|| PanomError::Config("Kesik PB fixed32".to_owned()))?;
            *pos = next;
            Ok(())
        }
        _ => Err(PanomError::Config("Desteklenmeyen Protobuf alan tipi".to_owned())),
    }
}

fn parse_migration_otp_param(msg: &[u8]) -> PanomResult<Option<ParsedTotpAccount>> {
    let mut pos = 0_usize;
    let mut secret_bytes: Option<Zeroizing<Vec<u8>>> = None;
    let mut name = String::new();
    let mut issuer = String::new();
    let mut alg = TotpAlgorithm::Sha1;
    let mut digits = 6_u8;
    let mut is_totp = true;

    while pos < msg.len() {
        let tag = read_varint(msg, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 0x07;
        match (field, wire) {
            (1, 2) => {
                secret_bytes = Some(Zeroizing::new(read_bytes(msg, &mut pos)?.to_vec()));
            }
            (2, 2) => {
                name = String::from_utf8_lossy(read_bytes(msg, &mut pos)?).into_owned();
            }
            (3, 2) => {
                issuer = String::from_utf8_lossy(read_bytes(msg, &mut pos)?).into_owned();
            }
            (4, 0) => {
                alg = match read_varint(msg, &mut pos)? {
                    2 => TotpAlgorithm::Sha256,
                    3 => TotpAlgorithm::Sha512,
                    4 => {
                        return Err(PanomError::Config(
                            "Google Migration MD5 algoritması güvenlik gereği reddedildi".to_owned(),
                        ));
                    }
                    _ => TotpAlgorithm::Sha1,
                };
            }
            (5, 0) => {
                digits = if read_varint(msg, &mut pos)? == 2 { 8 } else { 6 };
            }
            (6, 0) => {
                let otp_type = read_varint(msg, &mut pos)?;
                // 0 = unspecified, 1 = HOTP, 2 = TOTP
                if otp_type == 1 {
                    is_totp = false;
                }
            }
            (_, w) => skip_pb_field(msg, &mut pos, w)?,
        }
    }

    if !is_totp {
        return Ok(None);
    }
    let Some(raw_sec) = secret_bytes.filter(|b| !b.is_empty()) else {
        return Ok(None);
    };
    let secret_base32 = encode_base32(&raw_sec);
    let (clean_issuer, clean_acc) = if issuer.trim().is_empty() {
        if let Some((i, a)) = name.split_once(':') {
            (i.trim().to_owned(), a.trim().to_owned())
        } else {
            (name.trim().to_owned(), name.trim().to_owned())
        }
    } else {
        (issuer.trim().to_owned(), name.trim().to_owned())
    };
    Ok(Some(ParsedTotpAccount {
        issuer: if clean_issuer.is_empty() {
            "Google Auth".to_owned()
        } else {
            clean_issuer
        },
        account_name: if clean_acc.is_empty() {
            "Hesap".to_owned()
        } else {
            clean_acc
        },
        secret_base32,
        algorithm: alg,
        digits,
        period: 30,
    }))
}

/// Decodes Google Authenticator bulk export (`otpauth-migration://offline?data=...`)
/// with zero protobuf crates.
pub fn parse_otpauth_migration_uri(raw: &str) -> PanomResult<Vec<ParsedTotpAccount>> {
    let trimmed = raw.trim();
    let rest = strip_ascii_prefix(trimmed, "otpauth-migration://")
        .ok_or_else(|| PanomError::Config("Geçersiz otpauth-migration:// öneki".to_owned()))?;
    let (_, query) = rest
        .split_once('?')
        .ok_or_else(|| PanomError::Config("Migration URI içinde sorgu bulunamadı".to_owned()))?;
    let data_enc = query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("data"))
        .map(|(_, v)| percent_decode_strict(v.trim()))
        .ok_or_else(|| PanomError::Config("Migration URI `data=` parametresi eksik".to_owned()))?;

    let payload = decode_base64_flex(&data_enc)?;
    let mut pos = 0_usize;
    let mut accounts = Vec::new();
    while pos < payload.len() {
        let tag = read_varint(&payload, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 0x07;
        if field == 1 && wire == 2 {
            let chunk = read_bytes(&payload, &mut pos)?;
            if let Some(acc) = parse_migration_otp_param(chunk)? {
                accounts.push(acc);
            }
        } else {
            skip_pb_field(&payload, &mut pos, wire)?;
        }
    }

    if accounts.is_empty() {
        return Err(PanomError::Config(
            "Google Authenticator dışa aktarma içinde TOTP hesabı bulunamadı".to_owned(),
        ));
    }
    Ok(accounts)
}

/// Parses `otpauth://`, `otpauth-migration://`, multi-line URIs, or a raw Base32 secret.
pub fn parse_totp_import_input(
    raw: &str,
    fallback_issuer: Option<&str>,
    fallback_account: Option<&str>,
) -> PanomResult<Vec<ParsedTotpAccount>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PanomError::Config("TOTP içe aktarma metni boş".to_owned()));
    }

    let mut out = Vec::new();
    for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if strip_ascii_prefix(line, "otpauth-migration://").is_some() {
            out.extend(parse_otpauth_migration_uri(line)?);
        } else if strip_ascii_prefix(line, "otpauth://").is_some() {
            out.push(parse_otpauth_uri(line)?);
        }
    }
    if !out.is_empty() {
        return Ok(out);
    }

    // Fallback: manual Base32 secret entry
    let normalized: String = trimmed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .collect::<String>()
        .to_ascii_uppercase();
    if normalized.len() < 8 {
        return Err(PanomError::Config(
            "Base32 TOTP gizli anahtarı çok kısa (en az 8 karakter)".to_owned(),
        ));
    }
    let _ = decode_base32(&normalized)?;
    let iss = fallback_issuer
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Özel 2FA")
        .to_owned();
    let acc = fallback_account
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Hesap")
        .to_owned();
    Ok(vec![ParsedTotpAccount {
        issuer: iss,
        account_name: acc,
        secret_base32: Zeroizing::new(normalized),
        algorithm: TotpAlgorithm::Sha1,
        digits: 6,
        period: 30,
    }])
}
