# ClipKeep

**Fast, local-first Windows clipboard manager, encrypted notes vault, offline OCR & smart paste studio — built with Rust, Win32 APIs, Tauri v2, and SolidJS.**

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![CI](https://github.com/yilmazbc19/ClipKeep/actions/workflows/ci.yml/badge.svg)](https://github.com/yilmazbc19/ClipKeep/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yilmazbc19/ClipKeep?label=Download)](https://github.com/yilmazbc19/ClipKeep/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6.svg)](#download--install)

ClipKeep replaces basic clipboard history tools with a privacy-hardened, ultra-responsive desktop workspace. Keep your recent copies, structured multi-field templates (logins, IBANs, API keys, checklists), offline 2FA codes, and quick text transforms one hotkey away — **100% locally on your device, with zero cloud telemetry.**

---

## Why ClipKeep?

| Feature | ClipKeep | Windows `Win+V` | Ditto | CopyQ |
| :--- | :---: | :---: | :---: | :---: |
| **Zero-focus floating popup (`WS_EX_NOACTIVATE`)** | ✅ Yes | ✅ Yes | ⚠️ Partial | ❌ Steals focus by default |
| **Local AES-256-GCM-SIV encrypted vault** | ✅ Yes (Argon2 + DPAPI) | ❌ Plain / Cloud sync | ⚠️ Optional SQLCipher | ❌ Plaintext storage |
| **Structured multi-field notes & forms** | ✅ Yes (`Tab` Queue + UIA) | ❌ No | ❌ Single clips only | ⚠️ Tabs + scripting |
| **Built-in offline 2FA (TOTP) authenticator** | ✅ Yes (burn-after-paste) | ❌ No | ❌ No | ❌ No |
| **Offline screen & image OCR (`Windows.Media.Ocr`)** | ✅ Native & offline | ❌ No | ❌ No | ❌ Needs external plugin |
| **Image blur/mosaic redaction & cropping** | ✅ Built-in | ❌ No | ❌ No | ❌ No |
| **Password-manager incognito suppression** | ✅ Native Windows markers | ✅ Native | ⚠️ Manual rules | ⚠️ Manual rules |
| **24 Themes + 13 UI Languages** | ✅ Yes | ❌ System only | ⚠️ Basic skins | ✅ Custom CSS |
| **Open Source License** | ✅ GPLv3 | ❌ Proprietary | ✅ GPLv3 | ✅ GPLv3 |

---

## Download & Install

Grab the latest pre-built Windows binaries from **[GitHub Releases](https://github.com/yilmazbc19/ClipKeep/releases/latest)**:

- **`ClipKeep-Setup.exe`** — Standard Windows installer
- **`ClipKeep-Portable.zip`** — Standalone portable build (`portable.flag` stores all encrypted data beside the `.exe`)
- **`SHA256SUMS.txt`** — Checksums to verify file integrity before running:
  ```powershell
  Get-FileHash .\ClipKeep-Setup.exe -Algorithm SHA256
  ```

> **Windows SmartScreen note:** Unsigned open-source binaries may show a Windows SmartScreen prompt until Authenticode signing is added. Every release is compiled directly on GitHub Actions from [`.github/workflows/release.yml`](.github/workflows/release.yml), or you can [build from source](#build-from-source) yourself.

---

## Screenshots

### Mini Pano — Floating Zero-Activation Quick Overlay
Instant caret-anchored popup (`WS_EX_NOACTIVATE`) that pastes directly into your active app without stealing focus, featuring 1–9 slot hotkeys, live drag-and-drop note reordering, 1-click **Stay Open** sticky mode, inline quick-note creation (`+ Not`), inline quick-edit, note filters, and privacy blur toggle.

![ClipKeep Mini Pano](docs/screenshots/mini-pano.png)

### Ana Pano (Studio) — Full Workspace & Vault Manager
Manage categorized notes with multi-type blocks (`Text`, `Secret`, `URL`, `IBAN`, `Todo`), inspect clipboard history, run offline OCR, decode/share QR codes, manage 2FA TOTP secrets, and switch between **24 themes (12 color palettes × Light/Dark)**.

![ClipKeep Studio (Ana Pano)](docs/screenshots/ana-pano.png)

---

## Key Features

### Clipboard History & Smart Recognition
- **Rich Capture Engine:** Captures text, images (native WIC PNG/DIB thumbnails), file lists (`HDROP`), and HTML tables.
- **Smart Filters & Semantic Chips:** One-click filters for `All`, `Pinned`, `Finance` (IBAN/card detection), `Files`, `Links`, `Images`, and `TOTP`.
- **Developer & Office Helpers:** Inline JSON/SQL conversion from copied tables, HEX ↔ RGB color swatches, local JWT inspection, Cron expression preview, RegEx tester, phone/IBAN formatting, and unit/currency-style calculator (`=`) in search.
- **Image Redaction & Cropping:** Blur/mosaic sensitive regions or crop captured screenshots directly before pasting or saving.

### Zero-Focus Floating Mini Pano
- **`WS_EX_NOACTIVATE` Precision:** Click to paste straight into editors, browsers, or terminals without losing focus.
- **Stay Open (Sticky Mode):** Pin Mini Pano on screen when filling multi-field forms sequentially; `Esc` closes anytime.
- **Interactive Expanded Cards:** Expand any multi-block note right inside the card to paste a single field, copy without pasting, toggle `todo` checkboxes, or temporarily peek masked secrets.
- **Fast Creation & Inline Edit:** Create categorized, tagged, domain-bound, pinned, or vault-locked notes from the header bar (`+ Not`) or edit existing unlocked notes inline (`+ Add Field`, `Ctrl+Enter` to save).
- **Drag-and-Drop Organization:** Reorder notes live inside folders with smooth pointer dragging or drop clipboard items onto folder chips.
- **Slash Commands (`/`):** Instant actions for `/link`, `/resim`, `/sabit`, `/sifre`, `/todo`, `/2fa`, `/iban`, `/dosya`, `/ocr`, `/qr`, `/form`, `/renk`, `/not`, `/tema`, `/gizle`, `/studio`.

### Security, Encryption & Privacy Shield
- **Local Authenticated Encryption:** Encrypted SQLite storage using **AES-256-GCM-SIV**, **Argon2** key derivation, **BLAKE3** indexing, and Windows **DPAPI** key wrapping with `zeroize` memory wiping.
- **Granular Locks:** Lock entire folders, individual notes, or single secret blocks inside a note; supports Vault recovery keys, auto-lock on idle, and automatic vault locking when meeting apps are active.
- **Clipboard Hygiene & Incognito Guard:** Respects Windows/password-manager privacy markers (`ExcludeClipboardContentFromMonitor`, `CanIncludeInClipboardHistory`), supports Burn-After-Paste OTP wiping, and auto-expires sensitive clips.
- **Privacy Blur & Capture Shield:** Instant blur overlay (`Alt+B` / `/gizle` / footer eye button) + OS capture protection options.

### Productivity & Automation
- **Smart Form Fill & Tab Queue HUD:** Fill multi-field web/desktop forms sequentially via `Tab` chains or UI Automation field matching.
- **Snippets & Dynamic Templates:** Expand `;trigger` snippets with variables (`{{date}}`, `{{uuid}}`, `{{clipboard}}`, interactive `{{girdi:...}}` prompts).
- **Offline Windows OCR & QR Suite:** Snip screen regions or copied images using native `Windows.Media.Ocr`, extract structured entities, generate QR SVGs, or decode QR credentials (`Wi-Fi`, `otpauth://`).
- **Built-In 2FA (TOTP):** Encrypted offline authenticator with context-aware site matching and live countdowns.
- **24 Themes & 13 Languages:** 12 curated color palettes (`Sapphire`, `Emerald`, `Amethyst`, `Amber`, `Rose`, `Cyan`, `Slate`, `Nord`, `Obsidian AMOLED`, `Arctic Aurora`, `Coral Sunset`, `Soft Lavender`) × Light/Dark modes and full UI localization (`en`, `tr`, `de`, `fr`, `es`, `it`, `pt`, `ru`, `zh`, `ar`, `hi`, `ja`, `ko`).

---

## Tech Stack

- **Backend & OS Integration:** Rust (Edition 2024), Tauri v2, Windows Win32 & WinRT APIs (`UI Automation`, `SendInput`, `DPAPI`, `WIC`, `Windows.Media.Ocr`), `rusqlite` (SQLite WAL), `aes-gcm-siv`, `argon2`, `blake3`, `zeroize`
- **Frontend:** SolidJS, TypeScript, CSS custom-property theme engine
- **Tooling & QA:** Biome, Vitest (`jsdom`), Cargo Clippy (`-D warnings`), GitHub Actions CI & Windows Release workflows

---

## Build From Source

### Prerequisites (Windows 10 / 11)
- [Node.js](https://nodejs.org/) 20+ & [pnpm](https://pnpm.io/) 10+
- [Rust toolchain](https://rustup.rs/) (MSVC target)
- [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) (pre-installed on Windows 11)
- Visual Studio C++ Build Tools (Desktop development with C++)

### Development & Verification

```powershell
# Install frontend dependencies
pnpm install

# Run Tauri desktop app in development mode
pnpm tauri dev

# Run full verification checks
pnpm run lint
pnpm run typecheck
pnpm build
pnpm test
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1
```

### Build Installer / Portable Binary

```powershell
# Build NSIS installer (.exe)
pnpm tauri build --bundles nsis

# Or build standalone portable executable
pnpm tauri build --no-bundle
```

---

## Security & Contributing

- **Security:** ClipKeep runs 100% locally with zero telemetry. Never share vault bugs publicly — see [SECURITY.md](SECURITY.md).
- **Contributing:** PRs, bug reports, and UI translations (13 locales) are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
- **License:** Licensed under the **GNU General Public License v3.0** (`GPL-3.0-only`) — see [LICENSE](LICENSE). Anyone is free to use, study, modify, and share ClipKeep; derivative distributions must remain open source under GPLv3.
