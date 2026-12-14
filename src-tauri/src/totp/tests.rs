use super::crypto_hmac::{TotpAlgorithm, decode_base32, generate_totp};
use super::qr::{decode_qr_luma8, encode_test_qr_luma8};
use super::uri::{parse_otpauth_migration_uri, parse_otpauth_uri, parse_totp_import_input};
use super::{decode_qr_totp_from_bgra, decode_qr_totp_from_image_bytes};

#[test]
fn rfc_6238_appendix_b_vectors_match_sha1_sha256_sha512() {
    // RFC 6238 Appendix B exact ASCII secrets
    let sec_20 = b"12345678901234567890";
    let sec_32 = b"12345678901234567890123456789012";
    let sec_64 = b"1234567890123456789012345678901234567890123456789012345678901234";

    let vectors: &[(i64, TotpAlgorithm, &[u8], &str)] = &[
        (59, TotpAlgorithm::Sha1, sec_20, "94287082"),
        (59, TotpAlgorithm::Sha256, sec_32, "46119246"),
        (59, TotpAlgorithm::Sha512, sec_64, "90693936"),
        (1_111_111_109, TotpAlgorithm::Sha1, sec_20, "07081804"),
        (1_111_111_109, TotpAlgorithm::Sha256, sec_32, "68084774"),
        (1_111_111_109, TotpAlgorithm::Sha512, sec_64, "25091201"),
        (1_234_567_890, TotpAlgorithm::Sha1, sec_20, "89005924"),
        (1_234_567_890, TotpAlgorithm::Sha256, sec_32, "91819424"),
        (1_234_567_890, TotpAlgorithm::Sha512, sec_64, "93441116"),
        (2_000_000_000, TotpAlgorithm::Sha1, sec_20, "69279037"),
        (2_000_000_000, TotpAlgorithm::Sha256, sec_32, "90698825"),
        (2_000_000_000, TotpAlgorithm::Sha512, sec_64, "38618901"),
    ];

    for &(ts, alg, sec, expected_8) in vectors {
        let out = generate_totp(sec, alg, 8, 30, ts, 0).expect("totp ok");
        assert_eq!(out.code, expected_8, "RFC 6238 mismatch ts={ts} alg={alg:?}");
        assert_eq!(out.period, 30);
    }

    // Verify next_code + remaining countdown at ts=58 (2s left in 30s window)
    let edge = generate_totp(sec_20, TotpAlgorithm::Sha1, 8, 30, 58, 0).expect("edge");
    assert_eq!(edge.remaining_secs, 2);
    assert_eq!(edge.code, "94287082");
    let step2 = generate_totp(sec_20, TotpAlgorithm::Sha1, 8, 30, 60, 0).expect("step2");
    assert_eq!(edge.next_code, step2.code);
}

#[test]
fn otpauth_and_google_migration_uris_parse_cleanly() {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let uri = "otpauth://totp/GitHub:ali%40panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=GitHub&algorithm=SHA256&digits=6&period=30";
    let parsed = parse_otpauth_uri(uri).expect("parse otpauth");
    assert_eq!(parsed.issuer, "GitHub");
    assert_eq!(parsed.account_name, "ali@panom.tr");
    assert_eq!(&*parsed.secret_base32, "JBSWY3DPEHPK3PXP");
    assert_eq!(parsed.algorithm, TotpAlgorithm::Sha256);
    assert_eq!(parsed.digits, 6);
    assert_eq!(parsed.period, 30);

    // Construct real Google Authenticator protobuf MigrationPayload:
    // field 1 (OtpParameters, wire 2): secret="Hello!" (6B), name="test@example.com", issuer="Acme", alg=1(SHA1), digits=1(6), type=2(TOTP)
    let mut param = Vec::new();
    param.extend_from_slice(&[0x0a, 6]);
    param.extend_from_slice(b"Hello!");
    param.extend_from_slice(&[0x12, 16]);
    param.extend_from_slice(b"test@example.com");
    param.extend_from_slice(&[0x1a, 4]);
    param.extend_from_slice(b"Acme");
    param.extend_from_slice(&[0x20, 1, 0x28, 1, 0x30, 2]);

    let mut payload = vec![0x0a, u8::try_from(param.len()).expect("param len")];
    payload.extend_from_slice(&param);
    // Base64 encode manually via URL-safe alphabet
    let mut b64 = String::new();
    for chunk in payload.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let v = (b0 << 16) | (b1 << 8) | b2;
        b64.push(char::from(B64[((v >> 18) & 63) as usize]));
        b64.push(char::from(B64[((v >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            b64.push(char::from(B64[((v >> 6) & 63) as usize]));
        }
        if chunk.len() > 2 {
            b64.push(char::from(B64[(v & 63) as usize]));
        }
    }
    let mig_uri = format!("otpauth-migration://offline?data={b64}");
    let accounts = parse_otpauth_migration_uri(&mig_uri).expect("parse google migration");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].issuer, "Acme");
    assert_eq!(accounts[0].account_name, "test@example.com");
    assert_eq!(
        &*decode_base32(&accounts[0].secret_base32).expect("b32"),
        b"Hello!"
    );

    let manual = parse_totp_import_input("jbsw y3dp ehpk 3pxp", Some("Cloudflare"), Some("ops@panom.tr"))
        .expect("manual base32");
    assert_eq!(manual[0].issuer, "Cloudflare");
    assert_eq!(&*manual[0].secret_base32, "JBSWY3DPEHPK3PXP");
}

#[test]
fn pure_rust_qr_and_wic_png_roundtrip_decode_totp_cleanly() {
    use crate::clipboard_monitor::wic_codec::encode_bgra_to_png;

    let uri = "otpauth://totp/Panom:ali@panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=Panom";
    let (w, h, mut luma) = encode_test_qr_luma8(uri, 5);
    // Inject a few pixel noise bits to exercise Reed-Solomon error correction
    let mid = ((h / 2) * w + (w / 2)) as usize;
    luma[mid] ^= 0xff;
    luma[mid + 1] ^= 0xff;

    let decoded_raw = decode_qr_luma8(w, h, &luma).expect("qr decode");
    assert_eq!(decoded_raw, uri);

    // Inverted dark-mode QR test
    let inverted: Vec<u8> = luma.iter().map(|&p| 255 - p).collect();
    assert_eq!(decode_qr_luma8(w, h, &inverted).expect("inverted qr"), uri);

    // Real Windows WIC PNG roundtrip -> TOTP import
    let mut bgra = Vec::with_capacity(luma.len() * 4);
    for &p in &luma {
        bgra.extend_from_slice(&[p, p, p, 255]);
    }
    let png = encode_bgra_to_png(&bgra, w, h).expect("wic png encode");
    let imported = decode_qr_totp_from_image_bytes(&png).expect("wic -> qr -> totp");
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].issuer, "Panom");
    assert_eq!(&*imported[0].secret_base32, "JBSWY3DPEHPK3PXP");
}

#[test]
fn migration_uri_preserves_literal_plus_and_adaptive_qr_handles_uneven_lighting() {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    // 1. Construct protobuf migration payload containing bytes that encode to `+` in Base64
    // Header takes 4 bytes (0x0a, len, 0x0a, secret_len), so secret[2] starts at % 3 == 0: 0xf8 >> 2 = 62 ('+')
    let secret = [0x49_u8, 0x96, 0xf8, 0xfb, 0x02, 0xd2, 0x11, 0x22, 0x33, 0x44];
    let name = b"PlusIssuer:user@panom.tr";
    let issuer = b"PlusIssuer";
    let mut otp_params = Vec::new();
    otp_params.push(0x0a);
    otp_params.push(u8::try_from(secret.len()).expect("secret len"));
    otp_params.extend_from_slice(&secret);
    otp_params.push(0x12);
    otp_params.push(u8::try_from(name.len()).expect("name len"));
    otp_params.extend_from_slice(name);
    otp_params.push(0x1a);
    otp_params.push(u8::try_from(issuer.len()).expect("issuer len"));
    otp_params.extend_from_slice(issuer);
    otp_params.extend_from_slice(&[0x20, 0x01, 0x28, 0x01, 0x30, 0x02]);

    let mut payload = Vec::new();
    payload.push(0x0a);
    payload.push(u8::try_from(otp_params.len()).expect("params len"));
    payload.extend_from_slice(&otp_params);

    let mut b64 = String::new();
    for chunk in payload.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        b64.push(B64[((n >> 18) & 63) as usize] as char);
        b64.push(B64[((n >> 12) & 63) as usize] as char);
        b64.push(if chunk.len() > 1 { B64[((n >> 6) & 63) as usize] as char } else { '=' });
        b64.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    assert!(b64.contains('+'), "expected '+' in test base64 payload: {b64}");

    let mig_uri = format!("OTPAUTH-MIGRATION://offline?data={b64}");
    let parsed = parse_totp_import_input(&mig_uri, None, None)
        .expect("migration URI with literal '+' should parse");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].issuer, "PlusIssuer");

    // 2. Non-uniform gradient illumination over QR image (breaks global Otsu, solved by adaptive threshold)
    let uri = "otpauth://totp/Adaptive:test@panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=Adaptive";
    let (w, h, luma) = encode_test_qr_luma8(uri, 4);
    let mut uneven = Vec::with_capacity(luma.len());
    let w_denom = w.max(1);
    for y in 0..h {
        for x in 0..w {
            let p = u32::from(luma[(y * w + x) as usize]);
            let pct = 28 + (72 * x) / w_denom;
            let val = ((p * pct) / 100).min(255);
            uneven.push(u8::try_from(val).expect("luma byte"));
        }
    }
    let decoded = decode_qr_luma8(w, h, &uneven).expect("adaptive QR decode");
    assert_eq!(decoded, uri);
}

#[test]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn qr_version_7_to_10_multiblock_rs_and_perspective_alignment_decode() {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut payload = Vec::new();
    for (issuer, acc, sec) in [
        (b"GitHubProductionCorp".as_slice(), b"engineering-lead@panom-enterprise.com.tr".as_slice(), [0x11_u8; 20]),
        (b"GarantiBBVAKurumsal".as_slice(), b"finance-treasury-ops@panom-enterprise.com.tr".as_slice(), [0x22_u8; 20]),
    ] {
        let mut p = Vec::new();
        p.push(0x0a);
        p.push(u8::try_from(sec.len()).expect("sec"));
        p.extend_from_slice(&sec);
        p.push(0x12);
        p.push(u8::try_from(acc.len()).expect("acc"));
        p.extend_from_slice(acc);
        p.push(0x1a);
        p.push(u8::try_from(issuer.len()).expect("iss"));
        p.extend_from_slice(issuer);
        p.extend_from_slice(&[0x20, 0x01, 0x28, 0x01, 0x30, 0x02]);
        payload.push(0x0a);
        payload.push(u8::try_from(p.len()).expect("p len"));
        payload.extend_from_slice(&p);
    }

    let mut b64 = String::new();
    for chunk in payload.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        b64.push(B64[((n >> 18) & 63) as usize] as char);
        b64.push(B64[((n >> 12) & 63) as usize] as char);
        b64.push(if chunk.len() > 1 { B64[((n >> 6) & 63) as usize] as char } else { '=' });
        b64.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    let uri = format!("otpauth-migration://offline?data={b64}");
    assert!(uri.len() >= 190, "expected V8-V10 payload len, got {}", uri.len());

    // Generates Version >= 8 QR with 18-bit BCH version info and multi-block RS G1+G2 interleaving
    let (w, h, luma) = encode_test_qr_luma8(&uri, 4);
    assert!(w >= (4 * 8 + 17 + 8) * 4, "expected Version >= 8 QR image width, got {w}");
    assert_eq!(decode_qr_luma8(w, h, &luma).expect("unwarped V8+ decode"), uri);

    // Apply real projective pinhole camera perspective warp to exercise 4-point homography via alignment pattern
    let wf = f64::from(w);
    let hf = f64::from(h);
    let mut warped = vec![255_u8; luma.len()];
    for y in 0..h {
        let ny = f64::from(y) / hf - 0.5;
        for x in 0..w {
            let nx = f64::from(x) / wf - 0.5;
            let dz = 1.0 + 0.07 * nx + 0.05 * ny;
            let sx = ((0.5 + nx / dz) * wf).round();
            let sy = ((0.5 + ny / dz) * hf).round();
            if sx >= 0.0 && sy >= 0.0 && sx < wf && sy < hf {
                warped[(y as usize) * (w as usize) + (x as usize)] =
                    luma[(sy as usize) * (w as usize) + (sx as usize)];
            }
        }
    }
    let decoded = decode_qr_luma8(w, h, &warped).expect("V8-V10 perspective QR decode");
    assert_eq!(decoded, uri);

    let parsed = parse_totp_import_input(&decoded, None, None).expect("parse migration accounts");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].issuer, "GitHubProductionCorp");
    assert_eq!(parsed[1].issuer, "GarantiBBVAKurumsal");
}

#[test]
fn bgra_screen_qr_roundtrip_and_bounds_guard() {
    assert!(decode_qr_totp_from_bgra(0, 10, &[]).is_err());
    assert!(decode_qr_totp_from_bgra(10, 10, &[0_u8; 20]).is_err());

    let uri = "otpauth://totp/Panom:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Panom";
    let (w, h, luma) = encode_test_qr_luma8(uri, 4);
    let mut bgra = Vec::with_capacity(luma.len() * 4);
    for px in luma {
        bgra.extend_from_slice(&[px, px, px, 255]);
    }
    let decoded = decode_qr_totp_from_bgra(w, h, &bgra).expect("decode QR from BGRA");
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].issuer, "Panom");
    assert_eq!(decoded[0].account_name, "alice@example.com");
}
