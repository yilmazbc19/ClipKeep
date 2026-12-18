# ClipKeep

**Ultra-fast, local-first Windows clipboard manager, encrypted notes vault, zero-mouse quick launcher, offline OCR & smart paste studio — engineered with Rust, Win32 APIs, Tauri v2, and SolidJS.**

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![CI](https://github.com/yilmazbc19/ClipKeep/actions/workflows/ci.yml/badge.svg)](https://github.com/yilmazbc19/ClipKeep/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yilmazbc19/ClipKeep?label=Download)](https://github.com/yilmazbc19/ClipKeep/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6.svg)](#download--install)

ClipKeep transforms your Windows clipboard from a forgettable single-slot buffer into a **privacy-hardened, keyboard-first productivity powerhouse**. Access recent clips, multi-field templates, logins, IBANs, 2FA codes, offline OCR, and instant text transforms in milliseconds — **100% locally on your machine, with zero cloud telemetry.**

---

## Why ClipKeep?

| Feature | ClipKeep | Windows `Win+V` | Ditto | CopyQ |
| :--- | :---: | :---: | :---: | :---: |
| **Zero-Mouse Keyboard Engine (`Alt+C`)** | ✅ Full (`↑↓←→`, `Tab`, `1–9`, `Alt+1–9`, `F1/F2`) | ⚠️ Arrows + Enter | ⚠️ Basic | ⚠️ Basic |
| **Full Category + Last-Note Memory** | ✅ Frecency + Last-Pasted Note + Window Pos/Size | ❌ No | ❌ No | ❌ No |
| **Nested Subcategories (Infinite Tree)** | ✅ Inline Mini Pano Strip + Studio Tree | ❌ No | ❌ No | ⚠️ Flat tabs |
| **1s Hover 2× Purpose Dock** | ✅ Large Bottom Purpose Summary | ❌ No | ❌ No | ❌ No |
| **Local AES-256-GCM-SIV Encrypted Vault** | ✅ Argon2id + DPAPI + `zeroize` | ❌ Plain / Cloud | ⚠️ Optional SQLCipher | ❌ Plaintext |
| **Multi-Field Notes & Tab Form Fill** | ✅ `Tab` Queue + UI Automation | ❌ No | ❌ Single clips | ⚠️ Scripting |
| **Built-In Offline 2FA (TOTP) Vault** | ✅ Auto-match + Burn-after-paste | ❌ No | ❌ No | ❌ No |
| **Offline Screen & Image OCR** | ✅ Native `Windows.Media.Ocr` | ❌ No | ❌ No | ⚠️ External plugin |
| **One-Click Entity & Text Transforms** | ✅ IBAN / URL / Email / Phone + Case | ❌ No | ❌ No | ⚠️ Custom scripts |
| **Auto-Backup on Every Change (Last 20)** | ✅ OneDrive / Drive / Local + Native Picker | ❌ No | ❌ No | ❌ No |
| **32 Themes + 13 UI Languages** | ✅ 16 Palettes × Dark/Light | ❌ System only | ⚠️ Basic skins | ⚠️ Custom CSS |
| **Open Source License** | ✅ GPLv3 | ❌ Proprietary | ✅ GPLv3 | ✅ GPLv3 |

---

## Real Multi-Theme Screenshots & Live Demo

### Interactive Zero-Mouse Workflow (`Alt+C` Demo)
Watch `Alt+C` open directly on your notes, switch categories with `←→`, jump straight to Clips with `Tab`, expand smart entity & transform chips, and pull up the `F1` Shortcut Guide — all without touching the mouse:

![ClipKeep Zero-Mouse Demo](docs/screenshots/demo.gif)

### Mini Pano — Zero-Mouse Floating Quick Overlay (`Alt+C`)
Opens directly focused on your **most recently used category and last-pasted note** (with a subtle `Last` badge and time-decayed frecency ranking). Navigate notes with `↑↓`, switch categories with `←→`, jump straight to Clips with `Tab`, and paste with `Enter` — without ever touching the mouse.

| Sapphire Dark (Default) | Crimson Velvet Dark + `F1` Shortcut Guide |
| :---: | :---: |
| ![ClipKeep Mini Pano - Sapphire Dark](docs/screenshots/mini-pano.png) | ![ClipKeep Mini Pano - Crimson Velvet](docs/screenshots/mini-pano-crimson.png) |

### Ana Pano (Studio) — Full Workspace, Vault & 32-Theme Engine
Manage categorized multi-block notes, inspect clipboard history, edit/redact images, decode QR codes, manage encrypted 2FA secrets, and customize your workspace with **32 themes (16 curated color palettes × Dark & Light modes)** with live preview.

#### Sapphire Dark Workspace
![ClipKeep Studio - Sapphire Dark](docs/screenshots/ana-pano.png)

#### Arctic Glacier Light Workspace
![ClipKeep Studio - Arctic Glacier Light](docs/screenshots/ana-pano-glacier-light.png)

#### Forest Moss Dark — 16 Color Palettes & Live Theme Preview
![ClipKeep Settings - Forest Moss Dark](docs/screenshots/ana-pano-forest-settings.png)

---

## Every Feature in Detail

### 1. Zero-Mouse Keyboard Engine (`Alt+C`)
Designed for power users who hate reaching for the mouse:
- **Full Memory on Open:** `Alt+C` opens directly on your **last-used category** (or highest time-decayed **frecency** category), automatically highlights the **exact note you last pasted**, and remembers your **window position and size** (`S / M / L` or custom drag) across restarts and updates.
- **Draggable Mini Pano & Persistent Position:** Grab the Mini Pano header to move it anywhere on screen; its position is saved automatically.
- **Nested Subcategories:** Organize categories into multi-level subcategories. Clicking a category in Mini Pano reveals its subcategories right below it, with `+ Subcat.` for instant creation.
- **1-Second Hover Purpose Dock (2× Readability):** Hover over any note for 1 second to display its custom *"What is this for?"* description in large, high-contrast 2× text at the bottom of Mini Pano without cluttering the list.
- **Instant Navigation:**
  - `↑` / `↓` — Move through notes or blocks inside an open note (with smooth auto-scroll).
  - `←` / `→` — Cycle across all note categories and Clips.
  - `Alt+1` – `Alt+9` — Jump directly to any category by position.
  - `Tab` — One-stroke toggle between **Notes ↔ Clips**.
  - `1` – `9` — Instant-paste any of the top 9 visible items without moving selection.
  - `Shift + ↑ / ↓` + `Enter` — Multi-select several notes or clips and paste them joined in one shot.
- **Smart Paste & Multi-Block Power:**
  - `Enter` — Pastes a single-block note immediately, or opens a multi-block note.
  - `Shift+Enter` — Paste as plain text (strips formatting).
  - `Ctrl+Enter` — Paste and automatically press `Enter` (ideal for chat, search bars, and login forms).
  - `Alt+Enter` — Paste **all blocks** of a multi-block note at once without opening it.
  - `Ctrl+Shift+Enter` — Launch **Tab-Chain Form Fill** to sequentially fill multi-field web/desktop forms.
  - `Ctrl+Alt+R` / `Ctrl+Alt+Shift+R` — Repeat your last paste anywhere without even opening Mini Pano (`Shift` forces plain text).
- **Zero-Mouse Management:**
  - `Ctrl+C` — Copy selected note/clip/block to clipboard without pasting or closing.
  - `Space` — Peek/expand locked or long items.
  - `F2` — Open inline quick-edit directly on the selected note or clip.
  - `P` / `Delete` — Pin/unpin or move to trash (with instant Undo bar).
  - `Ctrl+S` / `Ctrl+N` — Save the selected clipboard item directly into your active/last note category.
  - **Type-to-Search & `Esc`:** Start typing any letter immediately to filter (with typo-tolerant fuzzy matching); press `Esc` to clear search and snap right back to the note you were on before searching.
  - `F1` / `?` — Toggle the built-in **Keyboard Shortcut Guide** anytime.

### 2. Intelligent Clipboard Capture, Cleanup & Partial Extraction
- **Rich Capture Engine:** Captures text, images (native WIC PNG/DIB thumbnails), file lists (`HDROP`), and HTML tables (with automatic TSV/Markdown & JSON/SQL conversion).
- **One-Click Entity Extraction:** Expand any text clip to automatically extract clickable **`IBAN`**, **`Link`**, **`Email`**, and **`Phone`** chips — paste just the piece you need from a long email or invoice.
- **Instant Text Transforms:** Apply **`UPPER`**, **`lower`**, **`Title`**, or **`Trim`** transforms directly from expanded clip cards before pasting.
- **Smart Filters & One-Click Hygiene:** Filter clips by `All`, `Pinned`, `Finance`, `Files`, `Links`, `Images`, `Code`, `Numbers`, or `TOTP`, and use **`Clean 24h+`** to sweep unpinned ordinary clips older than 24 hours in one click.
- **Built-In Dev & Office Utilities:** Local JWT decoder, Cron expression explainer, live RegEx tester, HEX ↔ RGB color swatch picker, UTM link stripper, and inline calculator (`=`) in the search bar.

### 3. Structured Notes, Dynamic Templates & `;snippets`
- **Multi-Type Blocks:** Build rich notes with `Text`, `Secret`, `URL`, `IBAN`, and interactive `Todo` checklist blocks.
- **Dynamic Template Chips:** Insert `{{girdi:Name}}` (interactive prompt), `{{tarih}}` (date), `{{saat}}` (time), or `{{pano}}` (live clipboard) with one click in Quick Note or Inline Edit — and use **`Fill & Send` (`Ctrl+Enter`)** to submit prompts with a trailing `Enter`.
- **Direct `;snippet` Linking:** Attach an auto-expanding trigger (e.g. `;iban`, `;sig`) right inside Quick Note or Inline Edit, with automatic duplicate-trigger conflict detection.
- **Context-Aware Learning:** ClipKeep detects when you paste the same note repeatedly in a specific app or site and offers a 1-click **"Link Here"** banner so that note surfaces at the top whenever you return to that window.
- **Burn-After-Paste Notes & Drag-and-Drop:** Drag any unlocked note card straight into browsers, editors, or chats to paste, or use **Paste Once & Trash** from the context menu for one-time credentials.
- **2-Step Quick Start:** New workspaces start with a 1-click starter card to populate practical templates (*Email Signature*, *Address & IBAN*, *Quick Form Sample*) and link your cloud backup folder in seconds.

### 4. Military-Grade Local Security & Privacy Shield
- **Authenticated Encryption:** Encrypted SQLite WAL storage powered by **AES-256-GCM-SIV**, **Argon2id** key derivation, **BLAKE3** keyed search indexing, and Windows **DPAPI** key wrapping with automatic `zeroize` memory scrubbing.
- **Granular Vault Locks:** Lock entire folders, individual notes, or single secret blocks; includes recovery key generation, idle auto-lock, and automatic **Meeting Radar** locking when video calls are active.
- **Incognito & Password Manager Protection:** Honors Windows clipboard privacy markers (`ExcludeClipboardContentFromMonitor`, `CanIncludeInClipboardHistory`) and auto-expires sensitive clips.
- **Privacy Blur & Capture Shield:** Instant screen-blur shield (`Alt+B` / `/gizle` / eye button) plus OS-level screen-capture protection.
- **Change-Triggered Auto-Backup (Last 20 Snapshots):** Automatically detects **OneDrive**, **Google Drive**, **Dropbox**, **Documents**, and **Desktop** (plus native Windows folder/file pickers). Whenever you add, edit, or delete a note or category, ClipKeep automatically writes an encrypted `.panombackup` snapshot and keeps the **last 20 backups**, pruning older ones automatically.
- **Simple Manual Backup & Restore:** One-click encrypted export to your chosen writable folder (preventing Windows `Program Files` permission errors) and native `.panombackup` file picker restore.
- **In-App Release Update Checker:** Check for new ClipKeep releases on GitHub directly from Settings (`App Updates`).

### 5. Offline OCR, QR Suite, Image Redaction & Built-In 2FA
- **Native Windows OCR (`Windows.Media.Ocr`):** Capture screen regions (`Alt+Shift+O`) or extract text and entities from copied images completely offline.
- **Image Redaction & Cropping:** Blur/mosaic sensitive regions or crop screenshots before pasting or saving.
- **QR Code Studio:** Generate crisp SVG QR codes or decode `Wi-Fi` and `otpauth://` QR codes from screen snips or clipboard images.
- **Offline 2FA (TOTP) Authenticator:** Store encrypted TOTP secrets with context-aware site matching, live countdowns, and burn-after-paste code entry.

### 6. 32 Themes & 13 Languages
- **32 Themes (16 Curated Palettes × Dark & Light Modes):**
  `Sapphire`, `Emerald`, `Amethyst`, `Amber`, `Rose`, `Ocean Cyan`, `Graphite`, `Nord Frost`, `Obsidian AMOLED`, `Arctic Aurora`, `Coral Sunset`, `Soft Lavender`, `Crimson Velvet`, `Forest Moss`, `Royal Gold`, and `Arctic Glacier` — with **Live Theme Preview**, adjustable glass opacity, backdrop modes, and hover-reveal cards.
- **13 Full UI Languages:** English, Turkish, German, Spanish, French, Italian, Portuguese, Russian, Arabic (RTL), Hindi, Japanese, Korean, and Chinese.

---

## Download & Install

Grab the latest pre-built Windows binaries from **[GitHub Releases](https://github.com/yilmazbc19/ClipKeep/releases/latest)**:

- **`ClipKeep-Setup.exe`** — Standard Windows installer
- **`ClipKeep-Portable.zip`** — Standalone portable build (`portable.flag` stores all encrypted data beside the `.exe`)
- **`SHA256SUMS.txt`** — Verify file integrity before running:
  ```powershell
  Get-FileHash .\ClipKeep-Setup.exe -Algorithm SHA256
  ```

> **Windows SmartScreen note:** Unsigned open-source binaries may show a Windows SmartScreen prompt until Authenticode signing is added. Every release is compiled directly on GitHub Actions from [`.github/workflows/release.yml`](.github/workflows/release.yml), or you can [build from source](#build-from-source) yourself.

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

# Build Windows NSIS installer (outputs setup.exe)
.\setup.bat

# Run full verification checks
pnpm run lint
pnpm run typecheck
pnpm build
pnpm test
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

---

## License

ClipKeep is free, open-source software licensed under the **[GNU General Public License v3.0 (GPL-3.0-only)](LICENSE)**.
