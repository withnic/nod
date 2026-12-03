# Phase 3: 統合ターミナル（`portable-pty`）& Tauri v2 IPC・Capabilities・CLI 起動

* **想定所要時間**: 約 15〜20 分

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
* `docs/lessons/spec_review.md`

## 前フェーズからの引き継ぎ

* Phase 1a〜2b で `crates/nod-core` および `src-tauri/src/infra/`（PTY 以外）・`src-tauri/src/app.rs`（`NodService`）が完成し、実 `.bare` + 複数 worktree 結合テスト・セキュリティテストが通過済みである。
* Presentation 層（`src-tauri/src/commands/`）は薄型を維持し、`std::fs` や `Command` を直接呼ばず `NodService` / `PtyManager` 経由で処理すること（`src-tauri/tests/architecture.rs` で検査される）。

## 今回の実装タスク

1. **クロスプラットフォーム PTY マネージャ（`src-tauri/src/infra/pty_manager.rs`）**:
   * `portable-pty` を用い、検証済み `worktree.path` を `cwd` として OS 標準シェルを起動する `PtyManager` を実装する。
   * Windows における `pwsh.exe` の `PATH` 存在確認、`$SHELL` の読み取り、OS 判定は I/O・環境依存のため `pty_manager.rs`（Infra）で実施し、結果（`OsKind`・`shell_env: Option<String>`・`has_pwsh: bool`）のみを `nod-core`（`features/terminal/service.rs`）へ渡してシェルコマンドを決定すること。
   * テスト時に開発者の `$SHELL`（fish / zsh の rc ファイル等）に左右されないよう、シェルコマンドを上書き注入できるコンストラクタ（例: `with_shell_override`）を提供する。
   * 同時セッション数上限 `MAX_PTY_SESSIONS = 16` を設け、上限超過時の `spawn` は `AppError::Pty` を返す。
   * `cols` / `rows` は `nod-core` のクランプ関数で `1..=1000`（`0→1`, `1001→1000`）に補正する。
   * `spawn(cwd, cols, rows, on_output, on_exit) -> Result<String, AppError>`（`uuid::Uuid::new_v4()` で `session_id` を生成・返却）、`write(session_id, data)`、`resize(session_id, cols, rows)`、`close(session_id)`、`close_all()` を実装する。
   * 存在しない・終了済みの `session_id` に対し、`write` / `resize` は `AppError::NotFound` を返し、`close` は冪等に `Ok(())` を返す。
   * セッションごとに `AtomicBool`（`exit_emitted`）を持ち、`close` とシェル自発終了が競合しても `on_exit`（`pty-exit://{session_id}`）が最大 1 回しか発火しないことを保証する。
   * `close` / `close_all` では子プロセスを確実に `kill` + `wait`（回収）し、ゾンビプロセスを残さないこと。

2. **Tauri v2 IPC コマンド層（`src-tauri/src/commands/`）**:
   * `commands/git_cmds.rs`: 以下の `#[tauri::command]` を `async fn` の薄型ハンドラとして実装し、同期の `NodService` 呼び出しは `tauri::async_runtime::spawn_blocking` でオフロードする（Tokio ワーカースレッドをブロックしない）：
     * `get_repo_context()`（引数なし。CLI 起動時に確定・検証済みの起動リポジトリのみを返し、WebView から任意パスを開けない）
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
   * `AppState`（起動時に検証・確定したリポジトリルートパス、`NodService`, `PtyManager`）を Tauri の State として管理し、全 IPC コマンドを登録する。
   * `RunEvent::Exit`（およびウィンドウクローズ時）に `PtyManager::close_all()` を確実に呼び出す。
   * `src-tauri/tauri.conf.json`: `identifier`、`app.withGlobalTauri: true`、ラベル `main` のウィンドウ設定、`build.frontendDist: "../ui"`、厳格な CSP（`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ipc: http://ipc.localhost; img-src 'self' data:`）を確認・設定する。
   * `src-tauri/capabilities/default.json`: `"windows": ["main"]` を対象に、イベント購読とウィンドウ操作に必要な最小権限のみを明示設定する（アプリ独自コマンドは Tauri v2 既定で許可されるため `app_manifest` によるコマンド権限定義は行わない）：`core:event:allow-listen`, `core:event:allow-unlisten`, `core:window:default` の 3 つのみ（`core:event:default` 等の包括権限は付けない）。

4. **CLI エントリーポイント（`src-tauri/src/main.rs`）**:
   * `nod [path]`（未指定時はカレントディレクトリ）、`--help` / `--version` を手書きの純粋パーサーで処理する（外部クレート不要）。
   * 指定パスが存在しない・Git リポジトリではない場合は標準エラー出力に簡潔なエラーを表示し、終了コード `1` で終了する（パス存在確認・正規化・リポジトリ検出は `path_guard` / `git_runner` / `NodService` 等の Infra・Core 経由で行い、`main.rs` に `std::fs` / `Command` を直接書かない。`architecture.rs` で検査される）。
   * Tauri ランタイム初期化失敗時は終了コード `2` で終了する。
   * CLI 実行結果・エラー種別（正常/`--help`/`--version` → `0`、引数/パス不正 → `1`、Tauri 初期化失敗 → `2`）から終了コードを決定する純粋関数に分離し、終了コード `2` を含め単体テストで検証可能にする。

## テスト要件

* **`PtyManager` 単体テスト**:
  * テストでは開発者の `$SHELL` に依存しないよう Unix は `/bin/sh`（Windows は `powershell.exe`）を注入して起動し、一時ディレクトリで短いコマンド（例: `echo nod_pty_ok`）を `write` して出力チャネルにエコーが返ることを検証する（タイムアウト付きチャネル受信で数秒以内に完了させること）。
  * `cols`/`rows` の境界値（`0→1`, `1001→1000`）で `spawn` / `resize` が正常動作すること。
  * 存在しない・終了済み `session_id` に対する `write` / `resize` が `AppError::NotFound` を返し、`close` は冪等に `Ok(())` を返すこと。
  * `close` とシェル自発終了の競合時でも `on_exit` が最大 1 回しか呼ばれないこと。
  * 同時セッション数上限（`MAX_PTY_SESSIONS`、テスト用に小さい上限を注入可能にして高速検証）超過時に `AppError::Pty` を返すこと。
  * `close()` / `close_all()` 後にセッションが削除され子プロセスが終了回収されること。
* **コマンド層・CLI 統合テスト**:
  * Git フィクスチャを使用するテストでは、開発者環境の git 設定を遮断する共通ヘルパー（`GIT_CONFIG_GLOBAL` 空ファイル、`GIT_CONFIG_NOSYSTEM=1`、`GIT_AUTHOR_*`/`GIT_COMMITTER_*`、`git init -b main`）を使用すること。
  * `NodService` / `AppState` 経由での worktree 切替、`viewed` トグル、パストラバーサル拒否、`search_worktrees` 呼び出し、および CLI 引数パースとエラー→終了コード変換純粋関数（`0` / `1` / `2` — Tauri 初期化失敗を含む）の単体テストを作成する。
* **設定・アーキテクチャ検査（`src-tauri/tests/architecture.rs`）**:
  * `src-tauri/src/lib.rs` の `generate_handler!` に全 13 個の IPC コマンド（`get_repo_context`, `list_worktree_commits`, `list_worktree_diff`, `get_diff_file_detail`, `set_file_viewed`, `list_worktree_tree`, `read_worktree_file`, `search_worktrees`, `open_in_external_editor`, `pty_spawn`, `pty_write`, `pty_resize`, `pty_close`）がすべて登録されていることの機械検査を追加する。
  * Presentation 層（`commands/` と `main.rs`）の直接 I/O 禁止検査、`Cargo.toml` / `clippy.toml` 検査、`tauri.conf.json`（`identifier`, `withGlobalTauri: true`, `connect-src` に `ipc:` / `http://ipc.localhost` を含む厳格な CSP、RGBA アイコン）と `capabilities/default.json`（`windows: ["main"]`、`core:event:allow-listen`, `core:event:allow-unlisten`, `core:window:default` の 3 つのみで余計な権限がないこと）の JSON 検証が引き続き通過すること。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし、二重検査の `cargo check` は回さない）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* テスト終了後に孤立したシェルプロセスや一時ファイルを残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test`）
3. **次フェーズ（Phase 4a）への引き継ぎ事項**（フロントエンドから呼び出す Tauri IPC コマンド名・引数・イベント名の一覧）
