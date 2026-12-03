# 001_initial_mvp — nod 初回 MVP 受け入れチェックリスト

> 参照: `docs/design/01_project_overview.md`, `docs/design/02_data_modeling.md`, `docs/design/03_architecture.md`, `docs/design/04_architecture_rules.md`

## 1. プロジェクト骨格・アーキテクチャ規約

- [ ] ルート `Cargo.toml` が Cargo workspace（`crates/nod-core`, `src-tauri`）として構成され、ビルド・テストできる
- [ ] `crates/nod-core/clippy.toml` で `std::fs`, `std::process::Command`, `std::net`, `println!` 等の禁止ルールが設定され、`cargo clippy --workspace --all-targets -- -D warnings` で検査される
- [ ] `src-tauri/tests/architecture.rs` で Presentation 層（`commands/`）の直接 I/O・プロセス実行が禁止されている
- [ ] `crates/nod-core/src/features/lsp/` に将来拡張用の `LspLocation`, `LspServerConfig`, `LspManager` トレイトが予約定義されている（実プロセス起動はなし）

## 2. セキュリティ・ファイル基盤（Infra）

- [ ] `path_guard` が `..`・絶対パス・NUL 文字・シンボリックリンク脱出を `AppError::PathOutOfBounds` で拒否する
- [ ] `atomic_fs` が同一ディレクトリ内一時ファイル + `sync_all()` + `rename()`（Windows リトライ付）でアトミック保存できる
- [ ] `git_runner` がすべての読み取り系コマンドに `GIT_OPTIONAL_LOCKS=0` と `-c core.quotepath=false` を付与し、LF 正規化・タイムアウト・`-` 始まり ref 拒否を行う

## 3. リポジトリ・Worktree・コミット・差分機能

- [ ] `.bare` リポジトリおよび通常リポジトリを自動検出し、全 worktree 一覧（`id`, `branch`, `head_sha`, `base_commit_sha`, `dirty_count`, `viewed_count`）を取得できる
- [ ] デフォルトブランチ自動解決（`origin/HEAD` → `main` → `master` → 先頭ブランチ）と `merge-base` からのコミット一覧取得ができる
- [ ] `Uncommitted`（Staged / Unstaged / Untracked 統合）、`Commit`、`Range` の 3 スコープで差分一覧および詳細（Unified Diff + Split 用 Old/New）を取得できる
- [ ] 先頭 8KB に `0x00` を含むバイナリファイルを安全スキップし、テキスト 2MB（Split 用 1MB）超を UTF-8 境界で安全切り詰めできる

## 4. `viewed` 永続化・Stale Reset・GC

- [ ] `viewed` 状態が OS 標準データディレクトリ配下の `<repo_root_sha256_16>.json` にアトミック永続化される（macOS / Windows / Linux XDG 対応）
- [ ] ファイル再編集により `content_hash` が変化した場合、`viewed` が自動的に `false` へリセットされる（Stale Reset）
- [ ] `Clock` トレイトを用いたテストで、7 日経過した `viewed` エントリが次回保存時に GC 削除されることを実時間待ちなしで検証できる

## 5. ファイル閲覧・高速検索・外部エディタ起動

- [ ] 指定 worktree のディレクトリツリー一覧および任意ファイル全文（言語推定・バイナリ/2MB 保護付）を取得できる
- [ ] `ignore` クレートにより、指定 worktree または全 worktree 横断（`"all"`）でファイル名検索（`file`）およびコード全文検索（`grep`、大文字小文字区別・正規表現・件数上限 1000）ができる
- [ ] `open_in_external_editor` が許可リスト（`code` / `cursor` / `zed`）のみ受け付け、検証済みパスで外部エディタを起動できる

## 6. 統合ターミナル（`portable-pty`）& Tauri IPC 層

- [ ] `PtyManager` が検証済み `worktree.path` を `cwd` として OS 標準シェル（macOS `$SHELL`/`/bin/zsh`、Linux `$SHELL`/`/bin/sh`、Windows `pwsh.exe`/`powershell.exe`）を起動し、`write` / `resize` / `close` / `close_all` を実行できる
- [ ] 単体テストで PTY の入出力エコー・リサイズ・`close()` 後のプロセス終了回収を検証できる
- [ ] Tauri v2 の全 IPC コマンド（`git_cmds.rs`, `pty_cmds.rs`）・イベント（`pty-output://{id}`, `pty-exit://{id}`）・Capabilities・CSP・`RunEvent::Exit` 時の全 PTY 確実終了が実装されている

## 7. WebView フロントエンド（`ui/`）・CLI 起動・E2E 検証

- [ ] `ui/`（`index.html`, `app.js`, `style.css`）が Node.js ビルド不要の Vanilla JS + CSS + HTML で動作する
- [ ] Worktree スイッチャー（dirty 件数・viewed 進捗バー・`Alt+1..9` 切替）、スコープ＆コミットセレクタ、ファイルツリー＆`viewed` チェック管理、Unified / Split 差分ビューア（キーワードハイライト付）、検索モーダル（`Ctrl/Cmd+P`, `Ctrl/Cmd+Shift+F`）、外部エディタ起動ボタン、軽量統合ターミナル（複数タブ・開閉/高さリサイズ・基本 ANSI カラー）が実装されている
- [ ] `nod [path]` CLI エントリーポイントがパス検証・終了コード制御を含めて動作する
- [ ] 実 `.bare` + 複数 worktree フィクスチャ上で一連のワークフロー（worktree 検出 → Uncommitted diff → `viewed` 登録 → 再編集後 Stale Reset → コミット履歴 diff → worktree 検索 → PTY 実行）が E2E テストで通過する
- [ ] `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` がすべてグリーンである
