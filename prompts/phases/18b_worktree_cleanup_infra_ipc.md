# Phase 18b: worktree の片付け — Infra（Git・gh）・IPC・結合テスト

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/011_worktree_cleanup.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。結合テストの Git 操作は一時ディレクトリのフィクスチャの中だけで行う。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守すること。Infra に業務判断（分類・削除してよいかの判断）を書かない。`ui/*.js` は変えない。CSP・Capabilities は変えない。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/01_project_overview.md`〜`03_architecture.md`
* `docs/specs/011_worktree_cleanup.md`（§3.3〜§3.6・§3.8・§4・§5 の Infra と Presentation）
* Phase 18a で作った `crates/nod-core/src/features/cleanup/`

## 今回の実装タスク

1. **`src-tauri/src/infra/git_runner.rs`**: `GitRunner` に `CleanupGitPort` を実装する（仕様 §3.4）。
   * 読み取り（`for-each-ref`・`merge-base --is-ancestor`・`rev-parse --verify --quiet`・`rev-list --first-parent --parents`（`first_parent_boundary`）・`rev-list --count`・`rev-list --left-right --count`（`ahead_behind`））は既存の共通設定とメタデータ出力の LF 正規化を使う。ブランチは `refs/heads/<branch>` の完全な名前で渡す。
   * 書き込み（`fetch --all --prune`・`worktree remove`（`--force` なし）・`worktree prune`・`branch -d` / `-D`・`update-ref refs/heads/<branch> <新> <旧>`・対象の worktree を cwd にした `merge --ff-only --no-edit <sha>`）には `-c core.hooksPath=<空の一時ディレクトリ>` を足し、一時ディレクトリは呼び出し後に消す。`fetch` には `-c gc.auto=0 -c maintenance.auto=false` も足す。ブランチ名・パスは `--` の後ろに置く。
   * タイムアウトは仕様 §3.4 のとおり（`fetch` 60 秒・`worktree remove` 120 秒・`first_parent_boundary` / `count_unreachable` は既存の長い方・ほかは既存の単発 5 秒）。
   * `branch -d` の「not fully merged」を既存の `LC_ALL=C` のもとで見分けて `NotFullyMerged` にし、ほかの失敗は stderr を載せない `GitCommandFailed` にする。
2. **`src-tauri/src/infra/gh_runner.rs`**: `list_all_prs` を仕様 §3.4 のとおりにする（18a で最小実装を足していれば仕上げる）。
3. **`src-tauri/src/app.rs`**: `Project` に `CleanupService`（`RepoService` と同じ `GitRunner` を渡す）を持たせ、`NodService` に `list_cleanup_candidates(label, project_id, fetch)` / `delete_cleanup_items(label, project_id, targets)` / `update_base_branches(label, project_id, targets)` を足す（`resolve_project(label, project_id)` で引き、`GithubService`（`github.enabled` が偽なら `None`）・`protected_branches` を渡すだけ）。
4. **`src-tauri/src/commands/git_cmds.rs`・`lib.rs`**: IPC `list_cleanup_candidates(project_id, fetch)`・`delete_cleanup_items(project_id, targets)`・`update_base_branches(project_id, targets)` を足し（ウィンドウのラベルを取り、`spawn_blocking`）、仕様 §3.6 の入力検証を行う。`generate_handler!` に登録する（計 29 個）。
5. **`src-tauri/tests/architecture.rs`**: 登録コマンド数の期待値を 29 にする。

## テスト要件

* 仕様 §5「Infra」の `[自動テスト]` を `src-tauri/tests/integration_git.rs` に実 Git の結合テストとして足す。フィクスチャ（`.bare` + worktree + リモート役の bare）を作る関数を 1 つにまとめて使い回し、Git の起動回数を抑える。既存のフィクスチャの作り方（`GIT_CONFIG_GLOBAL` に空ファイル・`GIT_CONFIG_NOSYSTEM=1`・`GIT_AUTHOR_*` / `GIT_COMMITTER_*`・`git init -b main`）に従う。リモートが必要なテストは一時ディレクトリの別の bare リポジトリをリモートにし、ネットワークを使わない。
* 仕様 §5「Presentation / 構成」の `[自動テスト]` を足す。
* 実時間を待たない。`fetch` のタイムアウトそのものは実時間で確かめない。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* `docs/specs/011_worktree_cleanup.md` §5 の、このフェーズで確かめた `[自動テスト]` の項目を `- [x]` にする。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
