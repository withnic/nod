# Phase 18a: Repository Root の Core・Infra（概要・Markdown の読み取り・ファイラー・ルートの cwd）

* **想定所要時間**: 約 20〜25 分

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

1. **Core `features/root/`**（仕様 §3.1）: `RootWorkspaceSummary`・`ROOT_MARKDOWN_FILES`・`RootOpenTarget`・`RootConfigPort`・`RootService`（`validate_markdown_name` / `summary` / `read_markdown`）。`features/mod.rs` に登録する。依存は `root` → `diff` / `editor` の一方向で、`root` は `repo` に、`diff` / `editor` は `root` に依存しない。一覧と読み取りは既存の `WorktreeFsPort` の `FileTreeRoot::Project` を使い、新しい読み取りのポートを作らない。
2. **Core `features/diff`**: `DiffService::read_root_file(root_dir, name)`（既存の `read_tree_file("", FileTreeRoot::Project(root_dir), name)` を呼ぶだけ。worktree の中かどうかは判定しない）。
3. **Core `features/terminal`**: `TerminalTargetKind`。**Core `features/editor`**: `FolderOpenerPort` と `EditorService::open_folder`（`build_launch` と同じ絶対パス・メタ文字の検証）。
4. **Infra**: `root_config.rs`（`RootConfigPort`。`resolve_in_project` で解決した通常ファイルの `.reifu.jsonc` を 64 KiB + 1 バイトまで読み、`jsonc-parser` で `mode` を取り出す。失敗はすべて `Ok(None)`）、`folder_opener.rs`（直前の `dunce::canonicalize` で既存のフォルダか確認。Windows は `\` に戻して `raw_arg` で `"` で囲んだ 1 引数を `explorer.exe` に渡し、引数の組み立ては純粋な関数に分ける。macOS `/usr/bin/open`・Linux `xdg-open`。終了コードは見ない）。`infra/mod.rs` に登録する。`worktree_fs.rs` / `path_guard.rs` の検証は変えない。
5. **`NodService`（`app.rs`）**: 次の薄い配線を足す（IPC はまだ足さない）。
   * `root_workspace_summary(label, project_id)` / `read_root_markdown(label, project_id, name)` / `open_repository_root(label, project_id, target: RootOpenTarget)`（エディタは既存の `open_resolved_path` を使う）。すべて `resolve_project(label, project_id)` を通し、別ウィンドウのプロジェクトは `NotFound`。
   * `terminal_cwd` を `(label, kind: TerminalTargetKind, target_id)` に広げ、`RepositoryRoot` では `resolve_project` の `root_dir` を `resolve_in_worktree(root_dir, "")` で検証して返す。今の `pty_spawn` の呼び出しは `TerminalTargetKind::Worktree` を渡すように直す。

## テスト要件

* 仕様 §5 の Core・Infra の `[自動テスト]` のうち、`validate_markdown_name`・`summary` / `read_markdown`（モックのポート）・Repository Root の読み取りと `root_config` の結合テスト・`open_folder` と Windows の引数の組み立ての検証（ファイラーを実際に開くテストは作らない）。
* `NodService` で、未登録・別ウィンドウの `project_id` が `NotFound` になること、Repository Root の `terminal_cwd` が `root_dir` を返すこと。
* 一時ディレクトリは `tempfile::tempdir()` を使い、開発用チェックアウトから隔離する。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
