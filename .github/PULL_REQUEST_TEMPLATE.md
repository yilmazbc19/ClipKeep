## Summary
<!-- Describe what this PR changes and why -->

## Checklist
- [ ] `pnpm run lint` passes with 0 errors
- [ ] `pnpm run typecheck` passes cleanly
- [ ] `pnpm test` passes cleanly
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` passes
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1` passes
- [ ] Updated all 13 locale files under `src/lib/i18n/locales/` if UI strings changed
- [ ] No binaries, `.db` files, or secrets committed
