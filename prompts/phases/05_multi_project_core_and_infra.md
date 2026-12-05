# Phase 05: 複数プロジェクト基盤（Core・Infra・IPC・CLI）

* **想定所要時間**: 約 12〜15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/004_rich_review_and_multi_project.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャ（Presentation → Core ← Infra）を厳守し、Core（`crates/nod-core`）へ I/O・OS 依存を持ち込まないこと。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/004_rich_review_and_multi_project.md`

## 今回の実装タスク

1. **Core モデルの拡張（`crates/nod-core/src/features/repo/`）**:
   * `WorktreeInfo` に `#[serde(default)] pub project_id: String` と `#[serde(default)] pub project_name: String` を追加する。
   * `ProjectContext { id, name, repo: RepoContext }` および `WorkspaceContext { projects: Vec<ProjectContext>, active_project_id: Option<String> }` を定義する。
   * 正規化済み `root_dir` から SHA-256 先頭 16 桁 hex の `project_id` を生成する純粋関数、および `projects.json` のスキーマ（`ProjectsState { version: 1, projects: Vec<ProjectEntry> }`）・重複排除・追加・削除ロジックを Core に実装する。
   * `ProjectsStore` ポートトレイト（`load` / `save`）を定義する。

2. **Infra の実装（`src-tauri/src/infra/` & `src-tauri/Cargo.toml`）**:
   * `src-tauri/Cargo.toml`: `rfd` を `[dependencies]` へ移動（`rfd = { version = "0.17.2", default-features = false }`）し、Linux 向けに `[target.'cfg(target_os = "linux")'.dependencies]` で `rfd = { version = "0.17.2", default-features = false, features = ["gtk3"] }` を有効化して macOS / Windows / Linux 全環境でビルド可能にする（Tauri の Linux 前提 `libgtk-3-dev` を利用）。
   * `src-tauri/src/infra/projects_repo.rs`: `<app_data>/nod/projects.json` の読み込み・`atomic_fs` によるアトミック保存・破損時 `.bak` 退避復旧を実装する（テスト用にベースディレクトリを注入可能にすること）。
   * `src-tauri/src/infra/folder_picker.rs`: `rfd::FileDialog` をラップする `FolderPicker` トレイトおよび実装を用意し、テスト時にモック差し替え可能にする。なお macOS では AppKit（`NSOpenPanel`）がメインスレッド必須のため、`add_project_via_dialog` コマンドでは `#[cfg(target_os = "macos")]` で `app_handle.run_on_main_thread` 経由（または同等）でダイアログを開くこと。

3. **Composition Root の複数プロジェクト対応（`src-tauri/src/app.rs`）**:
   * `NodService` を複数プロジェクト管理（`RwLock` で保護された登録済みプロジェクト一覧 + `active_project_id`）へ拡張する。既存の `NodService::with_dependencies` は互換ラッパーとして維持し、テスト時にユーザーの実 `projects.json` を汚さないよう `state_dir` 配下に隔離された `ProjectsRepo` を注入すること。`repository_root(&self)` が `RwLock` 越しになる場合は戻り値を `Option<String>`（または `String`）へ合わせて `lib.rs` も更新する。
   * 起動時：CLI から渡された複数パス（`&[PathBuf]`）を**先にすべて**リポジトリ検出し、1 つでも不正なら `projects.json` を変更せずエラーを返す。すべて有効なら保存済み `projects.json` へ未登録分を先頭へ追加（重複排除）して永続化する。保存済みプロジェクトのうちディスク上から消えたものは起動エラーにせずスキップする。
   * `get_workspace_context(&self) -> Result<WorkspaceContext, AppError>`: 登録済み全プロジェクトの `ProjectContext` を取得して返す（複数プロジェクトの取得は並列化またはスレッド分散で遅延を抑える）。各 `WorktreeInfo` に `project_id` / `project_name` を設定する。
   * `get_repo_context(&self) -> Result<RepoContext, AppError>`: 互換維持のためアクティブプロジェクト（先頭または指定）の `RepoContext` を返す（0 件時は `AppError::NotFound`）。
   * `add_project_via_dialog(&self) -> Result<Option<ProjectContext>, AppError>`: `FolderPicker` で選択されたフォルダをリポジトリ検証して登録・永続化・返却（既登録なら重複登録せずアクティブ化して返却、キャンセル時は `Ok(None)`）。WebView から任意パス文字列を直接受け取る IPC は作らない。
   * `remove_project(&self, project_id: &str) -> Result<(), AppError>`: 該当プロジェクトを登録一覧から削除し永続化する（未存在 ID は `AppError::NotFound`、アクティブ削除時は残りの先頭へ切替、最後の 1 件も削除可能）。
   * 既存の worktree 単位メソッド（`list_worktree_commits`, `list_worktree_diff`, `get_diff_file_detail`, `set_file_viewed`, `list_worktree_tree`, `read_worktree_file`, `open_in_external_editor`, `terminal_cwd`）は登録済み全プロジェクトから `worktree_id` を解決するようにする。

4. **CLI・IPC・アーキテクチャ検査の更新（`src-tauri/src/main.rs`, `src-tauri/src/commands/git_cmds.rs`, `src-tauri/src/lib.rs`, `src-tauri/tests/architecture.rs`）**:
   * `main.rs`: `nod [path...]` で 0 個以上のパス引数を受け付けるよう `parse_args` を拡張する（`--help` / `--version` / 不正 `-` オプションの挙動と終了コードは従来通り維持）。引数なしでカレントディレクトリがリポジトリでなく、かつ保存済みプロジェクトがある場合は保存済みプロジェクトで起動し、0 件なら Windows では従来通りフォルダ選択ダイアログを開く（非 Windows は従来通り終了コード 1）。
   * 新規 IPC コマンドを登録する：`get_workspace_context`, `add_project_via_dialog`, `remove_project`。
   * `src-tauri/tests/architecture.rs`: `core_crate_has_no_io_dependencies` の禁止リストに `"rfd"` を追加し、新規登録した 3 コマンド（計 16 コマンド）に合わせて `all_ipc_commands_are_registered` および `frontend_invokes_only_registered_commands` の期待値を更新する（テストの緩和ではなく正確なコマンド集合の更新）。

## テスト要件

* **Core 単体テスト**: `project_id` 算出、重複排除・追加・削除、`projects.json` パース。
* **Infra / 結合テスト**:
  * `projects_repo`: アトミック保存・再読込・破損 JSON 時の `.bak` 退避と空状態復旧（`tempfile` を使用し実ユーザー領域を汚さないこと）。
  * 複数リポジトリ（2 つの一時 Git リポジトリ / `.bare` + worktree）を登録し、`get_workspace_context` で両方の worktree が返ること、両プロジェクトの worktree に対して diff / `set_file_viewed` が競合なく動作すること、`remove_project` で取り外せること（未存在 ID は `NotFound`）、保存済みプロジェクトの 1 つがディスクから消えていても起動が失敗せずスキップされることを検証する。
  * `main.rs` の CLI 引数パーサーで複数パス指定（`nod repo1 repo2`）を検証し、不正パス混在時に `projects.json` が変更されずエラーになることを検証する。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
