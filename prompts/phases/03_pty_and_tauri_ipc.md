# Phase 3: 統合ターミナル（`portable-pty`）& Tauri v2 IPC・Capabilities・CLI 起動

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/` の設計書に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/01_project_overview.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/001_initial_mvp.md`

## 前フェーズからの引き継ぎ

* Phase 1〜2 で `crates/nod-core` および `src-tauri/src/infra/`（PTY 以外）・`src-tauri/src/app.rs`（`NodService`）が完成し、実 `.bare` + 複数 worktree 結合テスト・セキュリティテストが通過済みである。
* Presentation 層（`src-tauri/src/commands/`）は薄型を維持し、`std::fs` や `Command` を直接呼ばず `NodService` / `PtyManager` 経由で処理すること（`src-tauri/tests/architecture.rs` で検査される）。

## 今回の実装タスク

1. **クロスプラットフォーム PTY マネージャ（`src-tauri/src/infra/pty_manager.rs`）**:
   * `portable-pty` を用い、検証済み `worktree.path` を `cwd` として OS 標準シェル（`nod-core` のシェル解決ロジックを使用：macOS `$SHELL`/`/bin/zsh`、Linux `$SHELL`/`/bin/sh`、Windows `pwsh.exe`/`powershell.exe`）を起動する `PtyManager` を実装する。
   * `spawn(cwd, cols, rows, on_output, on_exit) -> Result<String, AppError>`（`session_id` 返却）、`write(session_id, data)`、`resize(session_id, cols, rows)`、`close(session_id)`、`close_all()` を実装する。
   * 読み取りスレッドから出力バイト列チャンクをコールバック経由で配信し、プロセス終了時に `on_exit` を発火させる。
   * `close` / `close_all` では子プロセスを確実に `kill` + `wait`（回収）し、二重クローズは冪等に成功扱いとする。ゾンビプロセスを残さないこと。

2. **Tauri v2 IPC コマンド層（`src-tauri/src/commands/`）**:
   * `commands/git_cmds.rs`: 以下の `#[tauri::command]` を薄型ハンドラとして実装する：
     * `get_repo_context(repo_path: Option<String>)`
     * `list_worktree_commits(worktree_id: String)`
     * `list_worktree_diff(worktree_id: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>)`
     * `get_diff_file_detail(worktree_id: String, path: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>)`
     * `set_file_viewed(worktree_id: String, scope: DiffScopeType, target_ref: String, path: String, content_hash: String, viewed: bool)`
     * `list_worktree_tree(worktree_id: String, dir: Option<String>)`
     * `read_worktree_file(worktree_id: String, path: String)`
     * `search_worktrees(query: SearchQuery)`
     * `open_in_external_editor(worktree_id: String, path: Option<String>, editor: ExternalEditor)`
   * `commands/pty_cmds.rs`: 以下の `#[tauri::command]` を実装し、`pty-output://{session_id}` および `pty-exit://{session_id}` の Tauri Event を配信する：
     * `pty_spawn(worktree_id: String, cols: u16, rows: u16)`（`worktree_id` から検証済み `worktree.path` を解決して起動）
     * `pty_write(session_id: String, data: Vec<u8>)`
     * `pty_resize(session_id: String, cols: u16, rows: u16)`
     * `pty_close(session_id: String)`

3. **アプリ状態・Tauri 設定・Capabilities・終了フック（`src-tauri/src/lib.rs`, `tauri.conf.json`, `capabilities/default.json`）**:
   * `AppState`（初期リポジトリパス、`NodService`, `PtyManager`）を Tauri の State として管理し、全 IPC コマンドを登録する。
   * `RunEvent::Exit`（およびウィンドウクローズ時）に `PtyManager::close_all()` を確実に呼び出す。
   * `src-tauri/tauri.conf.json`: ウィンドウ設定、`frontendDist: "../ui"`、厳格な CSP（外部ネットワーク通信遮断：`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:` 等）を設定する。
   * `src-tauri/capabilities/default.json`: 最小権限の Tauri v2 Capabilities を設定する。

4. **CLI エントリーポイント（`src-tauri/src/main.rs`）**:
   * `nod [path]`（未指定時はカレントディレクトリ）、`--help` / `--version` を処理する。
   * 指定パスが存在しない・Git リポジトリではない場合は標準エラー出力に簡潔なエラーを表示し、終了コード `1` で終了する。
   * Tauri ランタイム初期化失敗時は終了コード `2` で終了する。

## テスト要件

* **`PtyManager` 単体テスト**:
  * テスト用一時ディレクトリで PTY を起動し、短いコマンド（例: `echo nod_pty_ok`）を `write` して出力チャネルにエコーが返ることを検証する（タイムアウト付きチャネル受信で数秒以内に完了させること）。
  * `resize` が正常に動作すること、`close()` 後にセッションが削除されプロセスが終了回収されること、二重 `close()` が冪等に成功することを検証する。
* **コマンド層・CLI 統合テスト**:
  * `NodService` / `AppState` 経由での worktree 切替、`viewed` トグル、パストラバーサル拒否、`search_worktrees` 呼び出し、CLI 引数パース・終了コード判定の単体テストを作成する。
* `src-tauri/tests/architecture.rs` が引き続き通過すること。

## 完了条件（Exit Criteria）

* 以下のコマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
  * `cargo check --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* テスト終了後に孤立したシェルプロセスや一時ファイルを残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**
3. **次フェーズ（Phase 4）への引き継ぎ事項**（フロントエンドから呼び出す Tauri IPC コマンド名・引数・イベント名の一覧）
