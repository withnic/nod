# 001_initial_mvp — nod 初回 MVP 受け入れチェックリスト

> 参照: `docs/design/01_project_overview.md`, `docs/design/02_data_modeling.md`, `docs/design/03_architecture.md`, `docs/design/04_architecture_rules.md`
> 確認方法の区分: `[自動テスト]` = `cargo test --workspace` / `clippy` / `fmt` で検証、`[手動確認]` = 実機・デスクトップ UI で検証（手順は `README.md` の「手動確認手順」セクションに記載）。

## 1. プロジェクト骨格・アーキテクチャ規約

- [x] `[自動テスト]` ルート `Cargo.toml` が Cargo workspace（`crates/nod-core`, `src-tauri`、`rust-version = "1.77.2"` 以上）として構成され、`src-tauri/Cargo.toml` に `[[bin]] name = "nod"` と `[lib] name = "nod_lib"`（`crate-type = ["rlib"]`）が設定され、`src-tauri/tests/architecture.rs` で `Cargo.toml`（`rust-version`・`[[bin]] name = "nod"`）、`tauri.conf.json`（`identifier`・`frontendDist: "../ui"`・`withGlobalTauri: true`・`connect-src` に `ipc:` / `http://ipc.localhost` を含む CSP・アイコン実在）、`capabilities/default.json`（`windows: ["main"]`、`core:window:default` のみ）が機械検証され、ビルド・テストできる
- [x] `[自動テスト]` `crates/nod-core/clippy.toml` で `std::fs` 系（ワイルドカードでなく関数・型を個別列挙）, `std::process::Command`, `std::net` 系, `std::env::var`, `println!`, `SystemTime::now` 等の禁止ルールが設定され、`src-tauri/tests/architecture.rs` の必須エントリ検査および `cargo clippy --workspace --all-targets -- -D warnings` で検証される
- [x] `[自動テスト]` Core 層に最小限の同期ポートトレイト（`Send + Sync`: `RepoGitPort`, `DiffGitPort`, `ViewedStore`, `WorktreeFsPort`, `SearchPort`, `EditorPort`, `Clock`）が定義され、機能間依存が `repo` → `diff` → `viewed` の一方向のみ（`diff` は `repo` を import しない）であり、業務ロジック（`resolve_worktree`・`viewed_count` 集計・Stale Reset・Range diff 組立・50 件フォールバック・`viewed` GC と更新の直列化）が `crates/nod-core/src/features/*/service.rs` の単体テストで検証されている
- [ ] `[手動確認]` `src-tauri/src/app.rs` が Core サービスへ Infra 実装を注入する薄い DI 配線のみに留まり、業務判断が漏れ出していないこと
- [x] `[自動テスト]` `src-tauri/tests/architecture.rs` で Presentation 層（`commands/` と `main.rs`）の直接 I/O・プロセス実行が禁止されている
- [x] `[自動テスト]` `crates/nod-core/src/features/lsp/` に将来拡張用の `LspLocation`, `LspServerConfig`, `LspManager` トレイトが予約定義されている（実プロセス起動はなし）

## 2. セキュリティ・ファイル基盤（Infra）

- [x] `[自動テスト]` `path_guard` が `dunce::canonicalize`（`\\?\` 除去・`/` 統一・ドライブ文字大文字統一）を用いてパスを正規化し、`Component::ParentDir`（`..`）・絶対パス・`\` 区切り・NUL 文字・`.git` / `.bare` 配下（Windows の `.git.` / `.git ` / `GIT~1` 別名含む）・シンボリックリンク脱出を `AppError::PathOutOfBounds` で拒否し、`foo..bar` 等の正当なファイル名は許可する
- [x] `[自動テスト]` `searcher` およびツリー取得が `follow_links(false)` で動作し、worktree 外を指す symlink をたどらない。また差分・ハッシュ算出では `symlink_metadata` + `read_link` によりリンクをたどらず、未追跡の worktree 外 symlink があっても `list_worktree_diff` が成功して外部ファイルの中身が出ない（`read_worktree_file` 直接指定時は `PathOutOfBounds` で個別拒否）
- [x] `[自動テスト]` `atomic_fs` が同一ディレクトリ内一時ファイル + `sync_all()` + `rename()`（Windows リトライ付）でアトミック保存できる
- [x] `[自動テスト]` `git_runner` が `std::process::Command` + 待機スレッドタイムアウトで動作し、共通で `GIT_OPTIONAL_LOCKS=0`・`GIT_TERMINAL_PROMPT=0`・`-c core.quotepath=false -c diff.noprefix=false -c core.fsmonitor=false` を付与し、`status` に `--untracked-files=all`、diff 系に `--no-ext-diff --no-textconv --no-color -M`、`log` 系に `--no-color` と NUL 区切り `--format` を付与し、LF 正規化をメタデータ出力のみに限定（blob / diff 本文は生バイト保持）する。`color.ui=always` / `diff.external` 設定リポジトリでの出力安定性、`-` 始まり ref 拒否、stdin を `Stdio::piped()` で開いたまま保持する決定論的タイムアウト＆子プロセス回収、`git` 実行不能時のエラー返却を検証できる

## 3. リポジトリ・Worktree・コミット・差分機能

- [x] `[自動テスト]` `get_repo_context()` が引数なしで CLI 起動時に確定した起動リポジトリのみを返し（WebView から任意パスを開けない）、`.bare`（bare エントリは worktree 一覧から除外）および通常リポジトリの worktree 一覧（`id`, `branch`, `head_sha`, `base_commit_sha`, `dirty_count`, `viewed_count`）を取得できる
- [x] `[自動テスト]` デフォルトブランチ自動解決（`origin/HEAD` → `main` → `master` → 先頭ブランチ）と `merge-base` からのコミット一覧取得（`--reverse` 古い順、`merge-base` 未解決または `merge-base == HEAD` のときは直近 50 件 `--reverse` フォールバック、空リポジトリ時は `[]`）ができる
- [x] `[自動テスト]` `Uncommitted`（Staged / Unstaged / ネスト未追跡ファイルを含む Untracked 統合、HEAD 未作成時は空ツリー比較）、`Commit`（40 桁 SHA 正規化）、`Range`（`base_ref=from`, `target_ref=to` 個別検証＆`<from_sha>..<to_sha>` 正規化）の 3 スコープで差分一覧・詳細（Rename `-z`・Copy・TypeChange・Unmerged `UU` 対応）を取得できる
- [x] `[自動テスト]` 先頭 8KB に `0x00` を含むバイナリファイルを安全スキップし、テキスト 2MB（Split 用 1MB）超を UTF-8 境界で安全切り詰めできる
- [x] `[自動テスト]` 存在しない `worktree_id` を指定した場合に `AppError::NotFound` を返す

## 4. `viewed` 永続化・Stale Reset・GC

- [x] Viewed のチェックと進捗はその場で更新し、ファイル一覧を再読み込みせずに保存する。保存に失敗した項目だけ元に戻し、エラーを表示する。
- [x] Changed Files で開いているファイル名にフォーカスがあるとき、Enter で Viewed にする。全件 Viewed の場合は「All viewed」と表示し、worktree の進捗バーを太くして色を変える。

- [x] `[自動テスト]` `viewed` 状態が OS 標準データディレクトリ配下の `<repo_root_sha256_16>.json` にアトミック永続化され（macOS / Windows / Linux XDG 対応）、`viewed=false` 時はエントリが削除される
- [x] `[自動テスト]` `set_file_viewed` がスコープ別の `target_ref` 形式および 64 桁 hex の `content_hash` を検証し不正値は `AppError::InvalidInput`、不正な `path`（`..`・絶対パス・`.git` 配下等）は `AppError::PathOutOfBounds`、存在しない `worktree_id` は `AppError::NotFound` で拒否する
- [x] `[自動テスト]` `content_hash` が `uncommitted` では作業ツリーのバイト列（symlink はリンク先パス文字列）、`commit` / `range` では `git show <to_sha>:<path>` の blob 生バイト列から算出される
- [x] `[自動テスト]` 複数スレッドから並行に `set_file_viewed` を呼んでも、全エントリが保存され更新が消失しない（`ViewedService` の `Mutex` 直列化）
- [x] `[自動テスト]` ファイル再編集により `content_hash` が変化した場合、`viewed` が自動的に `false` へリセットされる（Stale Reset）
- [x] `[自動テスト]` `Clock` トレイト（`FakeClock`）を用いたテストで、604,799 秒は保持・604,800 秒（7 日以上）は次回保存時に GC 削除されることを実時間待ちなしで検証できる
- [x] `[自動テスト]` 破損 JSON または非互換 `version` の `viewed` ファイル読み込み時に `.bak` へ退避し、空状態から安全復旧する

## 5. ファイル閲覧・高速検索・外部エディタ起動

- [x] `[自動テスト]` 指定 worktree のディレクトリツリー一覧および任意ファイル全文（言語推定・バイナリ/2MB 保護付）を取得でき、`.git` 配下は拒否される
- [x] `[自動テスト]` `ignore` クレートにより、`hidden(false)`（`.github/` 等の隠しファイルを含め `.git` / `.bare` は除外）・`git_ignore(true)`（`.gitignore` 対象を除外）で、指定 worktree または全 worktree 横断（`"all"`）のファイル名検索（`file`）およびコード全文検索（`grep`、大文字小文字区別・正規表現・件数上限 1000・`line_text` 最大 512 文字切り詰め）ができ、検索パターンの境界値（空文字拒否・512 バイト超拒否・不正正規表現拒否・`max_results` クランプ）が機能する
- [x] `[自動テスト]` `open_in_external_editor` が許可リスト（`code` / `cursor` / `zed` の 3 種のみ）と検証済み絶対パス（`\\?\` なし・`cmd.exe` メタ文字拒否）のみを受け付け、テスト用 `EditorPort` モックで起動引数を検証できる

## 6. 統合ターミナル（`portable-pty`）& Tauri IPC 層

- [x] `[自動テスト]` `PtyManager` が検証済み `worktree.path` を `cwd` として OS 標準シェル（macOS `$SHELL`/`/bin/zsh`、Linux `$SHELL`/`/bin/sh`、Windows `pwsh.exe`/`powershell.exe` 判定は Infra で実施）を起動し、入出力エコー・同時セッション数上限（`MAX_PTY_SESSIONS = 16`）・`cols`/`rows` の `1..=1000` クランプ（`0→1`, `1001→1000`）とリサイズ・`write`/`resize` の未存在 `session_id` に対する `AppError::NotFound`・`close` の冪等性・終了通知が最大 1 回・`close()` / `close_all()` 後のプロセス終了回収を単体テストで検証できる
- [x] `[自動テスト]` Tauri v2 の全 13 個の IPC コマンド（`git_cmds.rs` は `spawn_blocking` で同期 `NodService` を呼び出し、`pty_cmds.rs` は起動時に渡した Tauri Channel で出力と終了を配信）が登録され、`src-tauri/tests/architecture.rs` で `lib.rs` の `generate_handler!` への全 13 コマンド登録、`tauri.conf.json`（`identifier`, `withGlobalTauri: true`, CSP）、および `capabilities/default.json`（`core:window:default` のみで余計な権限がないこと）が機械検証されている
- [ ] `[手動確認]` 実アプリ終了時（ウィンドウクローズ / `RunEvent::Exit` フック）に起動中の全 PTY 子プロセスが残留せず終了すること

## 7. WebView フロントエンド（`ui/`）・CLI 起動・E2E 検証

- [ ] `[手動確認]` `ui/`（`index.html`, `app.js`, `style.css`）が Node.js ビルド不要の Vanilla JS + CSS + HTML でデスクトップウィンドウ上に描画され、Worktree スイッチャー（dirty 件数・viewed 進捗バー・`Alt+1..9` 切替）、スコープ＆コミットセレクタ、ファイルツリー＆`viewed` チェック管理、Unified / Split 差分ビューア（キーワードハイライト付）、検索モーダル（`Ctrl/Cmd+P`, `Ctrl/Cmd+Shift+F`）、外部エディタ起動ボタン、統合ターミナル（複数タブ・タブ名変更・タブと背景の色分け・開閉/高さリサイズ・ANSI 制御・IME 確定文字列と Enter の順序・重複なし）が正常に動作する
- [x] `[自動テスト]` `nod [path]` CLI エントリーポイントの引数パース・パス検証・終了コード（`0` / `1` / `2`）判定が単体テストで検証されている
- [ ] `[手動確認]` Windows 環境でリリースビルド（GUI サブシステム）時の `--help` / stderr 挙動を確認し、注意事項が `README.md` に記載されている
- [x] `[自動テスト]` 実 `.bare` + 複数 worktree フィクスチャ上で一連のワークフロー（worktree 検出 → Uncommitted diff → `viewed` 登録 → 再編集後 Stale Reset → コミット履歴・範囲 diff → worktree 検索 → 外部エディタ検証（モック注入）→ PTY 実行）が `e2e_workflow.rs` で通過する
- [x] `[自動テスト]` `src-tauri/tests/architecture.rs` で `ui/app.js` の `invoke` 呼び出し名が 13 個の登録コマンドに含まれること、および `ui/*.js` に `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` が無いことが機械検証されている
- [x] `[自動テスト]` `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` がすべてグリーンである
