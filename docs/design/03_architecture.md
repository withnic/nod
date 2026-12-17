# 03_architecture — nod

> 記入ガイド: 常に最新のシステム構成・依存ルール・セキュリティ境界・設計判断（ADR メモ）を保つ正本。

## 1. 技術スタック・前提

* **プリセット**: `minimal`（`.reifu.jsonc` の `hooks.verify_command` は空のままとし、Cargo の検証コマンド `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` は各フェーズの完了条件および CI で直接実行する。二重実行を避けるため同じ検査を重ねない）
* **言語 / ランタイム**: Rust（2021 edition、MSRV `rust-version = "1.77.2"` 以上 — Windows `.cmd` 引数エスケープ脆弱性 CVE-2024-24576 修正済み標準ライブラリを必須化）+ Tauri v2（macOS WKWebView / Windows WebView2 / Linux WebKitGTK）。バイナリ名は `src-tauri/Cargo.toml` の `[[bin]] name = "nod"`（または `package.name = "nod"`）で `nod` とする。ライブラリターゲットはバイナリ名との出力ファイル衝突を避けるため `[lib] name = "nod_lib"`、デスクトップ専用でビルド時間を抑えるため `crate-type = ["rlib"]` のみ（`cdylib` / `staticlib` はモバイル対応時まで付けない）とし、`tests/` の結合テストから使う `app`・`infra`・`commands` モジュールは `lib.rs` で `pub mod` 公開する。
* **Linux ビルド前提パッケージ**: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`（または `libappindicator3-dev`）, `librsvg2-dev`, `patchelf`, `pkg-config`, `build-essential`（未導入環境では Tauri ビルドが失敗するため事前に導入する）
* **フロントエンド**: Vanilla JS（ES2022）+ CSS + HTML（Node.js / npm ビルド不要、`tauri.conf.json` の `frontendDist: "../ui"` および `app.withGlobalTauri: true` で `window.__TAURI__` を直接利用）
* **主要クレート**:
  * Core (`crates/nod-core`): `serde`, `serde_json`, `thiserror`, `sha2`, `regex`
  * Presentation / Infra (`src-tauri`): `tauri` v2, `tokio`, `ignore`, `portable-pty`, `dirs`, `dunce`（Windows `\\?\` 除去付きパス正規化）, `uuid`（`v4`、`session_id` 生成）, `rfd`（クロスプラットフォームのネイティブフォルダ選択ダイアログ。Windows / macOS は `default-features = false`、Linux のフォルダ選択は `features = ["xdg-portal"]` を有効化する。Tauri と rfd の GTK3 バックエンドは互換性のない `gtk-sys` を要求するため。macOS ではメインスレッドで呼び出す）
  * CLI 引数パース: `nod [path...]` / `--help` / `--version` のみと単純なため、`clap` 等の外部クレートは導入せず手書きの純粋パーサーで実装する
  * テスト専用 (`dev-dependencies`): `tempfile`
* **リンター / フォーマッター**: `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings`
* **データストア**: ローカル JSON / JSONC ファイル（`<data_dir>/nod/state/<repo_hash>.json`, `<data_dir>/nod/projects.json`, `<config_dir>/nod/settings.jsonc`、いずれもアトミック書き込み。置き場所は `infra/app_dirs.rs` にまとめる）。`settings.jsonc` の読み書きは `jsonc-parser`（コメントを残して値だけを書き換える）
* **テストフレームワーク**: Rust 標準 `cargo test --workspace`（単体テスト + 実 `.bare` / worktree 結合テスト + セキュリティテスト + アーキテクチャ依存検査）

## 2. コンポーネント分割と依存方向

共通アーキテクチャ規約（`docs/design/04_architecture_rules.md` §3-B および §5-B）に従い、**Cargo workspace によるクレート分離**と **機能ごとの縦割り（`features/`）× 3 層アーキテクチャ**を採用する。

依存方向は常に一方向とする：
**Presentation（`ui/`・`src-tauri/src/commands/`・`main.rs`） → Core（`crates/nod-core`） ← Infra（`src-tauri/src/infra/`）**
（`src-tauri/src/app.rs` は第 4 層ではなく、Core のサービスへ Infra 実装を注入して束ねる薄い DI 配線 / Composition Root のみに限定する。`viewed_count` 集計・Stale Reset 突合・Range diff 組み立て・コミット 50 件フォールバック等の業務判断・ユースケース手順はすべて `crates/nod-core/src/features/*/service.rs` に置き、必要な I/O は Core が定義する最小限の**同期ポートトレイト（`Send + Sync`）**経由で受け取る。Tauri IPC コマンド層は `async fn` とし、ブロッキング処理は `tauri::async_runtime::spawn_blocking` でオフロードする。Core 内の機能間依存は `repo` → `diff` → `viewed` と `github` → `repo`、`cleanup` → `repo` / `github` の一方向のみ許可し循環依存を禁止する。`repo` / `diff` / `viewed` は `github` を知らず、`repo` / `github` は `cleanup` を知らない）

**機能間依存とポート配置の具体ルール（循環防止）**:

* Git ポートは機能ごとに分ける：`repo/port.rs` の `RepoGitPort`（`worktree list`・`status`（`dirty_count` 用）・`symbolic-ref`・`show-ref` / `for-each-ref`・`merge-base`・`log`）と、`diff/port.rs` の `DiffGitPort`（`status`・`diff`・`show`・`rev-parse --verify`・`blame`・`check-ignore`）。Infra の `GitRunner` が両方を実装する。`diff` は `repo` の型・ポート・関数を一切 import しない。`worktree_fs` は純粋なファイルシステム操作のみを担い、`.gitignore` 判定は `DiffService::list_worktree_tree` が `DiffGitPort::check_ignore` 経由で付与する。
* 単一 Git ref 検証（`-` 始まり・`..`・空白・制御文字・NUL 拒否）は利用者である `diff` に置く（`repo` は Git 自身が返したブランチ名しか扱わないため不要）。
* 単一 worktree の指定は、`NodService` が登録済みプロジェクトを巡り、各 `RepoService::resolve_worktree(id)` で最新の `WorktreeInfo` を解決する。検索スコープが `project:<id>` または `all` のときは、対象プロジェクトの `RepoService::list_worktrees` から一覧を取得し、プロジェクト情報付きの `SearchTarget` として `SearchService` へ渡す。Core がクエリを正規化し、`searcher.rs` が両検索モードで共通のパスフィルタを適用する。
* `get_repo_context()` は起動時に確定したリポジトリルートのみを固定し、worktree 一覧・`dirty_count`・`viewed_count` は呼び出しごとに再計算する（UI の更新ボタンで新規 worktree が見えるようにするため）。
* `editor/port.rs` の `EditorPort` は `resolve_target(worktree_path, rel_path: Option<&str>) -> Result<String, AppError>`（Infra で `path_guard` + `dunce::canonicalize`、`\\?\` なし絶対パスを返す）と `launch(editor, abs_path)` の 2 メソッドとし、`editor` が `diff` の `WorktreeFsPort` に依存しないようにする。`open_settings_in_editor` は `SettingsService` が `settings.jsonc` の存在を保証して正規化済み絶対パス（`\\?\` なし）を返し、`EditorService::open_resolved_path` 経由で `build_launch`（許可リスト・`cmd.exe` メタ文字検証）を通して起動する。

```text
[1層目: Presentation]
  ui/ (index.html, app.js, style.css)
  src-tauri/src/main.rs, lib.rs
  src-tauri/src/commands/ (git_cmds.rs, pty_cmds.rs)
        │  入力検証・IPC 変換のみ（std::fs / Command 直接利用禁止）
        ▼
[2層目: Core — crates/nod-core]  ★ clippy.toml で OS/FS/Process/Stdout を機械禁止
  crates/nod-core/src/features/
    ├── repo/     (model.rs, port.rs, service.rs)  RepoGitPort・worktree パース・ID算出・resolve_worktree・Project Files の worktree 判定（root_dir からの相対パス）・デフォルトブランチ解決・50件フォールバック・viewed_count集計
    ├── diff/     (model.rs, port.rs, service.rs)  DiffGitPort/WorktreeFsPort・単一ref検証・Uncommitted/Commit/Range diff組立・Untracked疑似diff・git blame パース・画像Data URI生成・バイナリ判定・切り詰め・hash・Stale Reset突合
    ├── viewed/   (model.rs, port.rs, service.rs)  Stale Reset 判定・7日 GC・Mutex による読み込み→変更→GC→保存の直列化
    ├── search/   (model.rs, port.rs, service.rs)  クエリ検証・拡張子フィルタ・言語別テストファイル判定・上限クランプ・結果整形
    ├── settings/ (model.rs, port.rs, service.rs)  AppSettings レイアウト検証・クランプ・欠損補完
    ├── terminal/ (model.rs, service.rs)           シェル選択ロジック（OsKind・$SHELL 値・has_pwsh を引数で受領）・リサイズ境界クランプ（1..=1000）・TerminalTargetKind・PTY の猶予時間のクランプ
    ├── editor/   (model.rs, port.rs, service.rs)  許可エディタ識別子検証・起動引数生成・FolderOpenerPort とフォルダを開く前の絶対パス検証
    ├── root/     (model.rs, port.rs, service.rs)  Repository Root（仕様 011）: 許可 Markdown 名の完全一致検証・概要の組み立て・RootConfigPort。依存は root → diff / editor の一方向（repo には依存しない）
    ├── github/   (model.rs, port.rs, service.rs)  GhPort・BrowserPort・URL 検証・CI のページの選択・gh pr list/view の JSON 解析・CI 集約・レビュー状態・worktree との突き合わせ・取り込み先パス決定・取り込み/更新の可否判定
    ├── cleanup/  (model.rs, port.rs, service.rs)  CleanupGitPort・片付け候補の分類（保護・消せない・選べる、既定のチェック）・保護パターンの一致・PR との突き合わせ・削除前の分類のやり直しと削除手順（Mutex で直列化）
    └── lsp/      (model.rs, service.rs)           将来拡張用 LspLocation / LspServerConfig / LspManager 予約
  crates/nod-core/src/shared/                      2機能以上が使う基盤のみ
    ├── error.rs  (AppError)
    ├── clock.rs  (Clock トレイト・FakeClock・純粋 RFC3339 整形)
    ├── hash.rs   (SHA-256 ユーティリティ)
    └── rel_path.rs (I/O なしの相対パス構文検証: 要素単位 `..`・絶対/UNC・`\`・NUL・`.git`/`.bare` と Windows 別名。viewed・diff・Infra path_guard が共用)
        ▲
        │  Core のポートトレイトを実装する受動的な I/O・外部プロセス実行のみ（業務判断を書かない）
[3層目: Infra — src-tauri/src/infra/]
  clock.rs            SystemClock（SystemTime による Clock トレイト実装）
  path_guard.rs       worktree 配下検証・.git/.bare 拒否・シンボリックリンク脱出防止
  atomic_fs.rs        一時ファイル + sync_all + rename（Windows リトライ付）
  git_runner.rs       RepoGitPort / DiffGitPort 実装（GIT_OPTIONAL_LOCKS=0 / core.quotepath=false / blame / check-ignore / タイムアウト付）
  worktree_fs.rs      WorktreeFsPort 実装（follow_links(false) ツリー閲覧・ファイル読取）
  viewed_repo.rs      ViewedStore 実装（load/save のみ。ローカル JSON 読み書き・破損時 .bak 退避。GC・ロックは持たない）
  app_dirs.rs         設定・データの置き場所の決定と古い場所からの移行（本体のファイルには触れない）
  projects_repo.rs    登録済み複数プロジェクト一覧（projects.json）のアトミック永続化・破損時 .bak 退避
  settings_repo.rs    SettingsStore 実装（settings.jsonc の読み書き・コメントを残す保存・構文エラー時の退避・パス取得）
  folder_picker.rs    OS ネイティブフォルダ選択ダイアログ（rfd）ラッパー
  searcher.rs         SearchPort 実装（ignore クレート並列検索・follow_links(false)・拡張子/テストフィルタ）
  pty_manager.rs      portable-pty による PTY/ConPTY 管理・上限 16・確実終了回収・pwsh 有無検出
  editor_launcher.rs  EditorPort 実装（許可リスト検証済みエディタの非同期起動）
  gh_runner.rs        GhPort 実装（gh CLI の起動・プロンプト/フック無効の環境変数・結果の分類・タイムアウト・取り込み失敗時の片付け）
  browser_opener.rs   BrowserPort 実装（検証済みの https://github.com/ の URL だけを OS の既定ブラウザで開く）
  root_config.rs      RootConfigPort 実装（root_dir 直下の .reifu.jsonc を 64 KiB まで読み、最上位の mode だけを取り出す）
  folder_opener.rs    FolderOpenerPort 実装（検証済みのフォルダを explorer.exe / open / xdg-open で開く）
```

### 依存方向の機械検査（`04_architecture_rules.md` §5-B）

1. **`crates/nod-core/Cargo.toml`**: `tauri`, `tokio`, `portable-pty`, `ignore`, `dirs`, `dunce`, `uuid`, `rfd` 等の UI・I/O クレートを依存に含めない。
2. **`crates/nod-core/clippy.toml`**: `disallowed-methods` / `disallowed-types` / `disallowed-macros` で `std::fs` 系、`std::process::Command`、`std::net` 系、`std::io::stdout`、`std::io::stderr`、`std::env::var` / `std::env::var_os` / `std::env::current_dir`、`println!`、`eprintln!`、`print!`、`std::time::SystemTime::now` を禁止する（`cargo clippy --workspace --all-targets -- -D warnings` で自動検出）。clippy の禁止パスはワイルドカード（`std::fs::*`）を解釈しないため、`std::fs::read` / `read_to_string` / `write` / `read_dir` / `metadata` / `symlink_metadata` / `read_link` / `canonicalize` / `create_dir_all` / `remove_file` / `rename` 等の関数と `std::fs::File` / `OpenOptions` / `ReadDir`、`std::net::TcpStream` / `TcpListener` / `UdpSocket` 等の型を個別に列挙し、マクロは `std::println` / `std::eprintln` / `std::print` / `std::eprint` / `std::dbg` の完全パスで書く。
3. **`src-tauri/tests/architecture.rs`**: 以下を機械検証するテスト。
   * Presentation 層（`src-tauri/src/commands/` 配下および `src-tauri/src/main.rs`）のソースコードに `std::fs`、`std::process::Command`、`tokio::process::Command` が直接書かれていないこと（CLI のパス存在確認・リポジトリ検出も Infra 経由で行う）。
   * ルート `Cargo.toml` の `rust-version`（`1.77.2` 以上）、`src-tauri/Cargo.toml` のバイナリ名 `nod`（`[[bin]] name = "nod"` または `package.name = "nod"`）、および `crates/nod-core/clippy.toml` の必須禁止ルール（`std::fs`, `std::process::Command`, `std::net`, `println!`, `std::time::SystemTime::now` 等）が存在すること。
   * `src-tauri/tauri.conf.json`（`identifier`, `frontendDist`, `withGlobalTauri: true`, CSP, アイコン実在）と `src-tauri/capabilities/default.json`（仕様 006 までは `windows: ["main"]` で `core:window:default` のみ。仕様 006 以降は `windows: ["main", "win-*"]` で `core:window:default`・`core:event:allow-listen`・`core:event:allow-unlisten` の 3 つ、ヘッダーのバージョン表示（`app.getVersion()`）のための `core:app:allow-version` を足した 4 つのみ。`core:event:default`・emit 系は含まない）を JSON パースで検証すること。
   * `src-tauri/src/lib.rs` の `generate_handler!` に全 IPC コマンド名（Phase 05 時点で 16 個。仕様 004 の全フェーズ完了時は計 20 個、仕様 005 で計 24 個、仕様 009 で計 26 個、仕様 011 で計 29 個、仕様 012 で計 32 個）がすべて登録されていること。
   * `ui/app.js` の `invoke("<name>"` / `invoke('<name>'` で呼ぶコマンド名がすべて登録コマンドに含まれること、および `ui/*.js` に `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` が使われていないこと（Node.js なしで IPC 名ずれと XSS 経路を機械検出するため）。

## 3. ディレクトリ構成

```text
nod/
├── Cargo.toml                        # Cargo workspace ルート (members = ["crates/nod-core", "src-tauri"])
├── CORE.md                           # 全エージェント共通の行動規範の正本
├── CLAUDE.md / AGENTS.md / GEMINI.md # 各エージェント（Claude Code / Codex CLI / Gemini CLI）の入口
├── .reifu.jsonc                      # reifu 設定
├── README.md                         # ビルド・起動・テスト手順
├── docs/
│   ├── adr/                          # 設計判断の記録（ADR。書き方は README.md）
│   ├── agents/agy.md                 # Antigravity だけへの指示（reifu sync で .agents/rules/ へ書き出す）
│   ├── design/
│   │   ├── 01_project_overview.md
│   │   ├── 02_data_modeling.md
│   │   ├── 03_architecture.md
│   │   └── 04_architecture_rules.md
│   ├── lessons/
│   │   └── spec_review.md            # 仕様・設計レビューから抽出した再現性のある学び
│   └── specs/
│       ├── 000_source_spec.md
│       ├── 001_initial_mvp.md
│       ├── 004_rich_review_and_multi_project.md
│       ├── 005_github_pull_requests.md
│       ├── 006_cli_windows_and_version.md
│       ├── 007_send_selection_to_terminal.md
│       ├── 008_settings_jsonc_and_data_location.md
│       ├── 009_project_files_tree.md
│       ├── 010_ci_polling_select_all_and_windows_path.md
│       ├── 011_repository_root.md
│       └── 012_worktree_cleanup.md
├── prompts/
│   └── phases/                       # 実装フェーズ（01a〜04b, 05〜22）
│       ├── 01a_workspace_and_core_base.md
│       ├── 01b_core_diff_search_terminal_editor.md
│       ├── 02a_security_git_viewed_infra.md
│       ├── 02b_search_editor_service_integration.md
│       ├── 03_pty_and_tauri_ipc.md
│       ├── 04a_ui_diff_search_and_e2e.md
│       ├── 04b_ui_terminal_docs_and_verify.md
│       ├── 05_multi_project_core_and_infra.md
│       ├── 06_search_filters_and_cross_project.md
│       ├── 07_blame_gitignore_and_image_backend.md
│       ├── 08_ui_viewer_markdown_blame_image.md
│       ├── 09_ui_projects_layout_icons_clipboard.md
│       ├── 10_github_pr_core_infra_ipc.md
│       ├── 11_ui_pull_requests_panel.md
│       ├── 12_cli_open_modes_and_console.md
│       ├── 13_multi_window_and_restore.md
│       ├── 14_settings_jsonc_and_data_location.md
│       ├── 15_send_selection_to_terminal.md
│       ├── 16_project_files_tree.md
│       ├── 17_ci_polling_select_all_and_windows_path.md
│       ├── 18a_root_workspace_core_infra.md
│       ├── 18b_pty_graceful_close.md
│       ├── 19_root_workspace_ipc.md
│       ├── 20_ui_repository_root.md
│       ├── 21a_worktree_cleanup_core.md
│       ├── 21b_worktree_cleanup_infra_ipc.md
│       └── 22_ui_worktree_cleanup.md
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
│           │   ├── hash.rs
│           │   └── rel_path.rs
│           └── features/
│               ├── mod.rs
│               ├── repo/             # model.rs, port.rs, service.rs
│               ├── diff/             # model.rs, port.rs, service.rs
│               ├── viewed/           # model.rs, port.rs, service.rs
│               ├── search/           # model.rs, port.rs, service.rs
│               ├── settings/         # model.rs, port.rs, service.rs
│               ├── terminal/         # model.rs, service.rs
│               ├── editor/           # model.rs, port.rs, service.rs
│               ├── root/             # model.rs, port.rs, service.rs（仕様 011）
│               └── lsp/              # model.rs, service.rs (予約のみ)
└── src-tauri/                        # 【1層目: Presentation + 3層目: Infra】
    ├── Cargo.toml                    # [[bin]] name = "nod"
    ├── tauri.conf.json               # identifier・withGlobalTauri: true・CSP・frontendDist: "../ui"
    ├── icons/                        # Tauri ビルド必須アイコン（32x32.png, 128x128.png, icon.png, icon.ico）
    ├── nsis/
    │   └── hooks.nsh                 # Windows NSIS インストーラーのユーザー PATH 自動登録・解除フック
    ├── capabilities/
    │   └── default.json              # Tauri v2 最小権限 Capabilities（windows: ["main", "win-*"]、core:window:default と nod:workspace-changed を受けるための core:event:allow-listen / allow-unlisten、バージョン表示の core:app:allow-version のみ。シングルインスタンスのプラグインが要る場合はその最小権限）
    ├── build.rs
    ├── src/
    │   ├── main.rs                   # CLI 引数解析・終了コード制御・Tauri 起動
    │   ├── lib.rs                    # AppState 構築・IPC 登録・RunEvent::Exit フック
    │   ├── app.rs                    # Core サービスへ Infra を DI 配線する薄い Composition Root
    │   ├── commands/                 # 【1層目】Tauri IPC ハンドラ（薄型）
    │   │   ├── mod.rs
    │   │   ├── git_cmds.rs
    │   │   ├── github_cmds.rs
    │   │   ├── root_cmds.rs          # Repository Root の IPC（仕様 011）
    │   │   └── pty_cmds.rs
    │   └── infra/                    # 【3層目】I/O・OS・外部プロセス（Core ポート実装）
    │       ├── mod.rs
    │       ├── clock.rs              # SystemClock
    │       ├── path_guard.rs
    │       ├── atomic_fs.rs
    │       ├── git_runner.rs
    │       ├── worktree_fs.rs
    │       ├── viewed_repo.rs
    │       ├── projects_repo.rs
    │       ├── settings_repo.rs
    │       ├── folder_picker.rs
    │       ├── searcher.rs
    │       ├── pty_manager.rs
    │       ├── editor_launcher.rs
    │       ├── gh_runner.rs
    │       ├── browser_opener.rs
    │       ├── root_config.rs
    │       └── folder_opener.rs
    └── tests/
        ├── architecture.rs           # Presentation 層の直接 I/O 禁止検査
        ├── integration_git.rs        # 実 .bare + 複数 worktree 結合テスト
        ├── security_guard.rs         # パストラバーサル・エディタ許可リスト等のセキュリティテスト
        └── e2e_workflow.rs           # 一連のレビューワークフロー E2E テスト
```

## 4. セキュリティ境界・環境差異

* **Tauri v2 Capabilities & CSP**:
  * `tauri.conf.json` に `identifier`（例: `"dev.nod.app"`）と `app.withGlobalTauri: true` を設定し、CSP で外部ドメインへのネットワーク通信（`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ipc: http://ipc.localhost; img-src 'self' data:`）を制限する。`connect-src` の `ipc:`（macOS / Linux）と `http://ipc.localhost`（Windows）は Tauri v2 の IPC カスタムプロトコル用で、欠けると IPC が CSP で拒否され `postMessage` 方式へ劣化フォールバックするため必須とする。
  * 最初のウィンドウのラベルは `main`、仕様 006 で足すウィンドウは `win-<連番>` とし、`src-tauri/capabilities/default.json` は `"windows": ["main", "win-*"]` を対象に、ウィンドウ基本操作に必要な `core:window:default` と、Rust から `emit_to` で送る `nod:workspace-changed` を JS で受けるための `core:event:allow-listen` / `core:event:allow-unlisten`、ヘッダーにバージョンを出すための `core:app:allow-version` のみを明示する（`core:event:default`・`allow-emit` / `allow-emit-to` 等の WebView からの emit 権限や、外部ネットワーク・FS・Shell・opener プラグイン権限は一切付与しない。ターミナルの出力は今までどおり Tauri Channel で受け、イベントは使わない）。アプリ独自の `#[tauri::command]` は Tauri v2 の既定で許可されるため、`tauri_build::Attributes::app_manifest` によるコマンド権限定義は行わない（行うと全コマンドに個別許可が必要になる）。
  * `src-tauri/icons/` の PNG は **8bit RGBA**（カラータイプ 6）で作成する（RGB・グレースケール・パレット PNG は `tauri::generate_context!` がコンパイルエラーにする）。`icon.ico` も有効な ICO 形式とする。
* **リポジトリ境界**:
  * 対象リポジトリは CLI 起動時（`nod [path...]`）および OS ネイティブのフォルダ選択ダイアログ（`add_project_via_dialog`）でユーザーが明示的に選択・登録したプロジェクトに限定する。WebView から任意ディスクパス文字列を受け取って開く IPC は設けない。
* **ファイル操作境界（`infra/path_guard.rs` / `worktree_fs.rs` / `searcher.rs`）**:
  * 相対パス検証では `\` 区切り・NUL 文字・絶対パス・`Component::ParentDir`（`..` 要素単位。`foo..bar` のようなファイル名は許可）・パス要素に `.git` または `.bare`（大文字小文字無視、および Windows の末尾ドット/空白トリム後の `.git.` / `.git ` / `.bare.` や 8.3 短縮名 `GIT~1` 等の別名を含む）を含むパスを `AppError::PathOutOfBounds` で即拒否する。
  * ファイル読み取り（`read_worktree_file`）・ツリー取得・エディタ起動パス検証では、対象パスを `dunce::canonicalize`（未存在ファイル時は存在する最も近い親ディレクトリを `dunce::canonicalize` して残余を結合）で正規化し、正規化済み `worktree.path` の配下であることを `starts_with` で検証する。
  * **Project Files のパス解決**: 呼び出し元のウィンドウに登録されたプロジェクトの `root_dir` を基点にする。リンクを含む経路を拒否し、名前の別表記で worktree の判定を迂回できないよう一覧上の名前を使う。
  * **差分・ハッシュ算出におけるシンボリックリンク非追跡**: `list_worktree_diff` / `get_diff_file_detail` で作業ツリーのファイルを読む際は `std::fs::symlink_metadata` でリンクをたどらず、シンボリックリンクであれば `std::fs::read_link` のリンク先パス文字列を内容として扱う（Git と同一仕様。worktree 外を指す symlink があっても diff 一覧全体は失敗させず、外部ファイルの中身も読まない。`read_worktree_file` で直接開いた場合のみ個別に `PathOutOfBounds` で拒否する）。
  * **隠しファイルと `.gitignore`**: `searcher.rs`（`ignore::WalkBuilder`）は `follow_links(false)`・`hidden(false)`（`.github/` 等の隠しファイルを含める）・`git_ignore(true)`（`.gitignore` 対象を除外）とし、`.git` / `.bare` は必ず除外する。検索で読む無視ルールは worktree 内の通常ファイル `.gitignore` に限る。親ディレクトリのルールとシンボリックリンクのルールを除外する必要がある場合は、`ignore::gitignore` で安全なルールのみを適用する。`worktree_fs.rs`（ツリー取得）は `follow_links(false)` とし、`.git` / `.bare` および symlink を除いたディレクトリ直下の全エントリ（隠しファイル含む）を返す。
* **Git 実行境界（`infra/git_runner.rs`）**:
  * `check-ignore -z --stdin` は入力を書き終えたら stdin を閉じる。Git は EOF 前にも一致結果を出力するため、入力と出力の両パイプを並行して処理し、待機時間は他の Git 呼び出しと同様に監視する。
  * Core ポートが同期トレイトであるため、シェルを経由せず `std::process::Command::new("git")` で引数を配列渡しする（コマンドインジェクション防止）。
  * ref 引数は `-` 始まりを拒否し、ファイルパス引数の前には `--` セパレータを必ず挟む。
  * ユーザー設定やリポジトリ設定による出力破壊・任意フック実行を防ぐため、以下を常時付与する：
    * **共通環境変数**: `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`
    * **共通引数**: `-c core.quotepath=false -c diff.noprefix=false -c core.fsmonitor=false`
    * **`git status`**: 必ず `status --porcelain=v1 -z --untracked-files=all` を付与し、未追跡ディレクトリ配下のファイルも個別に展開する（Untracked 処理上限 `MAX_UNTRACKED_FILES = 1000`）。
    * **diff 系コマンド**: 必ず `--no-ext-diff --no-textconv --no-color -M` を付与する（`diff.external`・textconv・ANSI カラー・`diff.renames` 設定差異によるパース破壊と `content_hash` 変化を防止）。
    * **`git log` 系コマンド**: 必ず `--no-color` と NUL 区切りを明示した `--format` を付与する。
  * `\r\n` → `\n` の LF 正規化は**メタデータ出力（`worktree list --porcelain`, `status`, `log`, `rev-parse`, `merge-base`, `for-each-ref`, `symbolic-ref`）に限定**し、`git show`（blob 本文）および `git diff`（差分本文）は生のバイト列のまま扱い CRLF 変更や `content_hash` を壊さない。
  * タイムアウトを設定可能（デフォルト単発 5 秒、検索/ログ 10 秒）とし、待機スレッド（`std::thread::spawn` + チャネル `recv_timeout` 等）で制限時間を監視し、超過時は子プロセスを `kill` + `wait` 回収して `AppError::Timeout` を返す。テストでは不安定な 1ms タイムアウトを避け、**テスト用に stdin を `Stdio::piped()` で開いたまま保持するコマンド実行（例: `git cat-file --batch`）を注入**して確実にブロックさせ、100ms タイムアウトで `AppError::Timeout` と子プロセス回収を決定論的に検証する。
* **GitHub CLI 実行境界（`infra/gh_runner.rs`）**:
  * 外部と通信するのは Rust 側から起動する `gh` だけで、WebView の CSP・Capabilities は変えない。nod はトークンを持たず、`GH_TOKEN` / `GITHUB_TOKEN` も足しも消しもしない。
  * `gh` は `PATH` 上の実行ファイル（Windows は `gh.exe` のみ）を、シェルを通さず引数の配列で起動する。プログラムはテストで差し替えられるように注入する。
  * 環境変数 `GH_PROMPT_DISABLED=1`・`GH_NO_UPDATE_NOTIFIER=1`・`GH_SPINNER_DISABLED=1`・`NO_COLOR=1`・`GIT_TERMINAL_PROMPT=0` を付け、継承した `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` / `GIT_PREFIX` を外す。`gh` の子の `git` にも効くよう `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n` で `core.hooksPath=<空の一時ディレクトリ>` と `core.fsmonitor=false` を渡し、PR の中身（追跡対象のフックフォルダ等）のスクリプトを checkout で動かさない。
  * nod が Git に書き込むのは `gh pr checkout <番号> --branch pr/<番号> --worktree <Core が決めたパス>`（取り込み）と、取り込んだ worktree での `--force` なしの `gh pr checkout`（fast-forward 更新）だけ。取り込みに失敗したら、その呼び出しで作られたパスに限って `git worktree remove --force` で片付ける。このほかに Git に書き込むのは仕様 012 の片付け（`GitRunner` の `git fetch --all --prune`・`git worktree remove`（`--force` なし）・`git branch -d`（PR で squash マージを確かめたときだけ `-D`）・`git worktree prune`、遅れているローカルのベースブランチの fast-forward（`git update-ref <新> <旧>`・その worktree での `git merge --ff-only`））と、仕様 017 の worktree 指定の安全な push（`git push` / `git push --set-upstream`、`--force` なし）だけで、どれも `core.hooksPath=<空の一時ディレクトリ>` でフックを動かさない。
  * 起動できない → `GhNotFound`、終了コード 4 → `NotAuthenticated`、GitHub のリモートがない → `NotGithubRepo`。それ以外の失敗は stderr を載せずに `GitCommandFailed`（サブコマンド名・終了コード・分類のみ）。タイムアウトは `pr list` / `pr view` 20 秒、`pr checkout` 120 秒。
* **操作の入口は nod のウィンドウだけ**: Git・GitHub に関わる操作（PR の取り込み・Update）や外部プログラムの起動は、nod の WebView のボタンから IPC 経由でだけ行う。CLI でできるのはリポジトリを開くこと（`nod [-e|-a|-r|-n] [path...]`）と `--help` / `--version` だけで、操作用のサブコマンド・ローカルの HTTP サーバー・URL スキーム（ディープリンク）は設けない。動いている nod に引数を渡すシングルインスタンスの仕組み（`tauri-plugin-single-instance`）も、受け取った引数を CLI と同じ解析・検証にかけ、「パスを開く」以外は何もしない。AI エージェントが nod を経由して書き込み操作をできないようにするため（エージェントが直接 `git` / `gh` を実行するかは、各エージェントの権限設定で制御する）。
* **ブラウザ起動境界（`infra/browser_opener.rs`）**:
  * 開けるのは Core の `GithubService` が検証した `https://github.com/` の URL だけ（ASCII の英数字と `-._~/?#&=%:+@!$,;`、2048 文字以下）。Infra でも先頭を確かめる。
  * Tauri の opener / shell プラグインと権限は足さない。新しいクレートも足さず、Windows `rundll32.exe url.dll,FileProtocolHandler`・macOS `/usr/bin/open`・Linux `xdg-open` をシェルを通さず起動する（`cmd /C start` は `&` 等を解釈するので使わない）。
* **Repository Root の境界（仕様 011）**:
  * IPC は `project_id`・許可 4 ファイル名・`RootOpenTarget` だけを受け取る。読み取りは Core の名前の完全一致判定の後、Project Files と同じ `FileTreeRoot::Project` / `resolve_in_project` を通す（新しいパス検証を作らない）。
  * ファイラー（`infra/folder_opener.rs`）には、Core の `EditorService::open_folder` で `build_launch` と同じ検証を通した `root_dir` だけを渡す。Windows の `explorer.exe` は `/` 区切りを開けず `,` を区切りとみなすので、`\` に戻して `raw_arg` で `"` で囲む。終了コードは見ない。
  * `NodService` はエディタ・ファイラーに、正規化済みの `root_dir` を `resolve_in_worktree(root_dir, "")` で解決した正規のパス（既存のフォルダ、OS の区切り）を渡す。`editor_launcher` は「`dunce::canonicalize` の結果と同じ綴り」を求めるため、`/` 区切りの正規化済み文字列のままでは Windows で拒否される。
  * `EditorService` は `EditorPort` と `FolderOpenerPort` の両方を持つ（`EditorService::new(editor, folder)`）。`NodService` は `FolderOpener` を内部で組み立てる（`GhRunner` / `BrowserOpener` と同じ扱い）。
  * `is_bare_parent` は `RepoService::is_bare()`（`git worktree list` の 1 回だけ。`dirty_count` / `viewed_count` は集計しない）から渡す。

* **外部エディタ境界（`infra/editor_launcher.rs`）**:
  * `ExternalEditor` enum（`Code` / `Cursor` / `Zed` の 3 種のみ）からのみ実行バイナリ名を決定し、ユーザー入力文字列を直接コマンド名にしない。引数として渡すパスは `path_guard` で検証済みかつ `dunce::canonicalize` 済み（`\\?\` なし）の絶対パスに限定する。
  * **Windows `.cmd` 安全起動（CVE-2024-24576 / BatBadBut 対策）**:
    * ワークスペースで `rust-version = "1.77.2"` 以上を必須とする。
    * 実行バイナリ探索は `PATH` 上の許可リスト対応 `.exe` / `.cmd`（例: `code.exe`, `code.cmd`, `cursor.exe`, `cursor.cmd`, `zed.exe`, `zed.cmd`）のみに限定し、`.exe` を優先する。`cmd /C` を自前で組み立てない。
    * 渡すパスに `cmd.exe` のメタ文字（`%`, `^`, `&`, `|`, `"`, `<`, `>`, `!`, `\r`, `\n`）が含まれる場合は起動を拒否し、`AppError::InvalidInput` を返す。
  * 起動処理は `EditorPort` トレイトで抽象化し、テスト時はモック実装を注入して実エディタを起動せずに検証する。
* **OS 差異の吸収（macOS / Windows 11 / Linux）**:
  * **状態保存先**: macOS `~/Library/Application Support/nod/state/`、Windows `%APPDATA%\nod\state\`、Linux `$XDG_DATA_HOME/nod/state/`（未設定時 `~/.local/share/nod/state/`）。設定 `settings.jsonc` は Windows `%APPDATA%\nod\`、macOS `~/Library/Application Support/nod/`、Linux `$XDG_CONFIG_HOME/nod/`（未設定時 `~/.config/nod/`）。Windows のインストーラー版の本体（`%LOCALAPPDATA%\nod`）とは分ける。
  * **シェル起動**: macOS は `$SHELL`（フォールバック `/bin/zsh`）、Linux は `$SHELL`（フォールバック `/bin/sh`）、Windows は `pwsh.exe`（フォールバック `powershell.exe`）。Windows における `pwsh.exe` の `PATH` 上の存在確認は I/O のため Infra（`pty_manager.rs`）で行い、判定結果（`has_pwsh: bool`）のみを Core（`features/terminal/service.rs`）へ渡す。同様に `$SHELL` の読み取り（`std::env::var`）と OS 判定（`cfg!(target_os)`）も Infra で行い、Core は `OsKind`・`shell_env: Option<String>`・`has_pwsh` を引数で受け取る純粋関数とする（全 OS の分岐を任意の OS 上で単体テストできるようにするため）。
  * **パス表現・正規化手順**:
    * ドメインモデル上の相対パスは常に `/` 区切りに正規化する。
    * 絶対パス（`RepoContext.root_dir`, `bare_dir`, `WorktreeInfo.path` 等）は Infra 層で `dunce::canonicalize` により Windows の `\\?\` プレフィックスを外し、区切り文字を `/` に統一し、Windows ドライブ文字（`c:/...` 等）を大文字（`C:/...`）に揃え、ルート以外の末尾 `/` を除去した文字列へ統一する。Core の `worktree_id` 計算は、この正規化済み文字列のみを入力とする。
  * **アトミック書き込み**: Windows の一時ファイルリネーム時の共有違反（`PermissionDenied` 等）に対し、短いバックオフで最大 3 回リトライする。
  * **PTY 終了・上限**: 同時セッション数上限は `MAX_PTY_SESSIONS = 16`。起動時 `cwd` は検証済み `worktree.path`（Repository Root では検証済みの `root_dir`）に固定する（起動後の対話シェル内での `cd` はシェル仕様上の範囲として許容）。セッションクローズおよび `RunEvent::Exit` では終了要求を送って猶予時間（既定 800ms、上限 1000ms、まとめて閉じるときは共有）待ち、残った子プロセスを `kill` + `wait` してゾンビプロセスを残さず、セッション専用の Tauri Channel はシェル起動前に登録し、出力と終了を配信する。終了通知は 1 セッションにつき最大 1 回とする。
    * PTY の子プロセスの状態確認と回収をセッション登録簿のロックで直列化する。読み取りは専用スレッド、書き込みはセッションごとのロックで行うため、入出力待ちの間も子プロセスを終了できる。ウィンドウ破棄時はそのラベルの新規登録をイベントループ上で停止してから、そのウィンドウのセッションの終了・回収を別スレッドで行う（猶予時間の待機でほかのウィンドウを止めない）。アプリ終了時は、終了中のものを含めて残った全セッションを同期して回収する。
    * 終了中のセッションは回収まで登録簿に残し、終了要求は 1 回だけ送る。後から来た `pty_close` やまとめて閉じる処理は、自分の猶予時間まで待って残っていれば強制終了する。Windows の `MasterPty` の破棄（`ClosePseudoConsole`）は、Windows 11 24H2 より前では接続中のプロセスが終わるまで戻らないことがあるので専用スレッドで行い、その戻りを待たずに猶予時間を数え、出力の読み取りは続ける。

### WebView の選択状態とターミナル連携

* `ui/app.js` が選択中の worktree・タブ・ファイルと取得結果を保持する。コミットと範囲のセレクタには解決済み SHA を格納し、`viewed` 更新にはそのスコープの正規化キーと一覧の内容ハッシュを渡す。更新後の一覧と進捗は IPC から再取得する。
* Unified と Split は同じ Git パッチを使う。Split はハンク内で削除と追加を左右に対応させ、表示するパッチを UTF-8 境界で 1 MiB に制限する。
* 選択は `state.worktree`（`WorktreeInfo`）と `state.root`（`{ projectId }`。Repository Root を選んでいるときだけ非 `null` で、そのとき `state.worktree` は `null`）の 2 つで持ち、仕様 011 §3.5 の `{ kind: "worktree", id }` / `{ kind: "root", projectId }` は `selectionTarget()` が組み立てる（既存の `state.worktree` を参照する処理をそのまま使うため）。Repository Root の選択は `selectRoot(projectId)`、worktree の選択は今までどおり `selectWorktree` で、どちらも相手の状態を消す。`refreshRepository` は表示中のプロジェクトが Repository Root のプロジェクトのままなら選択を保ち、違えば先頭の worktree を選ぶ。Repository Root のファイルは `kind: "root-file"`・`source: { projectId }` で開き、`read_root_markdown_file` で読む（履歴から開くときは `selectRoot` で選び直す）。
* 起動時の初期選択と異なる対象への切替時に、`window` が `nod:worktree-changed` を通知する。`event.detail` は `{ worktree, root }` で、`worktree` は選択中の `WorktreeInfo`（選択可能な worktree が無い・Repository Root を選んでいる場合は `null`）、`root` は Repository Root を選んでいるときだけ `{ projectId }`（ほかは `null`）。統合ターミナルの新規タブは作成時の選択中 worktree（Repository Root を選んでいれば `root_dir`）で起動する。ペインを隠したり worktree を切り替えたりしても既存のセッションは継続する。
* タブごとに UTF-8 デコーダと ANSI パーサーの状態を保持する。出力は基本 SGR を反映したテキストとして追記し、未対応のカーソル制御や OSC を読み捨てる。長時間の出力でも WebView の保持量を抑えるため、タブごとに最大 256 Ki UTF-16 コード単位かつ 4,096 個のスタイル付きテキスト要素を保持する。表示領域と等幅フォントの計測値から PTY サイズを更新する。
* 通常入力と IME の変換確定は同じ処理で入力欄の値を送信してクリアする。変換中は送信を保留し、確定文字列と後続の Enter はセッションごとの書き込みキューで順序を保つ。
* 修飾キーが Shift だけの `Shift+Enter` は、xterm.js の既定（`\r` で送信）を止めて `ESC CR`（`\x1b\r`、Alt+Enter と同じ並び）を送る。Claude Code / Codex CLI / Gemini CLI / Antigravity などの AI CLI の入力欄で、送信せずに改行を入れるため（VS Code の統合ターミナルで AI CLI が使う設定と同じ並び）。IME の変換中は扱わない。

## 5. テスト戦略

1. **単体テスト（`crates/nod-core`）**:
   * `worktree list --porcelain` パース、Untracked 疑似 Unified Diff 生成、バイナリ判定・2MB 切り詰め、`viewed` の Stale Reset / 7 日 GC（偽時計 `FakeClock` 使用）、検索クエリ検証、エディタ許可リスト検証を I/O なしで高速にテストする。
2. **結合・セキュリティテスト（`src-tauri/tests/`）**:
   * 一時ディレクトリに実 `git init --bare -b main` + 複数 `git worktree add` フィクスチャを構築し、Uncommitted（Staged / Unstaged / Untracked 含む）・Commit・Range の差分、viewed 永続化と再編集後の Stale Reset、worktree 指定/横断検索、`path_guard` の `..` およびシンボリックリンク脱出拒否、`-` 始まり ref 拒否、PTY の入出力・リサイズ・終了回収を検証する。
   * **テスト用 Git 環境の隔離（必須）**: 結合テスト・E2E テストの Git フィクスチャ作成ヘルパーでは、開発者のローカル git 設定（`commit.gpgsign`, `init.defaultBranch`, `user.name` 未設定, hooks 等）の影響を遮断するため、以下を必ず固定する：
     * フィクスチャは `tempfile::tempdir()` で OS の一時ディレクトリに置き、開発用チェックアウトの親 Git リポジトリ・無視ルールと、Windows ツールチェーンで WSL 上のチェックアウトを参照したときの UNC パスから隔離する
     * `GIT_CONFIG_GLOBAL` にテスト用の一時空ファイルを指定
     * `GIT_CONFIG_NOSYSTEM=1` を設定
     * `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME`, `GIT_COMMITTER_EMAIL`（例示用の値: `"Test User"`, `"test@example.com"`）を設定
     * `git init -b main` / `git init --bare -b main` を明示指定し、必要に応じ `-c core.hooksPath=`（空ディレクトリ等）で hooks を無効化
   * **実時間を待たない**: 時計・GC・タイムアウトは差し替え可能にし、1 テスト数秒以内で完結させる。
   * **ユーザーデータを汚さない**: `viewed_repo`・`projects_repo`・`settings_repo` の保存先ベースディレクトリは結合・E2E テストで必ず `tempfile` の一時ディレクトリを注入し、実ユーザーの OS データディレクトリへ書き込まない。
3. **アーキテクチャ検査**:
   * `cargo clippy --workspace --all-targets -- -D warnings`（`crates/nod-core/clippy.toml` 有効）および `src-tauri/tests/architecture.rs` により、依存違反を自動検知する。
4. **完了検証コマンド**:
   * `cargo fmt --all --check`
   * `cargo clippy --workspace --all-targets -- -D warnings`
   * `cargo test --workspace`

## 6. 設計判断・ハマりどころメモ（ADR）

* **Annotate のキャッシュは開いているファイルとスコープに紐付ける** — Diff レイアウトや Markdown 表示を切り替えても取得中・取得済みの blame を再利用する。ファイルを開き直すと内容と対応する blame を取得し、別の選択に切り替わった後の応答ではビューアを再描画しない。Markdown プレビューでは各ブロックの左に元のソース行の blame を並べる。

* `2026-12-03`: **Cargo workspace（`crates/nod-core` + `src-tauri`）を採用** — `04_architecture_rules.md` §5-B に従い、Core 層への OS / FS / UI 依存混入を `Cargo.toml` と `clippy.toml` でコンパイル・Lint 時に確実に防止するため。
* `2026-12-03`: **フロントエンドは Node.js ビルド不要の Vanilla JS + 軽量ターミナルを採用** — ビルドツールチェーンを Rust のみに限定して環境依存を最小化するため。フル TUI（`xterm.js` セルフホスト同梱等）は MVP 後の拡張余地として残す。
* `2026-12-05`: **xterm.js と Fit Addon を配布物に同梱** — Windows ConPTY のカーソル位置問い合わせに応答し、対話 CLI の画面制御を処理する。起動前に作成した Tauri Channel で出力を受け取る。実行時の外部通信とフロントエンドのビルドは不要。
* `2026-12-07`: **`release.ps1` を `main` 上での一発リリースに対応** — `main` 上で `pwsh ./release.ps1 patch|minor|major` を実行すると、バージョン更新・`Cargo.lock` 更新・コミット・タグ作成・`git push --atomic`（`main` とタグ）を一括で行うようにし、既存の PR 経由コマンド（`bump` / `tag`）も残した。また、既存タグがアプリバージョンより先行している場合は最新タグを基準に次バージョンを算出するようにした。
* `2026-12-05`: **CI とリリースを GitHub Actions で回す** — `ci.yml` は PR のときだけ、Ubuntu 22.04 と Windows で `cargo fmt --all --check`（Ubuntu のみ）・clippy・test を回す。`release.yml` は `v*` タグの push で、タグとアプリのバージョンが一致するかを確かめてから GitHub Release を下書きで作り、Windows（`build-windows.ps1` をそのまま使う）・macOS（arm64 / x64 の dmg）・Linux（AppImage / deb）のビルドを添付する。公開は下書きを見てから手で行う。バージョンを上げるのとタグを打つのは `release.ps1`（`bump patch|minor|major` はブランチで 2 つのファイルと `Cargo.lock` を上げてコミット、`tag` は最新の main で `v<version>` を作って push）で行い、main は PR でしか変えられないので 2 段に分ける。Tauri CLI は Node.js を使わず、バージョンを固定した公式バイナリを SHA-256 で確かめて使う。Rust のツールチェーンはバージョンを固定し、新しい clippy の lint で CI が急に落ちないようにする。main はルールセットで削除・force push を禁止し、PR と CI の成功を必須にする（管理者は飛ばせる）。
* `2026-12-09`: **Repository Root を Worktrees 一覧の選択肢にし、PTY をグレースフルに閉じる**（仕様 011）— worktree を cwd にすると `reifu` の検証フックや走査で AI エージェントとの設計相談が重くなるため、`root_dir` を選べるようにし、選択中は差分・コミット・worktree のツリーを取らない軽量モードにした。読めるのは `root_dir` 直下の `STATUS.md` / `HANDOFF.md` / `BASE.md` / `AGENTS.md` の完全一致だけで、IPC は `project_id` とファイル名だけを受け取る（WebView から任意パスを受け取らない方針を維持）。新しい Core の機能 `features/root` は `repo` に依存せず（`root` → `diff` / `editor` の一方向）、一覧と読み取りは Project Files の `FileTreeRoot::Project` を使い回して、境界の検証（リンク・綴りの別名・`root_dir` の変化）を 2 か所に持たない。PTY は即 `kill` せず終了要求 → 猶予時間 → 強制終了とし、AI エージェントのセッション履歴の破損を防ぐ。Windows ではシェルに `exit` を書き込まず `ClosePseudoConsole` を使う（AI CLI の入力欄に文字が入るため）。
  * 実装（Phase 18b）: `PtyManager` の閉じる処理は `close(owner, id, timeout_ms)`・`close_window`・`close_all` の 3 つで、どれも対象の全セッションを登録簿のロックの中で「終了中」にして終了要求を 1 回だけ送り、ロックの外で 1 つの期限まで 10ms ごとに `try_wait` し、残ったものだけ強制終了する。結果は `CloseReport`（`pub(crate)` の `forced`）で返し、IPC は `()` のまま。猶予時間の既定値は `PtyManager::close_timeout`（800ms）。ウィンドウ破棄では `mark_window_closed` をイベントループ上で呼び、`close_window` は `std::thread::spawn` の別スレッドで呼ぶ。
  * `portable-pty` 0.9 の ConPTY は `PsuedoCon` を `Arc<Mutex<Inner>>` で master と slave が共有するが、`spawn` の終わりで slave を落とすので master が最後の参照になり、master を落とせば `ClosePseudoConsole` が呼ばれる（子プロセスのハンドルや出力の読み取り口は `PsuedoCon` を持たない）。追加の対処は要らない。
  * `portable-pty` の Unix の `Child::kill` は `SIGHUP` を送ってから最大 200ms 眠ってから `SIGKILL` する。登録簿のロックの中でセッションごとに眠ると、まとめて閉じるときに猶予時間を共有できず他のセッションの入出力も止まるので、Unix の強制終了は `libc::kill(pid, SIGKILL)` を直接送る（Windows は今までどおり `TerminateProcess`）。
  * 起動直後でまだ読み込み中の PowerShell は `CTRL_CLOSE_EVENT` を猶予時間内に処理しないことがあり、その場合は強制終了になる（プロンプトが出た後なら数十 ms で自分から終わる）。自動テストはプロンプトを待ってから閉じる。
* `2026-12-05`: **Project Files は `root_dir` 内の worktree 外のファイルを読み、worktree の中は worktree の IPC に任せる** — `.bare` 構成の一番上（全 worktree と親フォルダの `AGENTS.md` など）を見渡せるようにしつつ、worktree の中のファイルの扱い（`path_guard` の基点・Annotate・`.gitignore` の判定・外部エディタ）を二重にしないため。`list_project_tree` / `read_project_file` は worktree の中のパスを `InvalidInput` で断り、UI は worktree のフォルダを開いたら `list_worktree_tree` / `read_worktree_file` に切り替える。合わせて、選択中の worktree の中身を表示するパネルを「All Files」から「Worktree Files」（設定名 `project_files` → `worktree_files`）に改めた。
* `2026-12-05`: **設定を `settings.jsonc` にし、データを本体と分ける** — 設定にコメントを書けるようにするため JSONC にし、Settings 画面の保存でコメントが消えないよう `jsonc-parser` の CST で変わった値だけを書き換える。WebView の `localStorage` にあったショートカットも `settings.jsonc` に集める。Windows のインストーラー版（NSIS・ユーザー単位）は本体を `%LOCALAPPDATA%\nod` に入れるため、データを `%APPDATA%\nod` に移し、VS Code・Cursor・Zed と同じく本体とデータを分けてアンインストールでもデータを残す。古い場所からは起動時に移し、本体のファイルには触れない。
* `2026-12-05`: **選んだ行は「パス:行」だけをターミナルへ貼り付ける** — エージェントはファイルを自分で読めるので場所だけで足り、`パス:行` はどのエージェントにも通じ、xterm.js の `term.paste` がブラケットペーストを扱うので、エージェントごとの対応が要らないため。新しい IPC は足さず、既存のターミナル入力（`pty_write`）を通す。Enter は送らず、制御文字を含むパス（改行入りのファイル名など）は送らない。送り先のタブの worktree が表示中と違えば絶対パスにして知らせるだけで止めない（1 つのセッションで複数のプロジェクトを扱うのは普通の使い方のため）。
  * Split の行選択は、両端が同じ列にある場合はその列の行に絞る。両端が別の列にある場合は、混在する範囲として変更後の行番号を優先する。
* `2026-12-05`: **1 つの nod に複数のウィンドウを持ち、CLI の起動はシングルインスタンスで集める** — `nod [path...]` のたびに別の nod が増えるのをやめ、開いているウィンドウを前に出す（`-e`、既定）・足す（`-a`）・入れ替える（`-r`）・新しいウィンドウ（`-n`）を選べるようにするため。ウィンドウの選び方は Core の純粋関数 `plan_open` にし、ウィンドウごとのプロジェクトの一覧は `NodService` がラベルをキーに持つ（IPC は `tauri::WebviewWindow` からラベルを得るので JS の引数は変えない）。`settings.json` と `viewed` は全ウィンドウで共有し、`projects.json` は `version: 2` で開いていたウィンドウも保存する。Windows のリリースビルドは GUI サブシステムのまま、`--help` / `--version` とエラーの出力時だけ `AttachConsole(ATTACH_PARENT_PROCESS)` で呼び出し元のコンソールに書く。
* `2026-12-05`: **GitHub の PR 連携は `gh` CLI を Rust 側から起動して行う** — トークンの保管と HTTP クライアントの依存を nod に持ち込まず、ユーザーが `gh auth login` 済みの認証（GitHub Enterprise を含む）をそのまま使うため。WebView の CSP（外部通信の遮断）は維持する。PR の差分は、既存の差分ビューア・`viewed`・ターミナルをそのまま使えるよう、`gh pr checkout --worktree` で既存の worktree の隣に `pr/<番号>` ブランチの worktree として取り込む（これが nod の初めての Git への書き込み）。ブランチがすでに手元の worktree にある PR は新しく作らずにその worktree を選ぶ。更新は fast-forward のみで、この時点では削除は nod では行わない（2026-12-08 の片付けで変更）。PR・CI のページは、Tauri の opener / shell 権限を足さずに、検証した `https://github.com/` の URL だけを OS の既定ブラウザで開く。取り込みの間は `GIT_CONFIG_*` でフックと fsmonitor を無効にし、フォークを含む PR の中身を信頼しない。
  * `gh pr checkout --worktree` は既存の worktree パスを再利用できるため、nod は `gh` の起動直前にも取り込み先の存在を確認する。失敗時は起動前になかった worktree と `pr/<番号>` ブランチだけを片付ける。更新では `--force` を渡さず、既存ブランチへの更新を `gh` の fast-forward 処理に委ねる。
* `2026-12-03`: **対象 OS に Linux を追加** — 開発・CI 環境（Linux）でのビルド・結合テスト・PTY 検証を一貫して実行できるようにするため（XDG 状態パスと `/bin/sh` フォールバックを明文化）。
* `2026-12-03`: **`open_in_external_editor` を許可リスト制で MVP に含める** — 任意コマンド実行リスクを防ぎつつ、レビュー中に気になった箇所をすぐ慣れたエディタで開ける実用性を確保するため。許可リストは `Code` / `Cursor` / `Zed` の 3 種に統一し、`EditorPort` 経由でテスト可能にする。
* `2026-12-03`: **Core ポートトレイト導入と `app.rs` の薄い DI 配線化** — 3 層規約を厳守し、業務ロジック（`viewed_count` 集計・Stale Reset・Range diff 組立・50 件フォールバック）が `clippy.toml` 対象外の `src-tauri/src/app.rs` へ漏れて第 4 層化することを防ぐため。
* `2026-12-03`: **Core ポートは同期トレイト（`Send + Sync`）、`git_runner` は `std::process::Command` + 待機スレッド、コマンド層は `spawn_blocking` を採用** — Core クレートに `tokio` を依存させず、かつ Tauri の非同期コマンド内で `block_on` による panic やワーカースレッド飢餓を防ぐため。トレイトオブジェクト（`Arc<dyn ...>`）での DI 配線もシンプルに保てる。
* `2026-12-03`: **Git ポートを `RepoGitPort` / `DiffGitPort` に分割し、`worktree_id` 解決を `RepoService::resolve_worktree` に一本化** — `repo` → `diff`（`viewed_count` 集計）と `diff` → `repo`（Git ポート・ref 検証・worktree 解決）の循環依存を防ぐため。`diff` / `search` / `editor` / `terminal` は解決済み `WorktreeInfo` を受け取る。
* `2026-12-03`: **WSL で Windows 側 Rust ツールチェーンを使う場合は `CARGO_INCREMENTAL=0`** — Linux 側に Tauri の前提パッケージがない WSL 環境では Windows の `cargo.exe`（MSVC）で `\\wsl.localhost\...` 上のワークスペースをビルドできるが、UNC パスはインクリメンタルコンパイルのロックファイルを作れずに失敗するため（`WSLENV=CARGO_INCREMENTAL` で引き渡す）。`crates/nod-core/clippy.toml` の禁止ルールが実際に効くことは、Core に一時的に `println!` / `std::fs::read` 等を書いて clippy がエラーにすることで確認済み。
* `2026-12-03`: **`MAX_UNTRACKED_FILES` と `status -z` パーサーは `diff` が持ち、`repo` は `dirty_count` 算出でそれを再利用する** — `diff` から `repo` を参照すると循環するため、下流の `diff` に置いて `repo` → `diff` の向きで共有する。`RepoService::new` は `Arc<DiffService>` を受け取り `viewed_count` 集計を委譲する。
* `2026-12-03`: **`viewed` の GC と読み込み→変更→保存の直列化は Core の `ViewedService`（`std::sync::Mutex`）が担い、`ViewedStore`（Infra）は load/save と破損時 `.bak` 退避のみ** — 並行 `set_file_viewed`（`spawn_blocking` で並列実行される）の更新消失を防ぎ、GC という業務判断を Infra に置かないため。
* `2026-12-03`: **Infra 前半（Phase 2a）の実装で確定した細部** — `GitRunner::new(git_dir)` はリポジトリ全体のコマンド（`worktree list` / `symbolic-ref` / `show-ref` / `for-each-ref`）を `.bare` / `.git` ディレクトリを cwd にして実行し、worktree 単位のコマンドは各呼び出しの `worktree_path` を cwd にする。`worktree list --porcelain` の `worktree <path>` 行は `path_guard::normalize_path`（消えた worktree は文字列正規化のみ）で書き換えてから Core へ返す。設定・環境による出力破壊を防ぐため、仕様の固定引数に加えて `diff` に `--literal-pathspecs`（`*` 等を含むファイル名を glob 扱いしない）と `--src-prefix=a/ --dst-prefix=b/`（`diff.mnemonicPrefix` 対策）、`log` に `--no-show-signature`（`log.showSignature` 対策）を付け、継承した `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` / `GIT_PREFIX` を外す。ref 引数の `-` 始まりは Core の検証に加えて Infra でも `AppError::InvalidInput` で拒否する（多重防御）。`show` の不在判定は失敗時のみ `cat-file -e <rev>:<path>` で確かめる（ロケール依存の stderr 文言に頼らないため）。Git の stderr は内部パスを含み得るため、エラーメッセージにはサブコマンド名と終了コードだけを載せる。`path_guard::resolve_in_worktree` は、解決後に worktree 内の `.git` / `.bare` を指すシンボリックリンクと、検証できない壊れたリンクも `PathOutOfBounds` にする。
* `2026-12-03`: **Windows のシンボリックリンクテストはジャンクションで代替する** — 開発者モードでない Windows ではシンボリックリンク作成が `ERROR_PRIVILEGE_NOT_HELD`（1314）で失敗するため、`security_guard.rs` はディレクトリリンクを `mklink /J`（ジャンクション。`dunce::canonicalize` で同様に解決される）で作り直す。ファイルへのリンクはジャンクションで作れないので、その 1 件のみ特権がない環境では検査を省き、ディレクトリ経由の脱出で境界を検証する。
* **シングルインスタンスの転送失敗** — `tauri-plugin-single-instance` 2.5.5 を `vendor/` に置き、Windows のウィンドウメッセージ、Linux の D-Bus、macOS の Unix ソケットで転送を確認できなかった場合に通常起動を継続できるようにした。転送先が残っていれば次の要求もその転送先に届く。macOS は Unix ソケットで双方のユーザー ID を照合する。WebView 向けのプラグイン権限は不要。
* `2026-12-07`: **CI ポーリングは UI 側で既存 `list_pull_requests` を呼び、Windows ユーザー PATH は NSIS フックから環境変数経由で更新する** — ポーリングのために新しい IPC・バックグラウンド常駐スレッド・CSP 変更を増やさず、UI がプロジェクト単位のタイマーと 60 分上限を管理して既存の `list_pull_requests` を再実行する。`Ctrl+A`（`Cmd+A`）は入力欄・統合ターミナル以外でテキスト／差分表示中（`.code-grid` / `.markdown-preview`）のみ本文を Range 選択し、行番号・blame 列・`.split-heading` は `user-select: none` で除外する。Windows NSIS インストーラーは `ReadRegStr` の 1024 文字切り詰めとコマンドインジェクションと PATH 乗っ取りと `REG_EXPAND_SZ` 破壊を避けるため、`$INSTDIR` を環境変数で渡してフルパス `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"` から `DoNotExpandEnvironmentNames` / `ExpandString` で `HKCU\Environment\Path` を更新・削除し、`WM_SETTINGCHANGE` を送信する。
* `2026-12-08`: **統合ターミナルのタブ切替で `display: none` を使わず、`term.resize` → `pty_resize` の順に統一し Windows では `windowsPty` を指定する** — 非アクティブタブに `hidden`（`display: none`）を使うと Chromium / WebView2 が `.xterm-viewport` の `scrollTop` を `0` にリセットして表示寸法も失うため、`visibility: hidden` + `inert` + `aria-hidden` と絶対配置でレイアウト・スクロール位置を保持し、選択復帰時に `term.refresh` を呼ぶ。リサイズ時は ConPTY の再描画が旧サイズのバッファへ書き込まれないよう `term.resize` 後に `pty_resize` を呼び、Windows では `windowsPty: { backend: "conpty", buildNumber: 22000 }` を渡してリサイズ時のスクロールバック引き戻しと ConPTY 側の再描画の衝突を防ぐ。
* `2026-12-08`: **worktree・ローカルブランチの片付けを nod から行う（仕様 012）** — AI エージェントの並列実装で溜まる worktree とブランチを nod の外で 1 つずつ消す手間をなくすため、「削除は nod では行わない」の方針を変える。安全側に倒し、削除前に Core が分類を取り直して `Selectable` のものだけを消し、`git worktree remove --force` は使わず、`git branch -D` は `-d` に断られ、PR が `MERGED` でその `headRefOid` がブランチの先頭と同じ（squash マージ）で、先頭が分類のときから変わっていないときだけに限る。`-d` は追跡先か実行場所の `HEAD`（bare なら `.bare` の `HEAD` ＝ローカルの `main`）としか比べないため、`origin/main` にマージ済みでもローカルの `main` が古いと断られる。これは `-D` の条件を広げずに、遅れているローカルの `main`・`master`・`develop`（と既定ブランチ）を一覧の一番上に出し、ユーザーが選んだものを fast-forward だけで追跡先に合わせてから消す流れで解く（ユーザーの判断で、消すときの安全策を「squash マージ以外は `-d` だけ」に保つため）。既定のチェックは `merged`（先頭が既定ブランチの first-parent の履歴の上にある、自分のコミットのないブランチは除く。bare から作ったブランチは作成が reflog に残らないため reflog の件数では判定しない）・`pr_merged`・`pr_closed`（PR の `headRefOid` がローカルの先頭と同じときだけ）・`upstream_gone`・`prunable` で、作業中のブランチはチェックなしで出す。保護は既定ブランチ・`main`・`master`・`develop` の固定と `settings.jsonc` の `worktree_cleanup.protected_branches`。`fetch` はボタンを押したときだけ行う。分類の責務は新しい `cleanup` 機能に置き、`github` → `repo` の既存の向きを崩さないよう `cleanup` → `repo` / `github` の向きだけを足す。

* `2026-12-08`: **片付け候補の比較 ref と worktree の照合** — ローカルブランチと追跡先は完全修飾の ref 名で照合する。比較用 ref が解決できないときは `merged` を判定せず、到達できないコミットをリモート追跡 ref と PR の状態で判定する。worktree の checkout 情報と dirty 状態は同じ `git worktree list` の記録から組み立て、ID で結び付ける。
  * ユーザーが選んだ stale の記録は `git worktree prune --expire=now` で片付ける。Git の既定の猶予期間に関係なく、フォルダが消えた直後の記録も対象になる。
* `2026-12-17`: **下部アクティビティバー・二分木 Split・制限なし最大化・ビューア非表示・左右 4 スロット横並び・D&D・横幅ピン留め・レイアウト復元・AI タイトル＆レジューム・Panel Manager（仕様 015）** — 左右サイドの縦アクティビティバーを廃止して下部 `#activity-dock` に小型ボタンで集約し（左下最左が `Top`、中央に `Bottom` とビューアトグル、右下最右が `Right` Slot 1）、左右ドックは 4 スロット（`1..=4`、上下は `1..=2`）まで設定可能にした。各ドックのスロットは既定で横並び（`row`。左は `1 | 2 | 3 | 4`、右は最右が position 1 となる `4 | 3 | 2 | 1`）とし、二分木（`LeafNode` / `SplitNode`）で管理することで同一ドック内の自由な横/縦 Split とドラッグリサイズを実現し、中央ビューアを非表示にした場合は残りの開いているドックが自動で全領域へ広がる（`viewer_visible` で初期表示も設定可能）。パネルヘッダー・ターミナルグリップ・Panel Manager からのポインタードラッグ（Tauri WebView2 のネイティブ D&D 干渉を避けるため Pointer Events を採用）でパネルの上下左右移動・中央スワップ・ドック間移動に対応し、各パネルの横幅ピン留め（`pinnedWidth`）および `layout.remember_layout`（既定 `true`）に応じた `localStorage`（`nod:workspace-layout:v1`）による再起動時の Split 構成・ドック幅・ピン留め・ターミナルタブ自動復元（Settings 保存・Panel Manager リセットで初期化）を実装した。ターミナルは複数ペイン構成へ拡張し、分割ペインを閉じる際は残存タブを他ペインへ退避して実行中シェルの誤終了を防ぐ。また、AI CLI（`claude` / `codex` / `gemini` / `agy` / `aider` / `opencode`）の起動コマンドと xterm.js `onTitleChange`（OSC 0/2）から会話タイトルを検出してタブ・パネル・Panel Manager へ自動同期し、商標保護のため公式ロゴではなく色分け文字バッジを表示する。復元された AI タブは 1 クリックの `↺ Resume`（または `terminal.auto_resume_ai` 有効時の自動実行）で許可リスト済みのレジュームコマンドにより会話を再開できる。最大化は `#maximized-host`（`grid-area: 1 / 1 / 4 / 4`）へ対象ペインを直接マウントすることで親の `overflow: hidden` やサイズ制約を受けずワークスペース全体へ広げ、ドック手動リサイズ上限（旧 600px / 700px・38cqw 等）も撤廃した。新パネル `panel_manager`（既定: `Right`, Slot 1, 初期非表示）は `Viewer` および配置先ごとに開いているパネルをツリー表示し、`nod:terminals-changed` イベント・`MutationObserver`・共通リネームダイアログでターミナルタブ名や表示ファイル名を同期する。IPC・CSP・Capabilities の変更は行わない。
* `2026-12-17`: **ワークツリー対応ターミナル送信・CI エラー抜粋＆失敗ジョブ Rerun・インラインバッチプロンプト（仕様 016）** — `sendLocation` / `pasteText` は現在表示中（または対象 PR）の worktree ID / パスに一致する稼働中ターミナルタブを優先選択し、別 worktree への誤送信を防ぐ。CI 失敗時は `gh run view <run_id> --log-failed` と `gh run rerun <run_id> --failed` を `GhPort` / `GhRunner` に追加し、Core 純粋関数 `extract_ci_error_excerpt` で ANSI・タイムスタンプを除去しつつエラー箇所＋前後コンテキストのみを 120 行 / 6 KB 上限で抜粋して `nod` 内で表示・ターミナル送信・失敗ジョブ再実行できるようにした（IPC コマンド 2 件追加、計 49 件）。また、`.viewer-bar` から旧 `Send to terminal` ボタンを外し、Diff / ファイルの選択行直上にフローティングピル（`+ Prompt` / `→ Terminal`）、行直下のインライン入力欄＆ピン留めカード、複数ファイル横断の下部バッチ送信バーを実装した。
* `2026-12-17`: **Worktree 指定の安全な Git Push（仕様 017）** — AI エージェントに `git push` を禁止する運用で人間が `nod` から直接 push できるよう、`WorktreeInfo` に `is_detached` / `has_upstream` / `ahead_count` / `behind_count`（`git for-each-ref` 1 回の取得）を追加し、`RepoService::push_worktree` と `GitRunner::push_branch`（`--force` なし・`core.hooksPath=<空の一時ディレクトリ>`・60 秒タイムアウト・エラー分類）・IPC `push_worktree`（総 IPC 数 50 件）を実装した。Worktrees 一覧の各 worktree 横に `↑` / `↑N` ボタンを配置し、確認ダイアログ `#push-confirm-dialog`（既定ブランチ・behind・未コミット変更の警告付き）経由で安全に push できる。
* `2026-12-18`: **Worktree クリーンアップ前の開いているリソース確認と自動クローズ（仕様 018）** — Windows 等で `nod` 自身のビューア・編集タイマー・ターミナル・LSP サーバー（`current_dir(worktree_path)`）がフォルダをロックして `git worktree remove` が失敗する問題を防ぐため、`inspect_worktree_usage` IPC（総 IPC 数 51 件）と `LspRuntime::shutdown_worktrees` / `PtyManager::close_worktrees` を追加した。削除確認ダイアログ `#cleanup-confirm` で開いているビューア・自/他ウィンドウのターミナル・稼働中 LSP サーバーを一覧表示して `Close & Delete` の明示確認を取り、承認後にタイマー停止・ビューア解除・ターミナル終了・LSP 停止をすべて完了してから `git worktree remove` を実行する。
