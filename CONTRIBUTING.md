# Contributing to ClipKeep

Thank you for helping improve **ClipKeep**! Because ClipKeep handles sensitive clipboard data, encrypted notes, and low-level Windows APIs, clear reproduction steps and passing verification checks are important for every contribution.

## Development Setup (Windows 10 / 11)

1. Install prerequisites:
   - [Node.js](https://nodejs.org/) 20+ and `pnpm` 10+
   - [Rust](https://rustup.rs/) (MSVC toolchain) with `clippy`
   - Visual Studio C++ Build Tools (Desktop development with C++)
   - Microsoft Edge WebView2 Runtime (built into Windows 11)
2. Clone and install dependencies:
   ```powershell
   git clone https://github.com/yilmazbc19/ClipKeep.git
   cd ClipKeep
   pnpm install
   ```
3. Run the desktop app in dev mode:
   ```powershell
   pnpm tauri dev
   ```

## Project Layout

- `src/` — SolidJS + TypeScript UI (`src/popup/MiniPopup.tsx`, `src/studio/`, `src/hud/`, `src/lib/i18n/`)
- `src-tauri/src/` — Rust backend modules:
  - `clipboard_monitor/` — Win32 clipboard listener, privacy markers, WIC thumbnail codec, cleanup rules
  - `storage/` — Encrypted SQLite WAL storage (`AES-256-GCM-SIV`, `Argon2`, `BLAKE3`, DPAPI)
  - `automation/` & `detection/` — UI Automation field probing, smart form fill, Tab-chain paste engine
  - `ocr/`, `totp/`, `transforms/`, `sync/` — Offline Windows OCR, 2FA TOTP, text transforms, LAN sync

## Before Opening a Pull Request

Run all checks locally and make sure there are zero warnings or failures:

```powershell
pnpm run lint
pnpm run typecheck
pnpm build
pnpm test
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1
```

### Guidelines
- **Localization:** Any new UI string must be added to `src/lib/i18n/types.ts` and all 13 locale files under `src/lib/i18n/locales/`.
- **Tests:** Add Vitest tests under `src/studio/` or Rust unit tests alongside backend modules for bug fixes and new features.
- **No secrets or binaries:** Never commit compiled `.exe`/`.zip` outputs, `.db` files, keys, or personal data.
