# 仕様 018: Worktree クリーンアップ前の開いているリソース確認と自動クローズ

## 1. 背景と目的

Windows 等の環境では、`nod` 自身が開いている worktree（表示中のビューア/編集タイマー、複数ペインや別ウィンドウの統合ターミナル、worktree を cwd にして起動中の LSP サーバー）がディレクトリハンドルを保持していると、`git worktree remove` が失敗したりフォルダ残骸が残ったりする。
クリーンアップ実行前に `nod` 内で開いているリソースをすべて検出してユーザーへ明示し、「閉じてよいか」を確認した上で、OK の場合にそれらを安全に閉じてからクリーンアップを実行できるようにする。

## 2. スコープ

* **対象**:
  * `WorktreeUsage` モデルと read-only IPC `inspect_worktree_usage`。
  * `LspRuntime::active_servers_for_worktrees` / `LspRuntime::shutdown_worktrees`（LSP プロセスの確実な停止・回収と診断/ドキュメントキャッシュ削除）。
  * `PtyManager::spawn_for_worktree` / `worktree_session_counts` / `close_worktrees`（全ウィンドウ横断での worktree 紐づき PTY 検出・終了）。
  * `delete_cleanup_items` 実行前のバックエンド側 LSP・PTY 終了保証。
  * `#cleanup-confirm` ダイアログでの「現在 nod で開いている項目」一覧表示と `Close & Delete` 確認、および削除前のビューア解除・タイマー停止・ターミナルタブ終了。
* **対象外**:
  * `nod` 以外の外部プロセス（VS Code・外部シェル等）の強制終了。

## 3. 詳細仕様

### 3.1 バックエンド（`crates/nod-core`, `src-tauri/`）

* `WorktreeUsage { worktree_id, lsp_servers, terminal_sessions_current_window, terminal_sessions_other_windows }` を `crates/nod-core/src/features/cleanup/model.rs` に定義する。
* `PtyManager` は `Session` に `worktree_id: Option<String>` を保持し（`pty_spawn` で `target_kind == Worktree` のとき設定）、`worktree_session_counts` と全ウィンドウ対象の `close_worktrees` を提供する。
* `LspRuntime` は `active_servers_for_worktrees` と `shutdown_worktrees` を提供し、対象 worktree の全 LSP セッションへ `shutdown` + `exit` + `kill`/`wait` を行い、`diagnostics` と `documents` キャッシュを削除する。
* IPC `inspect_worktree_usage(worktree_ids: Vec<String>) -> Result<Vec<WorktreeUsage>, AppError>` を追加する（1..=200 件、16 桁小文字 hex を検証。総 IPC 数 51 件）。
* IPC `delete_cleanup_items` は `nod.delete_cleanup_items(...)` を呼ぶ前に、対象 `worktree_id` に対して `state.lsp().shutdown_worktrees(...)` と `state.pty().close_worktrees(...)` を実行し、`nod` 自身が保持する全プロセスハンドルを解放する。

### 3.2 フロントエンド（`ui/`）

* `Delete (N)` クリック時に `confirmCleanup` が以下を収集し、1 件でも存在すれば `#cleanup-confirm-open` 警告枠に一覧表示する：
  * 表示中のビューア（`state.worktree`、開いているファイル名、未保存編集の有無）
  * 自ウィンドウ内の該当ターミナルタブ（`worktreeId` または正規化 `worktreePath` 一致）
  * `inspect_worktree_usage` で検出した稼働中 LSP サーバー名および別ウィンドウのターミナルセッション数
* 開いている項目がある場合はダイアログのタイトルを `"Close open items and delete?"`、実行ボタンを `"Close & Delete"` に切り替え、`Cancel` に初期フォーカスを置く。
* ユーザーが OK した場合は、`draftTimer` / `lspSyncTimer` 停止・編集モード解除・ビューア解除・自ウィンドウの該当ターミナルタブ終了を行った上で `delete_cleanup_items` を実行する。

## 4. 受け入れ基準

- [x] `[自動テスト]` `validate_worktree_ids`（件数 1..=200・16 桁小文字 hex 検証）と `LspRuntime::shutdown_worktrees`（対象 worktree のみキャッシュ除去）が単体テストで検証されている。
- [x] `[自動テスト]` `architecture.rs`（IPC 51 件一致・生 HTML シンク禁止）と `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` / `cargo test -p nod-core` が通過する。
