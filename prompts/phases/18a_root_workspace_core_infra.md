# Phase 18a: Repository Root の Core・Infra（概要・Markdown の読み取り・ファイラー・ルートの cwd）

* **想定所要時間**: 約 15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/011_repository_root.md` に従って自律的に実装を完了させること。
* 実装を始める前に、仕様が前提とする今のコード（`crates/nod-core/src/features/{repo,diff,editor,terminal}`・`src-tauri/src/infra/{worktree_fs,path_guard,editor_launcher,browser_opener}.rs`・`src-tauri/src/app.rs` の `terminal_cwd` / `list_project_tree`）を読み、仕様と食い違う箇所は既存の構造・命名に合わせて実装し、`docs/design/` に反映すること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書き、外部ネットワーク通信を行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。このフェーズでは IPC と UI は変えない。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（Repository Root IPC・PTY ターミナル IPC・PTY セッション状態遷移）
* `docs/design/03_architecture.md`（ファイル操作境界・PTY 終了・ADR `2026-12-09`）
* `docs/specs/011_repository_root.md`

## 今回の実装タスク

1. **Core `features/root/`**（仕様 §3.1）: `RootWorkspaceSummary`・`ROOT_MARKDOWN_FILES`・`RootFsPort`・`RootService`（`validate_markdown_name` / `summary` / `read_markdown`）。`features/mod.rs` に登録する。`root` は `repo` に依存しない。
2. **Core `features/terminal`**: `TerminalTargetKind`。**Core `features/editor`**: `FolderOpenerPort` と `EditorService::open_folder`（`build_launch` と同じ絶対パス・メタ文字の検証）。
3. **Infra**: `root_fs.rs`（`RootFsPort`。`symlink_metadata`・正規化後の親の一致確認・`.reifu.jsonc` の 64 KiB 上限と `jsonc-parser` での `mode` の取り出し）、`folder_opener.rs`（`explorer.exe` / `open` / `xdg-open`、1 引数、終了コードは見ない）。`infra/mod.rs` に登録する。
4. **`NodService`（`app.rs`）**: 次の薄い配線を足す（IPC はまだ足さない）。
   * `root_workspace_summary(label, project_id)` / `read_root_markdown(label, project_id, name)` / `open_repository_root(label, project_id, target)`（`RootOpenTarget` の型もここで定義し、エディタは既存の `open_resolved_path` を使う）。
   * `terminal_cwd` を `(label, kind: TerminalTargetKind, target_id)` に広げ、`RepositoryRoot` では `resolve_project` の `root_dir` を検証して返す。今の `pty_spawn` の呼び出しは `TerminalTargetKind::Worktree` を渡すように直す。

## テスト要件

* 仕様 §5 の Core・Infra の `[自動テスト]` のうち、`validate_markdown_name`・`summary`（モックのポート）・`root_fs` の結合テスト・`open_folder` の検証。
* `NodService` で、未登録の `project_id` が `NotFound` になること、Repository Root の `terminal_cwd` が `root_dir` を返すこと。
* 一時ディレクトリは `tempfile::tempdir()` を使い、開発用チェックアウトから隔離する。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
