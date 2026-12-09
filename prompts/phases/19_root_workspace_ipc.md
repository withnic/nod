# Phase 19: Repository Root の Tauri IPC と `pty_spawn` の対象の拡張

* **想定所要時間**: 約 10〜15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/011_repository_root.md` に従って自律的に実装を完了させること。
* 実装を始める前に、仕様が前提とする今のコード（`src-tauri/src/commands/*.rs`・`src-tauri/src/lib.rs` の `generate_handler!`・`src-tauri/tests/architecture.rs`・Phase 18a / 18b で足した `NodService` の関数）を読み、仕様と食い違う箇所は既存の構造・命名に合わせて実装し、`docs/design/` に反映すること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書き、外部ネットワーク通信を行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。`ui/*.js` で `innerHTML` 等を使わないこと。CSP・Capabilities を変えないこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（Repository Root IPC・PTY ターミナル IPC・PTY セッション状態遷移）
* `docs/design/03_architecture.md`（ファイル操作境界・PTY 終了・ADR `2026-12-09`）
* `docs/specs/011_repository_root.md`

## 今回の実装タスク

1. **IPC を足す**（仕様 §3.3、すべて `spawn_blocking`、呼んだウィンドウのプロジェクトだけ）: 新しいファイル `src-tauri/src/commands/root_cmds.rs` に `get_root_workspace_summary(project_id)`・`read_root_markdown_file(project_id, file_name)`・`open_repository_root(project_id, target: RootOpenTarget)` を置き、`commands/mod.rs` に登録する。
2. **`pty_spawn` を `(target_kind, target_id, cols, rows)` に変える**。`ui/app.js` の今の呼び出し（`openTab` / `startTab`）も `targetKind: "worktree", targetId: worktreeId` に直し、今の動きを変えない（Repository Root の UI は Phase 20）。
3. `lib.rs` の `generate_handler!` と `architecture.rs` の `all_ipc_commands_are_registered` の期待値に `root_cmds::*` の 3 つを足す（26 → 29 個）。`frontend_invokes_only_registered_commands` は「UI が呼ぶ名前がすべて登録済みであること」だけを見るので、UI から新しい IPC を呼ぶ前のこのフェーズでも変えずに通る。

## テスト要件

* 仕様 §5 の IPC の `[自動テスト]`（未登録の `project_id` で `NotFound`、別ウィンドウのプロジェクトは対象にできない）。
* `architecture.rs` が通ること。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
