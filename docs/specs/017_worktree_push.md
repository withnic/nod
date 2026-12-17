# 仕様 017: Worktree 指定の安全な Git Push

## 1. 背景と目的

AI エージェントに並列実装やコミットを任せつつも、リモートへの `git push` だけは人間に限定する運用（AI 側への push 禁止制約）が一般的になっている。
`nod` の Worktrees 一覧上で、対象ワークツリーの未 push コミット数を確認しつつ、worktree 名の横から安全に（`--force` なし・確認ダイアログ付きで）リモートへ push できる機能を提供する。

## 2. スコープ

* **対象**:
  * `WorktreeInfo` へのブランチ追跡メタデータ追加（`is_detached`, `has_upstream`, `ahead_count`, `behind_count`）。
  * `RepoService::push_worktree` / `GitRunner::push_branch` / IPC コマンド `push_worktree`。
  * Worktrees パネルの各 worktree 行の横への `↑` / `↑N` push ボタンと、確認ダイアログ `#push-confirm-dialog`。
* **対象外**:
  * `--force` / `--force-with-lease` による強制 push。
  * 複数リモートが存在し upstream 未設定時の対話的なリモート選択 UI（明確なエラーを返す）。
  * `git commit` や `git pull` / `rebase` の実行。

## 3. 詳細仕様

### 3.1 コアモデル・ロジック（`crates/nod-core/src/features/repo/`）

* `WorktreeInfo` に以下を追加する（後方互換のため `#[serde(default)]`）:
  * `is_detached: bool`
  * `has_upstream: bool`（upstream が設定されており `[gone]` でない場合 `true`）
  * `ahead_count: usize`
  * `behind_count: usize`
* `BranchTrackInfo` と `WorktreePushResult { worktree_id, branch, remote, set_upstream }` を追加する。
* `parse_upstream_track(track)` で `%(upstream:track)`（`[ahead N]` / `[behind M]` / `[ahead N, behind M]` / `[gone]`）を純粋関数として解析する。
* `RepoService::push_worktree(worktree_id)`:
  * `worktree_id` を最新の `git worktree list` から解決する。
  * detached HEAD・未コミット（`HEAD` なし）・不正なブランチ名（`-` 始まり・制御文字・空白）は `AppError::InvalidInput` で拒否する。
  * upstream が存在し `[gone]` でない場合: その `upstream_remote` と `upstream_ref` へ `set_upstream = false` で push する。
  * upstream がない（または `[gone]` の）場合: `git remote` から `origin` を優先、なければ単一リモートを選び（0 件または 2 件以上は `AppError::InvalidInput`）、`set_upstream = true` で push する。

### 3.2 Infra・IPC（`src-tauri/`）

* `GitRunner` に `branch_tracking`（`git for-each-ref --format=%(refname:short)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream:track) refs/heads/`）・`remotes`（`git remote`）・`push_branch` を実装する。
* `push_branch` は `run_without_hooks`（`core.hooksPath=<空の一時ディレクトリ>`, `core.fsmonitor=false`, `GIT_TERMINAL_PROMPT=0`）で実行し、タイムアウトは 60 秒、`--force` は一切渡さない。
* エラー時は stderr 生出力を漏洩させず、`non_fast_forward` / `auth_failed` / `remote_error` または終了コードへ分類する。
* Tauri IPC `push_worktree(worktree_id: String) -> Result<WorktreePushResult, AppError>` を登録する（総 IPC 数 50 件）。

### 3.3 UI（`ui/`）

* `#worktrees` の各 worktree 行（`.worktree-main`）の worktree ボタン右横に `.worktree-push` ボタンを配置する（detached HEAD / 未コミット worktree では非表示）。
  * 未 push コミットがあるとき: `↑N`（アクセント強調）
  * upstream 未設定のとき: `↑`（未公開ハイライト）
  * 同期済みのとき: 控えめな `↑`
  * 実行中: `…`（無効化、worktree 単位で二重実行防止）
* クリック時に `#push-confirm-dialog` を開き、プロジェクト名・ブランチ名・未 push 件数（または `--set-upstream` 実行）を表示する。デフォルトブランチ・upstream より遅れ（behind）・未コミット変更（dirty）がある場合は警告を表示する（デフォルトブランチ時は `Cancel` に初期フォーカス）。
* push 成功後はステータスバーに結果を通知し、`refreshRepository()` および GitHub 有効時は `refreshPullRequests()` を再実行して表示を更新する。

## 4. 受け入れ基準

- [x] `[自動テスト]` `parse_upstream_track` と `RepoService::push_worktree`（追跡中ブランチ・未追跡ブランチの `-u`・detached/unborn/複数リモート拒否）が `nod-core` 単体テストで検証されている。
- [x] `[自動テスト]` `GitRunner` で `remotes` / `branch_tracking`（ahead カウント・upstream 解決）、`push_branch` の安全引数（`--set-upstream` / `--` / `--force` なし / 空 `core.hooksPath`）、エラー分類（`non_fast_forward` / `auth_failed` / `remote_error`）、`-` 始まり引数の事前拒否が検証されている。
- [x] `[自動テスト]` `architecture.rs`（IPC 50 件一致・生 HTML シンク禁止）と `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` が通過する。
