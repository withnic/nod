# Phase 21a: worktree の片付け — Core（分類・削除手順）と設定

* **想定所要時間**: 約 20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/012_worktree_cleanup.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと（`crates/nod-core/clippy.toml` の禁止ルールを緩めない）。このフェーズでは Infra・IPC・UI を変えない。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/01_project_overview.md`〜`03_architecture.md`
* `docs/specs/012_worktree_cleanup.md`（§3.1〜§3.3・§3.5・§5 の Core と Settings）

## 今回の実装タスク

1. **`crates/nod-core/src/features/cleanup/`（新規。`features/mod.rs` に登録）**:
   * `model.rs`: 仕様 §3.2 の型（`CleanupKind` / `CleanupStatus` / `CleanupReason` / `CleanupBlock` / `CleanupPr` / `CleanupItem` / `CleanupPlan` / `CleanupGithubStatus` / `CleanupFetchOutcome` / `CleanupTarget` / `CleanupOutcome` / `CleanupItemResult` / `CleanupResult`、§3.1.6 の `BaseBranchState` / `BaseBranchStatus` / `BaseBranchUpdateTarget` / `BaseBranchUpdateOutcome` / `BaseBranchUpdateItem` / `BaseBranchUpdateResult`）と、Infra から受け取る入力の型（`LocalBranch`・`DeleteBranchOutcome` など）。
   * `model.rs`: 純粋関数 `matches_protected_pattern(pattern, branch) -> bool`（`*` のみ特別扱い）と、仕様 §3.1 の分類 `classify(...)`（保護 → 消せない → 選べる、既定のチェック、`merged` の first-parent による除外（reflog は使わない）、`pr_open` の扱い、`pr_merged` / `pr_closed` は PR の `headRefOid` が先頭と同じときだけ、detached・先頭なしの扱い、prunable の記録が checkout しているブランチ、§3.1.5 の並び順、§3.1.6 の遅れているベースブランチの状態）。入力は値だけで受け取り、I/O をしない。
   * `port.rs`: 仕様 §3.3 の `CleanupGitPort`（`Send + Sync`、同期。ブランチ一覧は `RepoGitPort::local_branches` と名前が重ならない `local_branch_refs`。`first_parent_boundary`・`ahead_behind`・`update_branch_ref`・`fast_forward_worktree` を含み、`reflog_len` は作らない）。
   * `service.rs`: `CleanupService::new(git)` / `plan` / `delete`（新しい分類との突き合わせ、`changed`・`stale_worktree_record`・重なった対象の扱い、§3.3 の処理順、§3.3.1 のブランチ削除（`-D` は PR が `MERGED` で `headRefOid == tip` のときだけ、先頭の再確認）、`update_base_branches`（一覧の取り直しと突き合わせ、fast-forward の確認）、`CleanupService` が持つ 1 つの `Mutex` による直列化。`CleanupService` はプロジェクトごとに作る前提）。
   * `crates/nod-core/src/features/repo/service.rs`: `RepoService::worktree_entries()`（仕様 §3.3。bare・prunable を含む生の一覧）を pub で足す。既存の関数の振る舞いは変えない。
2. **`crates/nod-core/src/features/github/`**: `GhPort::list_all_prs`、`model.rs` の `PrState` と `parse_pr_states`、`GithubService::list_pr_states`（worktree がなければ `None`、cwd の選び方は `list_pull_requests` と共通）を足す（既存の `list_open_prs` は変えない）。依存の向きは `cleanup → repo` / `cleanup → github` だけにし、`repo` / `github` から `cleanup` を import しない。
3. **`crates/nod-core/src/features/settings/model.rs`**: `AppSettings.worktree_cleanup: WorktreeCleanupSettings { protected_branches: Vec<String> }` を足し、寛容な読み込み（欠けていれば既定、文字列でない要素は捨てる）と `sanitized()` の整理（空・256 バイト超・制御文字・重複を捨て 64 件まで）を実装する。`SettingsChanges` には足さない。`src-tauri/src/infra/settings_repo.rs` の `render_template` に `worktree_cleanup.protected_branches` の説明コメント（仕様 §3.5）を足す。
4. **既存のモック**: `GhPort` / 新しいポートを実装しているテスト用のモック（Core・`src-tauri` のテスト）がコンパイルできるように、`list_all_prs` を足す。`src-tauri/src/infra/gh_runner.rs` に `list_all_prs` が必要なら、このフェーズでは `gh pr list --state all --limit 200 --json number,state,headRefName,headRefOid,isCrossRepository` を呼ぶ最小の実装を足してよい（本格的なテストは 18b）。

## テスト要件

* 仕様 §5「Core」「Settings」の `[自動テスト]` を、モックの `CleanupGitPort` / `GhPort` を使う Core の単体テストと `settings_repo.rs` の単体テスト（保存先は一時ディレクトリ）で実装する。
* 変更した crate のテストから先に回す（`cargo test -p nod-core`）。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* `docs/specs/012_worktree_cleanup.md` §5 の、このフェーズで確かめた `[自動テスト]` の項目を `- [x]` にする。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
