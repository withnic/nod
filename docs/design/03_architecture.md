# 03_architecture — nod

> 記入ガイド: 常に最新のシステム構成・依存ルール・セキュリティ境界・設計判断（ADR メモ）を保つ正本。

## 1. 技術スタック・前提

* **プリセット**: `minimal`（Tauri v2 + Cargo workspace 構成のため、`.reifu.jsonc` の検証コマンドでワークスペース全体の fmt / clippy / test を実行する）
* **言語 / ランタイム**: Rust（2021 edition）+ Tauri v2（macOS WKWebView / Windows WebView2 / Linux WebKitGTK）
* **フロントエンド**: Vanilla JS（ES2022）+ CSS + HTML（Node.js / npm ビルド不要、`tauri.conf.json` の `frontendDist: "../ui"` で直接配信）
* **主要クレート**: `serde`, `serde_json`, `thiserror`, `sha2`, `regex`（Core）/ `tauri` v2, `tokio`, `ignore`, `portable-pty`, `dirs`（Presentation / Infra）
* **リンター / フォーマッター**: `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings`
* **データストア**: ローカル JSON ファイル（`<app_data>/nod/state/<repo_hash>.json`、アトミック書き込み）
* **テストフレームワーク**: Rust 標準 `cargo test --workspace`（単体テスト + 実 `.bare` / worktree 結合テスト + セキュリティテスト + アーキテクチャ依存検査）

## 2. コンポーネント分割と依存方向

共通アーキテクチャ規約（`docs/design/04_architecture_rules.md` §3-B および §5-B）に従い、**Cargo workspace によるクレート分離**と **機能ごとの縦割り（`features/`）× 3 層アーキテクチャ**を採用する。

依存方向は常に一方向とする：
**Presentation（`ui/`・`src-tauri/src/commands/`・`main.rs`） → Core（`crates/nod-core`） ← Infra（`src-tauri/src/infra/`）**
（オーケストレーション層として `src-tauri/src/app.rs` が Core と Infra を束ねる `AppState` / サービス組立を担う）

```text
[1層目: Presentation]
  ui/ (index.html, app.js, style.css)
  src-tauri/src/main.rs, lib.rs
  src-tauri/src/commands/ (git_cmds.rs, pty_cmds.rs)
        │  入力検証・IPC 変換のみ（std::fs / Command 直接利用禁止）
        ▼
[2層目: Core — crates/nod-core]  ★ clippy.toml で OS/FS/Process/Stdout を機械禁止
  crates/nod-core/src/features/
    ├── repo/     (model.rs, service.rs)  worktree パース・ID算出・デフォルトブランチ解決
    ├── diff/     (model.rs, service.rs)  Unified/Untracked diff生成・バイナリ判定・切り詰め・hash
    ├── viewed/   (model.rs, service.rs)  Stale Reset 判定・7日 GC・状態マージ
    ├── search/   (model.rs, service.rs)  クエリ検証・上限クランプ・結果整形
    ├── terminal/ (model.rs, service.rs)  シェル選択ロジック・リサイズ境界検証
    ├── editor/   (model.rs, service.rs)  許可エディタ識別子検証・起動引数生成
    └── lsp/      (model.rs, service.rs)  将来拡張用 LspLocation / LspServerConfig / LspManager 予約
  crates/nod-core/src/shared/             2機能以上が使う基盤のみ
    ├── error.rs  (AppError)
    ├── clock.rs  (Clock トレイト・偽時計)
    └── hash.rs   (SHA-256 ユーティリティ)
        ▲
        │  受動的な I/O・外部プロセス実行のみ（業務判断を書かない）
[3層目: Infra — src-tauri/src/infra/]
  path_guard.rs       worktree 配下検証・シンボリックリンク脱出防止
  atomic_fs.rs        一時ファイル + sync_all + rename（Windows リトライ付）
  git_runner.rs       GIT_OPTIONAL_LOCKS=0 / core.quotepath=false / タイムアウト付 Git 実行
  viewed_repo.rs      ローカル JSON 読み書き（atomic_fs 利用）
  searcher.rs         ignore クレートによる並列ファイル名・全文検索
  pty_manager.rs      portable-pty による PTY/ConPTY 管理・確実終了回収
  editor_launcher.rs  許可リスト検証済みエディタの非同期起動
```

### 依存方向の機械検査（`04_architecture_rules.md` §5-B）

1. **`crates/nod-core/Cargo.toml`**: `tauri`, `tokio`, `portable-pty`, `ignore`, `dirs` 等の UI・I/O クレートを依存に含めない。
2. **`crates/nod-core/clippy.toml`**: `disallowed-methods` / `disallowed-types` / `disallowed-macros` で `std::fs::*`, `std::process::Command`, `std::net::*`, `std::io::stdout`, `std::io::stderr`, `println!`, `eprintln!`, `print!`, `std::time::SystemTime::now` を禁止する（`cargo clippy --workspace --all-targets -- -D warnings` で自動検出）。
3. **`src-tauri/tests/architecture.rs`**: Presentation 層（`src-tauri/src/commands/`）のソースコードに `std::fs` や `std::process::Command`、`tokio::process::Command` が直接書かれていないことを検証する補助テスト。

## 3. ディレクトリ構成

```text
nod/
├── Cargo.toml                        # Cargo workspace ルート (members = ["crates/nod-core", "src-tauri"])
├── AGENTS.md                         # 行動規範 SSOT
├── CLAUDE.md / GEMINI.md             # reifu link 管理
├── .reifu.jsonc                      # reifu 設定
├── README.md                         # ビルド・起動・テスト手順
├── docs/
│   ├── design/
│   │   ├── 01_project_overview.md
│   │   ├── 02_data_modeling.md
│   │   ├── 03_architecture.md
│   │   └── 04_architecture_rules.md
│   └── specs/
│       ├── 000_source_spec.md
│       └── 001_initial_mvp.md
├── prompts/
│   └── phases/
│       └── 01_*.md 〜 NN_*.md
├── ui/                               # Tauri frontendDist（ビルド不要）
│   ├── index.html                    # 3ペイン構成（Worktree/File一覧・Diff/Fileビューア・統合ターミナル）
│   ├── app.js                        # Tauri IPC 連携・Diff/検索/軽量ターミナルUI
│   └── style.css                     # ダークテーマ・Unified/Split diff・ANSIカラースタイル
├── crates/
│   └── nod-core/                     # 【2層目: Core】純粋ドメインロジック
│       ├── Cargo.toml
│       ├── clippy.toml               # 依存方向・I/O禁止の機械検査ルール
│       └── src/
│           ├── lib.rs
│           ├── shared/
│           │   ├── mod.rs
│           │   ├── error.rs
│           │   ├── clock.rs
│           │   └── hash.rs
│           └── features/
│               ├── mod.rs
│               ├── repo/             # model.rs, service.rs
│               ├── diff/             # model.rs, service.rs
│               ├── viewed/           # model.rs, service.rs
│               ├── search/           # model.rs, service.rs
│               ├── terminal/         # model.rs, service.rs
│               ├── editor/           # model.rs, service.rs
│               └── lsp/              # model.rs, service.rs (予約のみ)
└── src-tauri/                        # 【1層目: Presentation + 3層目: Infra】
    ├── Cargo.toml
    ├── tauri.conf.json               # ウィンドウ設定・CSP・frontendDist: "../ui"
    ├── capabilities/
    │   └── default.json              # Tauri v2 最小権限 Capabilities
    ├── build.rs
    ├── src/
    │   ├── main.rs                   # CLI 引数解析・終了コード制御・Tauri 起動
    │   ├── lib.rs                    # AppState 構築・IPC 登録・RunEvent::Exit フック
    │   ├── app.rs                    # Core と Infra を束ねるユースケース調停
    │   ├── commands/                 # 【1層目】Tauri IPC ハンドラ（薄型）
    │   │   ├── mod.rs
    │   │   ├── git_cmds.rs
    │   │   └── pty_cmds.rs
    │   └── infra/                    # 【3層目】I/O・OS・外部プロセス
    │       ├── mod.rs
    │       ├── path_guard.rs
    │       ├── atomic_fs.rs
    │       ├── git_runner.rs
    │       ├── viewed_repo.rs
    │       ├── searcher.rs
    │       ├── pty_manager.rs
    │       └── editor_launcher.rs
    └── tests/
        ├── architecture.rs           # Presentation 層の直接 I/O 禁止検査
        ├── integration_git.rs        # 実 .bare + 複数 worktree 結合テスト
        ├── security_guard.rs         # パストラバーサル・エディタ許可リスト等のセキュリティテスト
        └── e2e_workflow.rs           # 一連のレビューワークフロー E2E テスト
```

## 4. セキュリティ境界・環境差異

* **Tauri v2 Capabilities & CSP**:
  * `tauri.conf.json` の CSP で外部ドメインへのネットワーク通信（`connect-src 'self'`, `script-src 'self'`, `img-src 'self' data:`）を制限し、不要な Tauri プラグイン権限を付与しない。
* **ファイル操作境界（`infra/path_guard.rs`）**:
  * すべてのファイル読み取り・ツリー取得・差分詳細取得で、対象パスを `canonicalize`（未存在ファイル時は存在する最も近い親ディレクトリを `canonicalize` して残余を結合）し、正規化済み `worktree.path` の配下であることを `starts_with` で検証する。
* **Git 実行境界（`infra/git_runner.rs`）**:
  * シェルを経由せず `tokio::process::Command::new("git")` で引数を配列渡しする（コマンドインジェクション防止）。
  * ref 引数は `-` 始まりを拒否し、ファイルパス引数の前には `--` セパレータを必ず挟む。
  * 環境変数 `GIT_OPTIONAL_LOCKS=0` と引数 `-c core.quotepath=false` を常時付与し、出力の `\r\n` を `\n` に正規化する。
  * タイムアウトを設定可能（デフォルト単発 5 秒、検索/ログ 10 秒）とし、テストでは短い値でタイムアウト動作を検証する。
* **外部エディタ境界（`infra/editor_launcher.rs`）**:
  * `ExternalEditor` enum（`Code` / `Cursor` / `Zed`）からのみ実行バイナリ名を決定し、ユーザー入力文字列を直接コマンド名にしない。
* **OS 差異の吸収（macOS / Windows 11 / Linux）**:
  * **状態保存先**: macOS `~/Library/Application Support/nod/state/`、Windows `%LOCALAPPDATA%\nod\state\`、Linux `$XDG_DATA_HOME/nod/state/`（未設定時 `~/.local/share/nod/state/`）。
  * **シェル起動**: macOS は `$SHELL`（フォールバック `/bin/zsh`）、Linux は `$SHELL`（フォールバック `/bin/sh`）、Windows は `pwsh.exe`（フォールバック `powershell.exe`）。
  * **パス表現**: ドメインモデル上の相対パスは常に `/` 区切りに正規化する。
  * **アトミック書き込み**: Windows の一時ファイルリネーム時の共有違反（`PermissionDenied` 等）に対し、短いバックオフで最大 3 回リトライする。
  * **PTY 終了**: 起動時 `cwd` は検証済み `worktree.path` に固定する（起動後の対話シェル内での `cd` はシェル仕様上の範囲として許容）。セッションクローズおよび `RunEvent::Exit` で全子プロセスを `kill` + `wait` してゾンビプロセスを残さない。

## 5. テスト戦略

1. **単体テスト（`crates/nod-core`）**:
   * `worktree list --porcelain` パース、Untracked 疑似 Unified Diff 生成、バイナリ判定・2MB 切り詰め、`viewed` の Stale Reset / 7 日 GC（偽時計 `FakeClock` 使用）、検索クエリ検証、エディタ許可リスト検証を I/O なしで高速にテストする。
2. **結合・セキュリティテスト（`src-tauri/tests/`）**:
   * 一時ディレクトリに実 `git init --bare` + 複数 `git worktree add` フィクスチャを構築し、Uncommitted（Staged / Unstaged / Untracked 含む）・Commit・Range の差分、viewed 永続化と再編集後の Stale Reset、worktree 指定/横断検索、`path_guard` の `..` およびシンボリックリンク脱出拒否、`-` 始まり ref 拒否、PTY の入出力・リサイズ・終了回収を検証する。
   * **実時間を待たない**: 時計・GC・タイムアウトは差し替え可能にし、1 テスト数秒以内で完結させる。
3. **アーキテクチャ検査**:
   * `cargo clippy --workspace --all-targets -- -D warnings`（`crates/nod-core/clippy.toml` 有効）および `src-tauri/tests/architecture.rs` により、依存違反を自動検知する。
4. **完了検証コマンド**:
   * `cargo fmt --all --check`
   * `cargo clippy --workspace --all-targets -- -D warnings`
   * `cargo test --workspace`

## 6. 設計判断・ハマりどころメモ（ADR）

* `2026-12-03`: **Cargo workspace（`crates/nod-core` + `src-tauri`）を採用** — `04_architecture_rules.md` §5-B に従い、Core 層への OS / FS / UI 依存混入を `Cargo.toml` と `clippy.toml` でコンパイル・Lint 時に確実に防止するため。
* `2026-12-03`: **フロントエンドは Node.js ビルド不要の Vanilla JS + 軽量ターミナルを採用** — ビルドツールチェーンを Rust のみに限定して環境依存を最小化するため。フル TUI（`xterm.js` セルフホスト同梱等）は MVP 後の拡張余地として残す。
* `2026-12-03`: **対象 OS に Linux を追加** — 開発・CI 環境（Linux）でのビルド・結合テスト・PTY 検証を一貫して実行できるようにするため（XDG 状態パスと `/bin/sh` フォールバックを明文化）。
* `2026-12-03`: **`open_in_external_editor` を許可リスト制で MVP に含める** — 任意コマンド実行リスクを防ぎつつ、レビュー中に気になった箇所をすぐ慣れたエディタで開ける実用性を確保するため。
