# Phase 16: Project Files（プロジェクト全体のツリー）と Worktree Files への改名

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/009_project_files_tree.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。`ui/*.js` で `innerHTML` 等を使わないこと。CSP を変えないこと。
* 仕様 008（`settings.jsonc`）・006（複数ウィンドウ）が実装済みかどうかで設定ファイル名・IPC の対象ウィンドウが変わる。リポジトリの今の状態に合わせて実装し、仕様 009 §3.3・§3.4 の該当する方に従うこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（`AppSettings`・Project Files IPC）
* `docs/design/03_architecture.md`（ファイル操作境界・ADR）
* `docs/specs/009_project_files_tree.md`

## 今回の実装タスク

1. **Core**: `ProjectTreeEntry` / `ProjectTreeWorktree { worktree_id, branch }`、worktree の判定の純粋関数（`features/repo`。`root_dir` からの相対パス、`root_dir` の外は除く、根そのものが worktree の場合）、`DiffService` の `list_project_tree` / `read_project_file`（仕様 §3.1）。依存の向きは `repo` → `diff` のまま。
2. **Infra**: 既存の `worktree_fs.rs` と `path_guard` を `root_dir` 基点で使えるようにする（`.git` ファイル・`.bare` を除く、シンボリックリンクを追わない、正規化後に配下か確かめる）。新しいポートは足さない。
3. **IPC**: `list_project_tree` / `read_project_file` を足し（`spawn_blocking`、未登録の `project_id` は `NotFound`）、`lib.rs` と `architecture.rs` の期待値を更新する（仕様 005 の実装後なら計 26 個）。
4. **設定**: `project_files` → `worktree_files`（古い名前の読み替えと、保存時の削除）、`project_tree` の追加（既定 `(Left, 2, false)`）、優先順（仕様 §3.4）。
5. **UI**:
   * 「All Files」を「Worktree Files」に改める（見出し・アイコン・Settings 画面）。
   * Project Files パネル（根からのツリー、worktree のフォルダにブランチ名と選択中の強調、worktree の中は `list_worktree_tree` / `read_worktree_file`、外は `read_project_file` で読み取り専用表示、Refresh、プロジェクトごとの開いているフォルダの保持）。
6. **ドキュメント**:
   * `README.md` の該当箇所（All Files → Worktree Files、Project Files の説明）と手動確認の手順。
   * `docs/specs/009_project_files_tree.md` の `[自動テスト]` で検証できた項目を `- [x]` にする。

## テスト要件

* 仕様 §5 の `[自動テスト]` の項目すべて。結合テストは `tempfile` の一時ディレクトリに `git init --bare -b main` で `.bare` を作り、`.git` ファイル（`gitdir: ./.bare`）と一番上の 2 つの worktree・`AGENTS.md` を置いて確かめる（既存のテスト用 Git 環境の隔離を使う）。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
