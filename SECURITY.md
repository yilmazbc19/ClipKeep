# Security Policy

Security and local privacy are core design principles of **ClipKeep**.

## Reporting a Vulnerability

**Please do NOT report security vulnerabilities through public GitHub Issues.**

Instead, please report them privately using GitHub Security Advisories:
- https://github.com/yilmazbc19/ClipKeep/security/advisories/new

Include as much detail as possible (Windows build, ClipKeep version, reproduction steps, affected module such as `storage`, `clipboard_monitor`, `sync`, or `popup_win32`, and potential impact). Please avoid sharing real personal vault keys or database files.

## Cryptographic & Local Isolation Summary

- **Encryption at Rest:** Local SQLite records use `AES-256-GCM-SIV` with `Argon2` key derivation, `BLAKE3` indexing, Windows `DPAPI` key wrapping, and `zeroize` memory wiping.
- **Clipboard Hygiene:** Honors Windows/password-manager privacy markers (`ExcludeClipboardContentFromMonitor`, `CanIncludeInClipboardHistory`) and supports sensitive auto-expiration and Burn-After-Paste.
- **No Outbound Telemetry:** ClipKeep runs locally without cloud accounts or analytics servers.

## Supported Versions

Only the latest tagged release on the `main` branch receives security updates.
