# nod

A lightweight native code review editor for quickly reviewing and approving
("nodding" at) changes that AI coding agents made in parallel across Git
worktrees (`.bare` layouts and regular repositories).

Built with Rust (Cargo workspace) + Tauri v2. The frontend (`ui/`) is plain
Vanilla JS / CSS / HTML and needs no Node.js build.

> Status: Phase 1a — workspace skeleton, architecture checks and the core
> `repo` / `viewed` domain logic. The UI is a placeholder.

## Layout

| Path | Layer | Contents |
| :--- | :--- | :--- |
| `crates/nod-core` | Core | Pure domain logic (`shared/`, `features/*`). No UI / OS / I/O; enforced by `clippy.toml`. |
| `src-tauri/src/commands`, `src-tauri/src/main.rs` | Presentation | Tauri IPC handlers and the CLI entry point. |
| `src-tauri/src/infra` | Infra | Git / file system / PTY implementations of the Core ports. |
| `ui/` | Presentation | WebView frontend (`frontendDist`). |

See `docs/design/` for the full design.

## Prerequisites

* Rust 1.77.2 or newer (`rust-version` in `Cargo.toml`)
* Git
* Platform requirements of Tauri v2:
  * **Linux** (Debian / Ubuntu):

    ```sh
    sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev \
      libayatana-appindicator3-dev librsvg2-dev patchelf pkg-config build-essential
    ```

    (`libappindicator3-dev` may be used instead of `libayatana-appindicator3-dev`.)
  * **Windows 11**: Microsoft C++ Build Tools and WebView2 (preinstalled on Windows 11).
  * **macOS**: Xcode Command Line Tools.

## Build

```sh
cargo build --release
# binary: target/release/nod (nod.exe on Windows)
```

## Test

The three checks below must pass before every commit:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

* `crates/nod-core/clippy.toml` bans file system, process, network, stdout /
  stderr, environment and wall-clock APIs inside the Core crate.
* `src-tauri/tests/architecture.rs` checks that the Presentation layer does not
  touch the file system or spawn processes directly, and validates
  `Cargo.toml`, `clippy.toml`, `tauri.conf.json` and `capabilities/default.json`.

## Run

```sh
cargo run -p nod
```

The `nod [path]` command line (repository detection, `--help`, `--version`,
exit codes) is added in a later phase.
