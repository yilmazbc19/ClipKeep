use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::crypto::{
    DecodedTunnelFrame, decode_room_key_32, decrypt_e2ee_payload, encode_base64url,
    encrypt_e2ee_payload, generate_room_material, open_tunnel_wire_frame, seal_tunnel_wire_frame,
};
use super::hlc::{AntiEchoGuard, ConflictOutcome, HlcClock, HlcStamp, ReplayWindowGuard, resolve_block_conflict};
use super::pairing::{encode_qr_modules, generate_qr_svg, parse_pairing_input, scan_pairing_qr_from_image_bytes};
use super::transport::TransportStatus;
use super::winhttp::{parse_sse_frame_lines, parse_url_parts};
use super::{SyncConfig, SyncManager};
use crate::paths::AppPaths;
use crate::storage::{StorageEngine, SyncTransportKind, UpsertSyncPeerInput};

#[test]
fn android_e2ee_aes_gcm_roundtrip_aad_strict_and_envelope_work() {
    let (session_id, key, key_b64) = generate_room_material().expect("room material");
    assert_eq!(decode_room_key_32(&key_b64).expect("decode").as_ref(), key.as_ref());

    let msg = r#"{"t":"req","id":"abc123def456","m":"POST","p":"/api/phone-clipboard","body":"Merhaba 👋"}"#;
    let wire = seal_tunnel_wire_frame(&key, &session_id, msg, None).expect("seal");
    let decoded = open_tunnel_wire_frame(&key, &session_id, &wire)
        .expect("open")
        .expect("decrypted");

    match decoded {
        DecodedTunnelFrame::Decrypted { payload_json, .. } => {
            assert_eq!(payload_json.as_str(), msg);
        }
        other => panic!("expected Decrypted frame, got {other:?}"),
    }

    // Wrong AAD (different session_id) MUST fail GCM authentication
    assert!(open_tunnel_wire_frame(&key, "wrong-session-id-123", &wire).is_err());

    // Tampered ciphertext MUST fail GCM authentication
    let (iv, ct) = encrypt_e2ee_payload(&key, &session_id, "GizliIBAN").expect("enc");
    let mut ct_bytes = super::crypto::decode_base64url(&ct).expect("b64");
    ct_bytes[0] ^= 0xFF;
    let bad_ct = encode_base64url(&ct_bytes);
    assert!(decrypt_e2ee_payload(&key, &session_id, &iv, &bad_ct).is_err());

    // Worker peer_status control frame decodes properly
    let status_frame = r#"{"type":"peer_status","hosts":1,"clients":2,"hostOffline":false}"#;
    match open_tunnel_wire_frame(&key, &session_id, status_frame)
        .expect("status")
        .expect("some")
    {
        DecodedTunnelFrame::PeerStatus {
            hosts,
            clients,
            host_offline,
        } => {
            assert_eq!(hosts, 1);
            assert_eq!(clients, 2);
            assert!(!host_offline);
        }
        other => panic!("expected PeerStatus, got {other:?}"),
    }
}

#[test]
fn hlc_clock_monotonicity_conflict_resolution_anti_echo_and_replay_work() {
    let clk = HlcClock::new("pc-01".to_owned());
    let s1 = clk.tick(1000);
    let s2 = clk.tick(1000);
    assert!(s2 > s1);
    assert_eq!(s2.logical, 1);

    let remote_ahead = HlcStamp {
        physical_ms: 2500,
        logical: 4,
        node_id: "phone-01".to_owned(),
    };
    let merged = clk.receive(&remote_ahead, 2000);
    assert_eq!(merged.physical_ms, 2500);
    assert_eq!(merged.logical, 5);
    let roundtrip = HlcStamp::parse_wire(&merged.to_wire()).expect("parse wire");
    assert_eq!(roundtrip, merged);

    // Concurrent dirty local + newer remote preserves local backup
    let out = resolve_block_conflict(
        Some(&s1.to_wire()),
        "Yerel duzenleme",
        &remote_ahead.to_wire(),
        "Telefondan gelen",
        true,
    );
    assert_eq!(
        out,
        ConflictOutcome::AcceptRemote {
            conflict_backup: Some("Yerel duzenleme".to_owned()),
        }
    );

    let guard = AntiEchoGuard::new(Duration::from_secs(5));
    guard.record_text("TR33 0006");
    assert!(guard.should_suppress_echo("TR33 0006"));
    assert!(!guard.should_suppress_echo("TR99 0000"));

    let replay = ReplayWindowGuard::new(64);
    assert!(replay.accept_once("ev-1"));
    assert!(!replay.accept_once("ev-1"));
    assert!(replay.accept_once("ev-2"));
}

#[test]
fn pairing_parser_and_zero_crate_qr_svg_roundtrip_via_totp_decoder() {
    let (_sid, _key, key_b64) = generate_room_material().expect("key");
    let bridge_url = format!("https://panom-bridge.example.workers.dev/b/RoomId_1234567890#k={key_b64}");

    let parsed = parse_pairing_input(&bridge_url).expect("parse cloud");
    assert_eq!(parsed.transport_kind, SyncTransportKind::CloudflareWs);
    assert_eq!(
        parsed.endpoint_url,
        "https://panom-bridge.example.workers.dev/b/RoomId_1234567890"
    );
    assert_eq!(parsed.room_id.as_deref(), Some("RoomId_1234567890"));
    assert_eq!(
        parsed.room_key_b64url.as_deref().map(String::as_str),
        Some(key_b64.as_str())
    );

    let lan_8443 = parse_pairing_input("http://192.168.1.45:8443?pin=654321").expect("lan 8443");
    assert_eq!(lan_8443.transport_kind, SyncTransportKind::LanPortal);
    assert_eq!(lan_8443.endpoint_url, "http://192.168.1.45:8443");
    assert_eq!(lan_8443.pin.as_deref().map(String::as_str), Some("654321"));

    let mesh_8765 = parse_pairing_input("192.168.1.45:8765?pin=112233").expect("lan 8765");
    assert_eq!(mesh_8765.transport_kind, SyncTransportKind::LanMesh);
    assert_eq!(mesh_8765.endpoint_url, "http://192.168.1.45:8765");

    // Generate QR matrix -> render crisp luma8 bitmap + SVG -> decode back with Panom's own pure-Rust QR decoder!
    let target_text = "http://192.168.1.50:8443?pin=492817";
    let mods = encode_qr_modules(target_text).expect("qr modules");
    let svg = generate_qr_svg(target_text).expect("qr svg");
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("fill=\"#000000\""));

    let scale = 6_usize;
    let margin = 4_usize;
    let dim = (mods.len() + margin * 2) * scale;
    let mut luma = vec![255_u8; dim * dim];
    for (r, row) in mods.iter().enumerate() {
        for (c, &dark) in row.iter().enumerate() {
            if dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let py = (r + margin) * scale + dy;
                        let px = (c + margin) * scale + dx;
                        luma[py * dim + px] = 0;
                    }
                }
            }
        }
    }
    let dim_u32 = u32::try_from(dim).expect("dim");
    let decoded = crate::totp::decode_qr_luma8(dim_u32, dim_u32, &luma)
        .expect("pure-rust decoder must decode our generated pairing QR cleanly");
    assert_eq!(decoded, target_text);

    // High-capacity Version 14/15 QR roundtrip (420 bytes -> 16-bit byte count indicator)
    let long_payload = "https://panom.example.com/share?".to_owned() + &"a1b2c3d4e5".repeat(38);
    assert!(long_payload.len() > 350 && long_payload.len() <= 520);
    let long_mods = encode_qr_modules(&long_payload).expect("v14 qr modules");
    let l_dim = (long_mods.len() + margin * 2) * scale;
    let mut l_luma = vec![255_u8; l_dim * l_dim];
    for (r, row) in long_mods.iter().enumerate() {
        for (c, &dark) in row.iter().enumerate() {
            if dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let py = (r + margin) * scale + dy;
                        let px = (c + margin) * scale + dx;
                        l_luma[py * l_dim + px] = 0;
                    }
                }
            }
        }
    }
    let l_dim_u32 = u32::try_from(l_dim).expect("l_dim");
    let long_decoded = crate::totp::decode_qr_luma8(l_dim_u32, l_dim_u32, &l_luma)
        .expect("decoder must handle high-capacity V14/V15 QR cleanly");
    assert_eq!(long_decoded, long_payload);

    // Also verify PNG encode -> WIC decode -> scan_pairing_qr_from_image_bytes path on Windows
    #[cfg(target_os = "windows")]
    {
        let mut bgra = vec![255_u8; dim * dim * 4];
        for (idx, &lv) in luma.iter().enumerate() {
            bgra[idx * 4] = lv;
            bgra[idx * 4 + 1] = lv;
            bgra[idx * 4 + 2] = lv;
            bgra[idx * 4 + 3] = 255;
        }
        let png = crate::clipboard_monitor::wic_codec::encode_bgra_to_png(
            &bgra,
            dim_u32,
            dim_u32,
        )
        .expect("encode png");
        let parsed_img = scan_pairing_qr_from_image_bytes(&png).expect("scan png qr");
        assert_eq!(parsed_img.endpoint_url, "http://192.168.1.50:8443");
        assert_eq!(parsed_img.pin.as_deref().map(String::as_str), Some("492817"));
    }
}

#[test]
fn migration_v7_sync_peers_encrypted_secrets_vault_gate_and_oplog_work() {
    let dir = std::env::temp_dir().join(format!("panom_sync_v7_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));
    assert!(storage.diagnostics().schema_version >= 7);

    storage
        .setup_vault("Sifrem123456!SyncV7")
        .expect("setup vault");

    let (_sid, _k, key_b64) = generate_room_material().expect("key");
    let vault_peer_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "Gizli Telefon".to_owned(),
            transport_kind: SyncTransportKind::CloudflareWs,
            endpoint_url: "https://bridge.example/b/RoomSecret12345".to_owned(),
            fallback_url: None,
            room_id: Some("RoomSecret12345".to_owned()),
            protect_with_vault: true,
            auto_connect: true,
            room_key_b64url: Some(key_b64.clone()),
            pin: Some("123456".to_owned()),
            session_token: None,
        })
        .expect("insert vault peer");

    let op_id = storage
        .enqueue_sync_oplog(
            Some(&vault_peer_id),
            "note_block",
            "blk-1",
            "upsert",
            "0000001765000000:0000:pc-test",
            r#"{"text":"Gizli HLC delta"}"#,
            false,
        )
        .expect("enqueue oplog");
    assert_eq!(storage.pending_sync_oplog_count().expect("cnt"), 1);
    let pending = storage.list_pending_sync_oplog(10).expect("list pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, op_id);

    storage.mark_sync_oplog_synced(&[op_id]).expect("mark synced");
    assert_eq!(storage.pending_sync_oplog_count().expect("cnt after"), 0);

    // Secrets readable when vault unlocked, refused when locked
    let loaded = storage
        .load_peer_secrets(&vault_peer_id)
        .expect("load unlocked")
        .expect("some");
    assert_eq!(loaded.room_key_b64url.as_deref(), Some(key_b64.as_str()));

    storage.lock_vault();
    assert!(storage.load_peer_secrets(&vault_peer_id).is_err());
    let listed = storage.list_sync_peers().expect("list locked");
    assert_eq!(listed.len(), 1);
    assert!(listed[0].needs_unlock);

    // Boot auto-connect with locked peer must keep zero active threads/connections
    let mgr = SyncManager::new(SyncConfig::default());
    mgr.boot_auto_connect(None, &storage);
    assert_eq!(mgr.telemetry(Some(&storage)).status, TransportStatus::Disconnected);

    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn real_loopback_http_pin_auth_sse_stream_and_push_work_end_to_end() {
    // Mock an authentic Android LanPortalServer endpoint on localhost TCP (`POST /api/auth/pin`,
    // `GET /api/live-clipboard`, `GET /api/events` SSE `clipboard_live`, `POST /api/phone-clipboard`).
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let pushed_to_phone = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let pushed_srv = Arc::clone(&pushed_to_phone);

    let srv_handle = thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let pushed_inner = Arc::clone(&pushed_srv);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    return;
                }
                let mut content_len = 0_usize;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0_u8; content_len];
                if content_len > 0 {
                    use std::io::Read as _;
                    let _ = reader.read_exact(&mut body);
                }

                if req_line.starts_with("POST /api/auth/pin ") {
                    let json = r#"{"ok":true,"token":"tok_abc123","remainingSeconds":900}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: lan_sid=sid_xyz789; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /api/live-clipboard ") {
                    let json = r#"{"text":"İlk Canlı Klip","sourceApp":"WhatsApp","timestamp":1765432100000,"noteId":7}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /api/events") {
                    let sse = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n\
                               event: clipboard_live\ndata: {\"noteId\":99,\"text\":\"OTP: 849201\",\"sourceApp\":\"SMS\",\"timestamp\":1765432200000}\n\n";
                    let _ = stream.write_all(sse.as_bytes());
                    let _ = stream.flush();
                    thread::sleep(Duration::from_millis(250));
                } else if req_line.starts_with("POST /api/phone-clipboard ") {
                    pushed_inner
                        .lock()
                        .expect("pushed lock")
                        .push(String::from_utf8_lossy(&body).into_owned());
                    let ok = r#"{"ok":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        ok.len(),
                        ok
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("panom_sync_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));

    let peer_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "Test Android".to_owned(),
            transport_kind: SyncTransportKind::LanPortal,
            endpoint_url: format!("http://127.0.0.1:{port}"),
            fallback_url: None,
            room_id: None,
            protect_with_vault: false,
            auto_connect: false,
            room_key_b64url: None,
            pin: Some("123456".to_owned()),
            session_token: None,
        })
        .expect("insert peer");

    let mgr = SyncManager::new(SyncConfig::default());
    let tel = mgr.connect_peer(&peer_id, &storage, None).expect("connect lan");
    assert_eq!(tel.status, TransportStatus::ConnectedLan);

    // Wait briefly for SSE `clipboard_live` OTP event to arrive
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if mgr.telemetry(Some(&storage)).received_clipboard_count >= 2 {
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    let snap = mgr.telemetry(Some(&storage));
    let handoff = snap.latest_handoff.expect("handoff must exist");
    // `849201` must be auto-masked as sensitive 6-digit OTP!
    assert!(handoff.is_sensitive);
    assert!(handoff.text_preview.contains("Gizli pano"));
    let (plain, sens, _) = mgr.take_handoff_plaintext().expect("ram handoff");
    assert!(sens);
    assert_eq!(plain.as_str(), "OTP: 849201");

    // Push from Windows -> Android loopback
    mgr.push_to_phone("PC'den selam", false, None, Some(&storage), None)
        .expect("push to phone");
    let pushed = pushed_to_phone.lock().expect("pushed lock");
    assert_eq!(pushed.len(), 1);
    assert!(pushed[0].contains("PC'den selam"));
    drop(pushed);

    // Vault lock / clear_sensitive_session wipes RAM handoff cleanly
    mgr.clear_sensitive_session();
    assert!(mgr.take_handoff_plaintext().is_none());
    mgr.disconnect();

    let _ = srv_handle.join();
    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = parse_url_parts("https://example.com/b/Room123456789012").expect("url parts");
    assert!(parse_sse_frame_lines("event: clipboard_live\ndata: {\"text\":\"a\"}").is_some());
}

#[cfg(target_os = "windows")]
fn test_sha1_rfc6455_accept(sec_ws_key: &str) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut msg = format!("{sec_ws_key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").into_bytes();
    let bit_len = (msg.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut hash = [
        0x6745_2301_u32,
        0xEFCD_AB89_u32,
        0x98BA_DCFE_u32,
        0x1032_5476_u32,
        0xC3D2_E1F0_u32,
    ];
    for chunk in msg.as_chunks::<64>().0 {
        let mut words = [0_u32; 80];
        for (idx, bytes) in chunk.as_chunks::<4>().0.iter().enumerate() {
            words[idx] = u32::from_be_bytes(*bytes);
        }
        for idx in 16..80 {
            words[idx] =
                (words[idx - 3] ^ words[idx - 8] ^ words[idx - 14] ^ words[idx - 16]).rotate_left(1);
        }
        let [mut reg_a, mut reg_b, mut reg_c, mut reg_d, mut reg_e] = hash;
        for (idx, &word) in words.iter().enumerate() {
            let (fn_val, round_k) = match idx {
                0..=19 => ((reg_b & reg_c) | ((!reg_b) & reg_d), 0x5A82_7999_u32),
                20..=39 => (reg_b ^ reg_c ^ reg_d, 0x6ED9_EBA1_u32),
                40..=59 => ((reg_b & reg_c) | (reg_b & reg_d) | (reg_c & reg_d), 0x8F1B_BCDC_u32),
                _ => (reg_b ^ reg_c ^ reg_d, 0xCA62_C1D6_u32),
            };
            let temp = reg_a
                .rotate_left(5)
                .wrapping_add(fn_val)
                .wrapping_add(reg_e)
                .wrapping_add(round_k)
                .wrapping_add(word);
            reg_e = reg_d;
            reg_d = reg_c;
            reg_c = reg_b.rotate_left(30);
            reg_b = reg_a;
            reg_a = temp;
        }
        hash[0] = hash[0].wrapping_add(reg_a);
        hash[1] = hash[1].wrapping_add(reg_b);
        hash[2] = hash[2].wrapping_add(reg_c);
        hash[3] = hash[3].wrapping_add(reg_d);
        hash[4] = hash[4].wrapping_add(reg_e);
    }
    let mut digest = [0_u8; 20];
    for (idx, word) in hash.iter().enumerate() {
        digest[idx * 4..idx * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    let mut out = String::new();
    for tri in digest.chunks(3) {
        let b0 = u32::from(tri[0]);
        let b1 = if tri.len() > 1 { u32::from(tri[1]) } else { 0 };
        let b2 = if tri.len() > 2 { u32::from(tri[2]) } else { 0 };
        let comb = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((comb >> 18) & 0x3F) as usize] as char);
        out.push(TBL[((comb >> 12) & 0x3F) as usize] as char);
        out.push(if tri.len() > 1 {
            TBL[((comb >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if tri.len() > 2 {
            TBL[(comb & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(target_os = "windows")]
fn ws_write_server_text_frame(stream: &mut std::net::TcpStream, text: &str) -> std::io::Result<()> {
    let payload = text.as_bytes();
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x81);
    if payload.len() < 126 {
        frame.push(u8::try_from(payload.len()).unwrap_or(0));
    } else if u16::try_from(payload.len()).is_ok() {
        frame.push(126);
        let len16 = u16::try_from(payload.len()).unwrap_or(0);
        frame.extend_from_slice(&len16.to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

#[cfg(target_os = "windows")]
fn ws_read_client_text_frame(stream: &mut std::net::TcpStream) -> std::io::Result<Option<(u8, String)>> {
    use std::io::Read as _;
    let mut hdr = [0_u8; 2];
    if stream.read_exact(&mut hdr).is_err() {
        return Ok(None);
    }
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = u64::from(hdr[1] & 0x7F);
    if len == 126 {
        let mut ext = [0_u8; 2];
        stream.read_exact(&mut ext)?;
        len = u64::from(u16::from_be_bytes(ext));
    } else if len == 127 {
        let mut ext = [0_u8; 8];
        stream.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext);
    }
    let mask = if masked {
        let mut m = [0_u8; 4];
        stream.read_exact(&mut m)?;
        m
    } else {
        [0; 4]
    };
    let len_usize = usize::try_from(len).unwrap_or(0);
    let mut payload = vec![0_u8; len_usize];
    if len_usize > 0 {
        stream.read_exact(&mut payload)?;
    }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Ok(Some((opcode, String::from_utf8_lossy(&payload).into_owned())))
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn real_loopback_lan_401_reauth_split_utf8_push_false_queue_vault_and_oplog() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind 401 loopback");
    let port = listener.local_addr().expect("addr").port();
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let live_calls = Arc::new(AtomicUsize::new(0));
    let push_calls = Arc::new(AtomicUsize::new(0));
    let pushed_queue = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

    let auth_c = Arc::clone(&auth_calls);
    let live_c = Arc::clone(&live_calls);
    let push_c = Arc::clone(&push_calls);
    let pq_c = Arc::clone(&pushed_queue);

    let srv = thread::spawn(move || {
        for _ in 0..9 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let auth_inner = Arc::clone(&auth_c);
            let live_inner = Arc::clone(&live_c);
            let push_inner = Arc::clone(&push_c);
            let pq_inner = Arc::clone(&pq_c);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    return;
                }
                let mut content_len = 0_usize;
                let mut auth_hdr = String::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        } else if k.trim().eq_ignore_ascii_case("authorization") {
                            auth_hdr = v.trim().to_owned();
                        }
                    }
                }
                let mut body = vec![0_u8; content_len];
                if content_len > 0 {
                    use std::io::Read as _;
                    let _ = reader.read_exact(&mut body);
                }

                if req_line.starts_with("POST /api/auth/pin ") {
                    auth_inner.fetch_add(1, Ordering::AcqRel);
                    let json = r#"{"ok":true,"token":"fresh_tok_401","remainingSeconds":600}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /api/live-clipboard ") {
                    let call_no = live_inner.fetch_add(1, Ordering::AcqRel);
                    if call_no == 0 || !auth_hdr.contains("fresh_tok_401") {
                        let body_401 = r#"{"ok":false,"error":"expired"}"#;
                        let resp = format!(
                            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body_401.len(),
                            body_401
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    } else {
                        let json = r#"{"text":"Kurtarılan Klip","sourceApp":"Notes","timestamp":1765432100000,"noteId":1}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            json.len(),
                            json
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                } else if req_line.starts_with("GET /api/events") {
                    let hdrs = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n";
                    let _ = stream.write_all(hdrs);
                    let _ = stream.flush();
                    // Split multi-byte UTF-8 "ÇÖĞÜİŞ" right inside a codepoint across TCP chunks
                    let payload = "event: clipboard_live\ndata: {\"noteId\":5,\"text\":\"Türkçe: ÇÖĞÜİŞ\",\"sourceApp\":\"Test\",\"timestamp\":1765432500000}\n\n".as_bytes();
                    let split_at = payload
                        .windows(2)
                        .position(|w| w[0] == 0xC3 && w[1] == 0x87)
                        .map_or(payload.len() / 2, |p| p + 1);
                    let _ = stream.write_all(&payload[..split_at]);
                    let _ = stream.flush();
                    thread::sleep(Duration::from_millis(25));
                    let _ = stream.write_all(&payload[split_at..]);
                    let _ = stream.flush();
                    thread::sleep(Duration::from_millis(350));
                } else if req_line.starts_with("POST /api/phone-clipboard ") {
                    let c = push_inner.fetch_add(1, Ordering::AcqRel);
                    let json = if c == 0 {
                        r#"{"ok":false,"error":"rejected"}"#
                    } else {
                        r#"{"ok":true}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("POST /api/vault/unlock ") {
                    let json = r#"{"ok":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /api/queue ") {
                    let json = r#"["Kuyruk-1","Kuyruk-2"]"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("POST /api/queue ") {
                    pq_inner
                        .lock()
                        .expect("pq")
                        .push(String::from_utf8_lossy(&body).into_owned());
                    let json = r#"{"ok":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("panom_sync_401_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));

    let peer_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "Reauth Pixel".to_owned(),
            transport_kind: SyncTransportKind::LanPortal,
            endpoint_url: format!("http://127.0.0.1:{port}"),
            fallback_url: None,
            room_id: None,
            protect_with_vault: false,
            auto_connect: false,
            room_key_b64url: None,
            pin: Some("123456".to_owned()),
            session_token: Some("stale_expired_token".to_owned()),
        })
        .expect("insert peer");

    let mgr = SyncManager::new(SyncConfig {
        auto_sync_clipboard: true,
        auto_reconnect: false,
        ..SyncConfig::default()
    });
    mgr.connect_peer(&peer_id, &storage, None).expect("401 reauth must succeed");
    assert_eq!(auth_calls.load(Ordering::Acquire), 1);

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if mgr.telemetry(Some(&storage)).received_clipboard_count >= 2 {
            break;
        }
        thread::sleep(Duration::from_millis(30));
    }
    let (plain, _, _) = mgr.take_handoff_plaintext().expect("split utf8 handoff");
    assert_eq!(plain.as_str(), "Türkçe: ÇÖĞÜİŞ");

    // 1st push returns {"ok":false} -> must return Err!
    assert!(
        mgr.push_to_phone("İlk Deneme", false, None, Some(&storage), None)
            .is_err()
    );
    // AntiEcho suppresses repeating incoming text ("Türkçe: ÇÖĞÜİŞ")
    mgr.notify_local_clipboard_change("Türkçe: ÇÖĞÜİŞ", false, false, Some(&storage), None);
    assert_eq!(push_calls.load(Ordering::Acquire), 1);
    // Genuine new local clip sends via auto_sync_clipboard (2nd POST -> {"ok":true}) asynchronously
    mgr.notify_local_clipboard_change("Yeni Yerel Pano", false, false, Some(&storage), None);
    let push_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < push_deadline {
        if push_calls.load(Ordering::Acquire) >= 2 {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(push_calls.load(Ordering::Acquire) >= 2);

    assert!(mgr.unlock_remote_vault("123456", None).expect("unlock"));
    let q = mgr.fetch_remote_queue().expect("queue");
    assert_eq!(q, vec!["Kuyruk-1", "Kuyruk-2"]);
    mgr.push_queue_to_phone(&["A".to_owned(), "B".to_owned()])
        .expect("push queue");
    let pq_guard = pushed_queue.lock().expect("pq");
    assert_eq!(pq_guard.len(), 1);
    assert!(pq_guard[0].contains("\"texts\"") && pq_guard[0].contains("FIFO"));
    drop(pq_guard);

    mgr.clear_all_on_panic_or_restore();
    assert_eq!(mgr.telemetry(Some(&storage)).status, TransportStatus::Disconnected);
    assert!(mgr.take_handoff_plaintext().is_none());

    let _ = srv.join();
    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn real_loopback_local_http_sync_8765_mesh_auth_sse_and_copy_work() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mesh");
    let port = listener.local_addr().expect("addr").port();
    let copied = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let copied_c = Arc::clone(&copied);

    let srv = thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let cp = Arc::clone(&copied_c);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    return;
                }
                let mut content_len = 0_usize;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0_u8; content_len];
                if content_len > 0 {
                    use std::io::Read as _;
                    let _ = reader.read_exact(&mut body);
                }
                if req_line.starts_with("POST /auth ") {
                    let json = r#"{"token":"mesh_tok_8765"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /events") {
                    let sse = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n\
                               event: clipboard\ndata: {\"text\":\"Mesh Pano Mesajı\",\"sender\":\"PixelMesh\",\"isSensitive\":false,\"timestamp\":1765432600000}\n\n";
                    let _ = stream.write_all(sse.as_bytes());
                    let _ = stream.flush();
                    thread::sleep(Duration::from_millis(250));
                } else if req_line.starts_with("POST /copy ") {
                    cp.lock()
                        .expect("cp")
                        .push(String::from_utf8_lossy(&body).into_owned());
                    let json = r#"{"ok":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        json.len(),
                        json
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("panom_mesh_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));

    let peer_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "Mesh Pixel".to_owned(),
            transport_kind: SyncTransportKind::LanMesh,
            endpoint_url: format!("http://127.0.0.1:{port}"),
            fallback_url: None,
            room_id: None,
            protect_with_vault: false,
            auto_connect: false,
            room_key_b64url: None,
            pin: Some("112233".to_owned()),
            session_token: None,
        })
        .expect("insert mesh");

    let mgr = SyncManager::new(SyncConfig {
        auto_reconnect: false,
        ..SyncConfig::default()
    });
    let tel = mgr.connect_peer(&peer_id, &storage, None).expect("connect mesh");
    assert_eq!(tel.status, TransportStatus::ConnectedLan);

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if mgr.telemetry(Some(&storage)).received_clipboard_count >= 1 {
            break;
        }
        thread::sleep(Duration::from_millis(30));
    }
    let (plain, sens, _) = mgr.take_handoff_plaintext().expect("mesh handoff");
    assert!(!sens);
    assert_eq!(plain.as_str(), "Mesh Pano Mesajı");

    mgr.push_to_phone("Mesh Out", false, None, Some(&storage), None)
        .expect("push mesh");
    assert_eq!(copied.lock().expect("cp").len(), 1);
    mgr.disconnect();

    let _ = srv.join();
    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn real_loopback_rfc6455_cloudflare_ws_e2ee_sse_and_rpc_work_end_to_end() {
    let (room_id, room_key, key_b64) = generate_room_material().expect("room material");
    let room_id_srv = room_id.clone();

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ws");
    let port = listener.local_addr().expect("addr").port();
    let pushed_rpc = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let pushed_rpc_srv = Arc::clone(&pushed_rpc);

    let srv_trace = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let srv_trace_c = Arc::clone(&srv_trace);
    let srv = thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            srv_trace_c.lock().expect("trace").push("accept failed".to_owned());
            return;
        };
        let _ = stream.set_nodelay(true);
        let mut req_buf = Vec::<u8>::with_capacity(1024);
        {
            use std::io::Read as _;
            let mut b = [0_u8; 1];
            while stream.read_exact(&mut b).is_ok() {
                req_buf.push(b[0]);
                if req_buf.ends_with(b"\r\n\r\n") || req_buf.len() >= 8192 {
                    break;
                }
            }
        }
        let req_text = String::from_utf8_lossy(&req_buf);
        let mut ws_key = String::new();
        for line in req_text.lines() {
            if let Some((k, v)) = line.split_once(':')
                && k.trim().eq_ignore_ascii_case("sec-websocket-key")
            {
                ws_key = v.trim().to_owned();
            }
        }
        let accept = test_sha1_rfc6455_accept(&ws_key);
        let upgrade_resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(upgrade_resp.as_bytes()).expect("101");
        stream.flush().expect("flush 101");

        // Send peer_status online=1
        let status = r#"{"type":"peer_status","hosts":1,"clients":1,"hostOffline":false}"#;
        ws_write_server_text_frame(&mut stream, status).expect("send peer_status");

        // Send encrypted E2EE SSE clipboard_live frame
        let sse_inner = serde_json::json!({
            "t": "sse",
            "ev": "clipboard_live",
            "d": serde_json::json!({
                "noteId": 21,
                "text": "E2EE Tünel Notu",
                "sourceApp": "CloudPhone",
                "timestamp": 1_765_432_800_000_i64
            }).to_string()
        })
        .to_string();
        let sse_wire = seal_tunnel_wire_frame(&room_key, &room_id_srv, &sse_inner, None)
            .expect("seal sse");
        ws_write_server_text_frame(&mut stream, &sse_wire).expect("send e2ee sse");

        // Wait for outgoing client E2EE RPC frames, decrypt, record, and return encrypted res
        loop {
            match ws_read_client_text_frame(&mut stream) {
                Ok(Some((opcode, text))) => {
                    srv_trace_c.lock().expect("trace").push(format!("rx op={opcode} len={}", text.len()));
                    if opcode == 0x8 {
                        break;
                    }
                    if opcode != 0x1 {
                        continue;
                    }
                    if let Ok(Some(DecodedTunnelFrame::Decrypted { payload_json, .. })) =
                        open_tunnel_wire_frame(&room_key, &room_id_srv, &text)
                    {
                        let path = serde_json::from_str::<serde_json::Value>(&payload_json)
                            .ok()
                            .and_then(|v| v.get("p").and_then(serde_json::Value::as_str).map(ToOwned::to_owned))
                            .unwrap_or_default();
                        let req_id = serde_json::from_str::<serde_json::Value>(&payload_json)
                            .ok()
                            .and_then(|v| v.get("id").and_then(serde_json::Value::as_str).map(ToOwned::to_owned));
                        if path == "/api/phone-clipboard" {
                            pushed_rpc_srv
                                .lock()
                                .expect("rpc lock")
                                .push(payload_json.as_str().to_owned());
                        }
                        if let Some(req_id) = req_id {
                            let body_json = if path == "/api/live-clipboard" {
                                r#"{"text":""}"#
                            } else {
                                r#"{"ok":true}"#
                            };
                            let res_inner = serde_json::json!({
                                "t": "res",
                                "id": req_id,
                                "st": 200,
                                "body": body_json,
                            })
                            .to_string();
                            let res_wire =
                                seal_tunnel_wire_frame(&room_key, &room_id_srv, &res_inner, None)
                                    .expect("seal res");
                            ws_write_server_text_frame(&mut stream, &res_wire).expect("send res");
                        }
                    }
                }
                Ok(None) => {
                    srv_trace_c.lock().expect("trace").push("rx eof".to_owned());
                    break;
                }
                Err(e) => {
                    srv_trace_c.lock().expect("trace").push(format!("rx err={e}"));
                    break;
                }
            }
        }
    });

    let dir = std::env::temp_dir().join(format!("panom_ws_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));

    let peer_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "E2EE Tunnel".to_owned(),
            transport_kind: SyncTransportKind::CloudflareWs,
            endpoint_url: format!("http://127.0.0.1:{port}/b/{room_id}"),
            fallback_url: None,
            room_id: Some(room_id),
            protect_with_vault: false,
            auto_connect: false,
            room_key_b64url: Some(key_b64),
            pin: None,
            session_token: None,
        })
        .expect("insert ws peer");

    let mgr = SyncManager::new(SyncConfig {
        auto_reconnect: false,
        ..SyncConfig::default()
    });
    let tel = mgr.connect_peer(&peer_id, &storage, None).expect("connect ws");
    assert!(
        matches!(tel.status, TransportStatus::Connecting | TransportStatus::ConnectedCloud),
        "unexpected initial WS status: {:?}",
        tel.status
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let cur = mgr.telemetry(Some(&storage));
        if cur.received_clipboard_count >= 1
            && cur.hosts_online >= 1
            && cur.status == TransportStatus::ConnectedCloud
        {
            break;
        }
        thread::sleep(Duration::from_millis(30));
    }
    let snap = mgr.telemetry(Some(&storage));
    assert_eq!(snap.status, TransportStatus::ConnectedCloud);
    assert_eq!(snap.hosts_online, 1);
    let (plain, _, _) = mgr.take_handoff_plaintext().expect("ws handoff");
    assert_eq!(plain.as_str(), "E2EE Tünel Notu");

    mgr.push_to_phone("Bulut RPC Mesaj", false, None, Some(&storage), None)
        .unwrap_or_else(|e| {
            thread::sleep(Duration::from_millis(50));
            panic!(
                "push over e2ee ws rpc: {e:?}; trace={:?}; tel={:?}",
                srv_trace.lock().expect("trace"),
                mgr.telemetry(Some(&storage))
            )
        });
    let rpc_list = pushed_rpc.lock().expect("rpc lock");
    assert_eq!(rpc_list.len(), 1);
    assert!(rpc_list[0].contains("/api/phone-clipboard"));
    assert!(rpc_list[0].contains("Bulut RPC Mesaj"));
    drop(rpc_list);

    mgr.disconnect();
    let _ = srv.join();
    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn f13_audit_protocol_hlc_sensitivity_and_mesh_401_regressions() {
    use super::looks_sensitive_clipboard;
    use crate::storage::UpsertNoteInput;

    // 1. G3: Classifier-backed sensitive clipboard detection covers IBAN, JWT, and 8-digit OTP
    assert!(looks_sensitive_clipboard("TR330006100519786457841326"));
    assert!(looks_sensitive_clipboard("12345678"));
    assert!(looks_sensitive_clipboard(
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjMifQ.sig"
    ));

    // 2. B1 + C2: Real SQLite note block HLC conflict + [Çakışma Yedeği] + Android {"note": ...} upsert
    let dir = std::env::temp_dir().join(format!("panom_f13_audit_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));
    let mgr = SyncManager::new(SyncConfig::default());

    let nid = storage
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "Audit Notu".to_owned(),
            category: "Genel".to_owned(),
            is_locked: false,
            target_domains: Vec::new(),
            tags: Vec::new(),
        })
        .expect("note");
    let bid = storage
        .create_note_block(&nid, "Audit Notu", "text", None, "Yerel Taslak", false)
        .expect("block");
    let future_hlc = HlcStamp {
        physical_ms: 9_999_999_999_000,
        logical: 1,
        node_id: "phone-1".to_owned(),
    }
    .to_wire();
    mgr.handle_incoming_sse_event(
        "Pixel",
        "note_upsert",
        &serde_json::json!({
            "hlc": future_hlc,
            "blockId": bid,
            "body": "Uzak Güncelleme"
        })
        .to_string(),
        Some(&storage),
        None,
    );
    let blocks = storage.read_note_blocks(&nid).expect("blocks");
    assert_eq!(blocks.len(), 2, "must update remote and preserve [Çakışma Yedeği]");
    assert_eq!(blocks[0].content, "Uzak Güncelleme");
    assert_eq!(blocks[1].content, "Yerel Taslak");
    assert_eq!(blocks[1].label.as_deref(), Some("Çakışma Yedeği"));

    // Android {"note": {...}} SSE creates mirrored local note
    mgr.handle_incoming_sse_event(
        "Pixel",
        "note_upsert",
        &serde_json::json!({
            "note": {
                "id": 77,
                "title": "Mobil Not",
                "body": "Telefondan İçerik",
                "isVault": false
            }
        })
        .to_string(),
        Some(&storage),
        None,
    );
    let android_blk = storage
        .read_note_block_for_sync("android-blk-77")
        .expect("read android")
        .expect("exists");
    assert_eq!(android_blk.0, "Telefondan İçerik");

    // 3. C1 + C3: unlock_remote_vault sends `"password"` and fetch_remote_queue resolves IDs via /api/state
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind portal");
    let port = listener.local_addr().expect("addr").port();
    let unlock_bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let ub_srv = Arc::clone(&unlock_bodies);
    let srv = thread::spawn(move || {
        for _ in 0..6 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let ub = Arc::clone(&ub_srv);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    return;
                }
                let mut clen = 0_usize;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        clen = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0_u8; clen];
                if clen > 0 {
                    use std::io::Read as _;
                    let _ = reader.read_exact(&mut body);
                }
                let resp_json = if req_line.starts_with("POST /api/auth/pin ") {
                    r#"{"ok":true,"token":"t1"}"#.to_owned()
                } else if req_line.starts_with("GET /api/live-clipboard ") {
                    r#"{"text":""}"#.to_owned()
                } else if req_line.starts_with("GET /api/events") {
                    let hdr = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
                    let _ = stream.write_all(hdr);
                    thread::sleep(Duration::from_millis(250));
                    return;
                } else if req_line.starts_with("POST /api/vault/unlock ") {
                    ub.lock()
                        .expect("ub")
                        .push(String::from_utf8_lossy(&body).into_owned());
                    r#"{"ok":true,"vaultUnlocked":true}"#.to_owned()
                } else if req_line.starts_with("GET /api/queue ") {
                    r#"{"ok":true,"ids":[12]}"#.to_owned()
                } else if req_line.starts_with("GET /api/state ") {
                    r#"{"notes":[{"id":12,"title":"Toplantı","body":"https://panom.app","categoryId":1,"categoryName":"Genel","workspaceId":"default","isPinned":false,"isFavorite":false,"isVault":false,"locked":false,"isDeleted":false,"updatedAt":1,"sourceAppName":"Notes"}],"categories":[],"vaultUnlocked":true,"remainingSeconds":600,"clientIp":"127.0.0.1","activeSseClients":1}"#.to_owned()
                } else {
                    r#"{"ok":true}"#.to_owned()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_json.len(),
                    resp_json
                );
                let _ = stream.write_all(resp.as_bytes());
            });
        }
    });

    let peer_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "Android Contract".to_owned(),
            transport_kind: SyncTransportKind::LanPortal,
            endpoint_url: format!("http://127.0.0.1:{port}"),
            fallback_url: None,
            room_id: None,
            protect_with_vault: false,
            auto_connect: false,
            room_key_b64url: None,
            pin: Some("123456".to_owned()),
            session_token: None,
        })
        .expect("peer");
    mgr.connect_peer(&peer_id, &storage, None).expect("connect");
    assert!(mgr.unlock_remote_vault("998877", None).expect("unlock"));
    let ub_guard = unlock_bodies.lock().expect("ub");
    assert!(ub_guard[0].contains("\"password\":\"998877\""));
    drop(ub_guard);

    let resolved_q = mgr.fetch_remote_queue().expect("queue");
    assert_eq!(resolved_q, vec!["Toplantı — https://panom.app"]);
    mgr.disconnect();
    let _ = srv.join();

    // 4. B4: LanMesh 8765 re-authenticates on 401 during /copy push
    let mesh_listener = TcpListener::bind("127.0.0.1:0").expect("bind mesh 401");
    let mesh_port = mesh_listener.local_addr().expect("addr").port();
    let mesh_copy_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mc_srv = Arc::clone(&mesh_copy_calls);
    let mesh_srv = thread::spawn(move || {
        for _ in 0..5 {
            let Ok((mut stream, _)) = mesh_listener.accept() else {
                break;
            };
            let mc = Arc::clone(&mc_srv);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    return;
                }
                let mut clen = 0_usize;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        clen = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0_u8; clen];
                if clen > 0 {
                    use std::io::Read as _;
                    let _ = reader.read_exact(&mut body);
                }
                if req_line.starts_with("POST /auth ") {
                    let j = r#"{"token":"mesh_fresh"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        j.len(),
                        j
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else if req_line.starts_with("GET /events") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n",
                    );
                    thread::sleep(Duration::from_millis(250));
                } else if req_line.starts_with("POST /copy ") {
                    let n = mc.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    let (st, j) = if n == 0 {
                        ("401 Unauthorized", r#"{"ok":false}"#)
                    } else {
                        ("200 OK", r#"{"ok":true}"#)
                    };
                    let resp = format!(
                        "HTTP/1.1 {st}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{j}",
                        j.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
        }
    });
    let mesh_id = storage
        .upsert_sync_peer(&UpsertSyncPeerInput {
            id: None,
            name: "Mesh 401".to_owned(),
            transport_kind: SyncTransportKind::LanMesh,
            endpoint_url: format!("http://127.0.0.1:{mesh_port}"),
            fallback_url: None,
            room_id: None,
            protect_with_vault: false,
            auto_connect: false,
            room_key_b64url: None,
            pin: Some("112233".to_owned()),
            session_token: None,
        })
        .expect("mesh peer");
    mgr.connect_peer(&mesh_id, &storage, None)
        .expect("connect mesh");
    mgr.push_to_phone("Mesh Refresh Test", false, None, Some(&storage), None)
        .expect("401 copy refresh succeeds");
    assert_eq!(
        mesh_copy_calls.load(std::sync::atomic::Ordering::Acquire),
        2
    );
    mgr.disconnect();
    let _ = mesh_srv.join();
    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
