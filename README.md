# nod

A lightweight native code review editor for quickly reviewing and approving
("nodding" at) changes that AI coding agents made in parallel across Git
worktrees (`.bare` layouts and regular repositories).

Built with Rust (Cargo workspace) + Tauri v2. The frontend (`ui/`) is plain
Vanilla JS / CSS / HTML and needs no Node.js build.
The terminal uses bundled xterm.js 6.0.0 and Fit Addon 0.11.0. Their licenses are
in `ui/vendor/xterm/`.

Review uncommitted changes, individual commits, and commit ranges in one window.
Track reviewed files, search across worktrees, open files in an external editor,
and run a shell in the selected worktree.

## Layout

| Path | Layer | Contents |
| :--- | :--- | :--- |
| `crates/nod-core` | Core | Pure domain logic (`shared/`, `features/*`). No UI / OS / I/O; enforced by `clippy.toml`. |
| `src-tauri/src/commands`, `src-tauri/src/main.rs` | Presentation | Tauri IPC handlers and the CLI entry point. |
| `src-tauri/src/infra` | Infra | Git / file system / PTY implementations of the Core ports. |
| `ui/` | Presentation | WebView frontend (`frontendDist`). |

See `docs/design/` for the full design.

## Prerequisites

* Rust 1.92 or newer for the dependencies pinned in `Cargo.lock`.
  The workspace manifest declares a baseline of 1.77.2.
* Git
* Platform requirements of Tauri v2:
  * **Linux** (Debian / Ubuntu):

    ```sh
    sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev \
      libayatana-appindicator3-dev librsvg2-dev patchelf pkg-config build-essential
    ```

    (`libappindicator3-dev` may be used instead of `libayatana-appindicator3-dev`.)
  * **Windows 11** — Microsoft C++ Build Tools with the Desktop development
    with C++ workload, an MSVC Rust toolchain, and the WebView2 Runtime
    (preinstalled on Windows 11).
  * **macOS** — Xcode Command Line Tools (`xcode-select --install`).

## Build

```sh
cargo build --release --features custom-protocol
# binary: target/release/nod (nod.exe on Windows)
```

### Windows x64 distribution

Double-click `build-windows.cmd` in Explorer to build both files. The first
build downloads a pinned Tauri CLI and NSIS tools into `target/`, so it
requires internet access. Install the Rust MSVC toolchain and Microsoft C++
Build Tools listed above before building.

* Standalone app — `target/x86_64-pc-windows-msvc/release/nod.exe`
* Installer — `target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe`

The app embeds its UI and runs with Git on `PATH` and WebView2 Runtime.
The installer downloads WebView2 if needed. Launch Nod from the Start menu
or double-click the standalone app to choose a repository. From a terminal,
you can still pass a repository path or launch from inside a repository.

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

Run `nod [path]` with the binary on `PATH`, or use either command below
from the workspace.

```sh
./target/release/nod /path/to/repository
cargo run -p nod -- /path/to/repository
```

On Windows, use `.\target\release\nod.exe C:\path\to\repository`.
Omit the path to use the current directory. Both a regular Git repository
and a `.bare` layout with linked worktrees are supported. Use `--help` or
`--version` for CLI information. Exit codes are `0` for success, `1` for
an invalid argument or repository target, and `2` for a startup or environment
error.

## Keyboard shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Alt+1` through `Alt+9` | Select one of the first nine worktrees. |
| `Ctrl/Cmd+P` | Open file-name search. |
| `Ctrl/Cmd+Shift+F` | Open file-content search. |
| `Alt+←` / `Alt+→` | Go back / forward in file history. Change these keys in **Shortcuts**. |
| `Enter` on the open file in **Changed Files** | Mark the file viewed. |
| `↑` / `↓` in the file list | Open the previous or next visible file. |
| `Escape` | Dismiss the search dialog. |
| `↑/↓` on the terminal divider | Increase or decrease the terminal height. |
| `Enter`, `Backspace`, arrow keys in the terminal | Send input to the active shell. |
| `Ctrl+C`, `Ctrl+D` in the terminal | Send the interrupt and EOF input bytes to the active shell. |

## 手動確認手順

1. **Desktop review UI.** Open a test repository with two or more worktrees
   and both committed and uncommitted changes using `cargo run -p nod -- /path/to/repository`.
   Check selection by mouse and `Alt+1..9`, dirty counts and viewed progress,
   all three diff scopes, the changed-file and full trees, and Unified/Split
   rendering and highlighting. Mark a file viewed, refresh and reopen the app
   to verify persistence, then edit the file and refresh to verify Stale Reset.
   Try both search shortcuts, current and all-worktree searches, and opening a
   result in an installed Code, Cursor, or Zed editor.
2. **Terminal UI.** Use **Terminal** to show and hide the pane, drag its
   divider, and open multiple **New tab** sessions. Rename a tab with **✎**
   and verify that its title, close button, and terminal background share a color.
   Run `pwd` (PowerShell
   also accepts `pwd`) before and after switching worktrees and creating a
   new tab. Check that existing tabs retain their shells and transcripts. In
   a POSIX shell, use `printf '\033[1;32m日本語\033[0m\n'` to check UTF-8
   and SGR, and `stty size` before and after dragging the divider or resizing
   the window. In PowerShell, use `[Console]::WindowWidth` and
   `[Console]::WindowHeight` to check the dimensions. Verify scrolling, typing,
   Enter, Backspace, arrow keys, and Ctrl+C/D. For IME input, type `echo `,
   compose and commit `日本語`, then press Enter to submit. Verify that the
   command runs with the committed text appearing once in the input line.
   Close one tab with **×** and use `exit` in another to check the exit status
   in the pane.
3. **DI wiring.** Inspect `src-tauri/src/app.rs` and confirm it constructs
   Core services with Infra implementations and delegates requests. Check that
   review-state, diff, and validation decisions are handled in Core.
4. **PTY cleanup at app exit (`RunEvent::Exit`).** Open at least two terminal tabs. Record each
   shell PID using `echo $$` on a POSIX shell or `$PID` on PowerShell. Leave
   the shells open, close the desktop window normally, and confirm from a
   separate terminal that none of those PIDs remain using `ps -p <PID>` or
   `Get-Process -Id <PID>`. Repeat with the terminal pane hidden during close.
5. **Windows 11 release CLI.** Build with `cargo build --release --features custom-protocol` and run
   the following commands in PowerShell.

   ```powershell
   (Start-Process .\target\release\nod.exe -ArgumentList '--help' -Wait -PassThru).ExitCode
   (Start-Process .\target\release\nod.exe -ArgumentList '--unknown' -Wait -PassThru).ExitCode
   ```

   Verify exit codes `0` and `1`. In the release build, the Windows GUI
   subsystem does not attach a console, so help on stdout and diagnostics
   on stderr may be absent in the calling terminal. Compare with
   `cargo run -p nod -- --help` and `cargo run -p nod -- --unknown` to check
   stdout and stderr with a debug build.
