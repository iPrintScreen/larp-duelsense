# AGENTS.md — Contributor guidance for LARP DualSense

Keep changes focused on controller behavior and verify them against this fork.

## 1. Hard Invariants (Never Violate)
- **PR #376 PSO blob scoping (`crates/larp-gpu/src/pipeline/blobs.rs`):** Never weaken native Windows per-adapter / per-driver / per-PIX scoping. `legacy_windows_blobs_are_ignored_and_incomplete_identity_reuses_only_memory` must pass.
- **Platform gating:** AMD-only and Linux/Wine-only workarounds must be gated behind `is_amd()` / `on_wine()` or target `amd-test` / `linux-test` — never break Windows NVIDIA `main`.
- **No binaries or copyrighted assets:** Never commit `.exe`, `.dll`, `.pdb`, `.zip`, game dumps, proprietary SDKs, or trademarked game titles.
- **Pure LF on `linux/*`:** Every `linux/*.sh` and `linux/*.env` file must be pure LF (`0` CR bytes) and pass `bash -n`.
- **Valid `locales/*.json`:** Every locale file must parse as valid UTF-8 JSON (checked in Hygiene CI).
- **Shader cache & milestones:**
  - `Cache: NONE` (does not touch `crates/larp-shader/`, `shaders/`, `crates/larp-gpu/src/shader_cache.rs`, or blob keys) -> target the active `Cache: NONE` milestone.
  - `Cache: PARTIAL` / `Cache: FULL` (touches `crates/larp-shader/`, `shaders/`, or `crates/larp-gpu/src/shader_cache.rs`) -> batch into the active `Cache: FULL` milestone. Any new `crates/larp-shader/src/` module outside `emit/by_hash/*.rs` and `emit/sites/table.rs` must be registered in `larp_shader::sources()` (`crates/larp-shader/src/lib.rs`) so stale translations are never silently reused.

## 2. Issues and bug reports

Search this fork for existing issues before filing one. For controller bugs, record the runner commit, title build, GPU and driver, Windows version, controller model, USB or Bluetooth, input backend, relevant environment variables, and reproduction steps. Include the relevant log excerpt with personal paths removed.

## 3. Pull requests

Keep the diff scoped to the requested controller feature or fix. Cover behavior changes with regression tests. Explain new flags, changed defaults, and runtime or cache impact. Report hardware results separately from automated checks. See [CONTRIBUTING.md](CONTRIBUTING.md).

## 4. Reviews

Check findings against the exact revision. Review related changes together, and call out unverified hardware behavior or build-specific assumptions. Inspect workflow and build-script changes before approving fork CI.
