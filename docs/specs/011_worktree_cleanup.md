# 011: Worktrees パネルからの不要な worktree・ローカルブランチの片付け（Clean up）

## 1. 背景・目的

AI エージェントに並列で実装させると、マージし終わった `feat/*`・取り込んだ PR の `pr/<番号>` の worktree とローカルブランチが手元に溜まっていく。今は nod の外で `git worktree remove` と `git branch -d` を 1 つずつ打って片付けている。

Worktrees パネルに **Clean up** モードを足し、よくある基準（既定ブランチにマージ済み・PR がマージ／クローズ済み・リモートのブランチが消えた・フォルダが消えた worktree）で「消すもの」に最初からチェックを入れた一覧を出す。ユーザーはチェックを外したり足したりしてから **Delete** を押し、ローカルの worktree とローカルブランチをまとめて消す。`main`・`develop` などの保護ブランチと、作業中（どの基準にも当たらない）のブランチは最初はチェックしない。

これまで設計書は「worktree の削除は nod では行わない」としていたが（仕様 005）、本仕様でその方針を変える。消すのはローカルの worktree・ローカルブランチ・`refs/remotes` の消えたブランチの記録（`fetch --prune`）だけで、リモートのブランチや GitHub の PR には書き込まない。

---

## 2. スコープ定義

### In-Scope
* Worktrees パネルのヘッダーに **Clean up** ボタンを足す。押すとパネルが片付けモードになり、ウィンドウの各プロジェクトの片付け候補を出す。
* 候補は次の 3 種類。
  * **worktree**: ブランチを checkout している worktree（または detached HEAD の worktree）。消すと worktree とそのブランチの両方を消す（detached はブランチなし）。
  * **branch**: worktree を持たないローカルブランチ。
  * **stale worktree records**: フォルダが消えた worktree の記録（`git worktree list` の `prunable`）。プロジェクトごとに 1 行にまとめ、消すと `git worktree prune` する。
* 各候補を **保護（Protected）**・**消せない（Blocked）**・**選べる（Selectable）** のどれかに分け、選べるもののうち基準に当たるものに最初からチェックを入れる。
* **ローカルのベースブランチの更新**: 片付けモードの一番上に、ローカルの `main`・`master`・`develop`（と既定ブランチ）のうち追跡先（例: `origin/main`）より遅れているものを出す。ユーザーが更新するものを選んで **Update** を押すと、fast-forward だけで追跡先に合わせる。`git branch -d` はローカルの `main`（追跡先か `.bare` の `HEAD`）と比べるため、先に合わせておくと `origin/main` にマージ済みのブランチを `-d` で消せる（§3.1.6）。
* 片付けモードの **Fetch** ボタンで `git fetch --all --prune` を走らせ、リモートのブランチが消えたかを最新にしてから候補を出し直す（自動では fetch しない）。
* **Delete** で確認ダイアログを出し、OK で選んだものを消す。結果（消せた・飛ばした・失敗）を候補ごとに表示する。
* `settings.jsonc` に `worktree_cleanup.protected_branches`（保護するブランチ名のパターン）を足す。

### Out-of-Scope
* リモートのブランチ（`git push --delete`）・GitHub の PR への書き込み。
* 未コミットの変更がある worktree・push していないコミットがあるブランチの削除（`git worktree remove --force` / 根拠のない `git branch -D`）。
* 自動での片付け（起動時・定期実行）と自動の `fetch`・自動のベースブランチ更新。
* ベースブランチの fast-forward でない更新（`reset`・`rebase`・`branch -f`・追跡先より進んだブランチを合わせること）。
* Settings ダイアログでの `protected_branches` の編集 UI（`settings.jsonc` を直接編集する）。
* CLI からの片付け（操作の入口は nod のウィンドウだけ、という 03 の方針を守る）。

---

## 3. 詳細仕様

### 3.1 分類の規則（Core: `crates/nod-core/src/features/cleanup/model.rs`）

判定はすべて Core の純粋関数で行い、Infra から受け取った値（ブランチ一覧・到達可能性・PR の状態）だけを使う。

#### 3.1.1 保護（Protected）— チェックボックスを出さない
次のどれかに当たるもの。
1. ブランチ名が既定ブランチ（`RepoContext.default_branch`）と同じ。
2. ブランチ名が `main`・`master`・`develop` のどれか（固定）。
3. ブランチ名が `worktree_cleanup.protected_branches` のパターンのどれかに一致する。パターンは `*` だけを特別扱いし（0 文字以上の任意の文字列。`/` も含む）、それ以外は文字どおり比べる。大文字小文字は区別する。例: `release/*`、`hotfix-*`。
4. 通常リポジトリ（`is_bare == false`）の本体の worktree（`path == root_dir`）。消せないため。

`Protected` の worktree・branch は一覧に灰色で出し（何が守られているか分かるように）、削除の対象にしない。

#### 3.1.2 消せない（Blocked）— チェックボックスを無効にして理由を出す
保護でないもののうち、次のどれかに当たるもの。理由は複数持てる（`blocked_by`）。
* `dirty`: worktree の `dirty_count > 0`（未コミットの変更・未追跡ファイルがある）。
* `locked`: worktree が `git worktree lock` されている（`is_locked`）。
* `unpushed`: ブランチ（detached はその HEAD）に、どこにもないコミットがある。次の両方を満たすこと。
  * 既定ブランチの比較用 ref（`DefaultBranch.merge_base_ref`。例: `origin/main`。リモートがなければ `main` などのローカルブランチ）からも `refs/remotes/*` のどれからも届かないコミットが 1 つ以上ある（同じ 1 つのコミットがどちらからも届かないこと。Infra は `git rev-list --count <tip> --not <merge_base_ref> --remotes`（`merge_base_ref` が空なら省く）の数だけを返す）。
  * そのブランチの PR（§3.1.4）がマージ済み・クローズ済みで、その `headRefOid` がブランチの先頭と同じ、ではない（Core が PR との一致と合わせて判定する）。
  * 先頭がない（`head_sha == ""`、コミットのない worktree）ときは `unpushed` にしない。

#### 3.1.3 選べる（Selectable）と既定のチェック
保護でも消せないでもないものは選べる。そのうち次の **基準（`reasons`）** のどれかに当たるものに最初からチェックを入れる（`selected_by_default = true`）。どれにも当たらないもの（作業中の topic ブランチなど）はチェックなしで出し、ユーザーが自分でチェックすれば消せる。
* `merged`: ブランチの先頭が既定ブランチの比較用 ref から届く（`git merge-base --is-ancestor <tip> <merge_base_ref>`）。ただし次は `merged` にしない（自分のコミットを持たない、作ったばかりのブランチを消さないため）。
  * 先頭が比較用 ref の先頭と同じ。
  * 先頭が比較用 ref の first-parent の履歴の上にある（既定ブランチから枝分かれしただけで、自分のコミットがない）。Infra は `git rev-list --first-parent --parents <tip>..<merge_base_ref>` の最後の行の第 1 親（出力が空なら `None`）を返し（`first_parent_boundary`）、Core はそれが `tip` と同じなら履歴の上にあると判定する。
  * reflog は使わない（bare の `.bare` から `git worktree add -b` で作ったブランチは作成が reflog に残らず、古い reflog は `gc` で消えるため、件数ではブランチの新しさを判定できない）。
  * 既定ブランチへ fast-forward でマージしたブランチは first-parent の履歴の上に乗るので `merged` にならない（`upstream_gone` や PR の基準で拾う）。
* `pr_merged`: そのブランチの PR がマージ済み（`MERGED`）で、その `headRefOid` がブランチの先頭と同じ。
* `pr_closed`: そのブランチの PR がマージされずにクローズ済み（`CLOSED`）で、その `headRefOid` がブランチの先頭と同じ。
* PR が `MERGED` / `CLOSED` でも `headRefOid` が先頭と違う（PR の後にローカルでコミットを足した・同じ名前のブランチを新しい作業に使い回した）ときは、`pr` に PR を載せて表示するだけで基準には数えない（作業中のブランチに最初からチェックを入れないため。`unpushed` の免除（§3.1.2）と `-D`（§3.3.1）も同じ一致を条件にしている）。
* `upstream_gone`: 追跡先が設定されていて、その ref が消えている（`git for-each-ref` の `%(upstream:track)` が `[gone]`）。
* `prunable`: stale worktree records の行は常にこの基準を持つ（`git worktree prune` は記録を消すだけで、ファイルやコミットは消さない）。

PR が開いている（`OPEN`）ブランチは `pr_open` の印を付けて表示し、基準には数えない（ほかの基準に当たってもチェックは入れない）。

detached HEAD の worktree はブランチを持たないので `merged` / PR / `upstream_gone` の基準に当たらず、チェックなしで出す（`unpushed` なら Blocked）。

フォルダが消えた worktree の記録（prunable）が checkout しているブランチは、worktree のないローカルブランチとして `branch` の候補に出す（Worktrees 一覧と同じく prunable の記録は worktree として扱わない）。ただし Git はその記録が残っている間はブランチを消せないため、`delete` で同じ呼び出しの `targets` に `StaleWorktrees` がなければ `Skipped("stale_worktree_record")` にする（§3.3）。

#### 3.1.4 PR とブランチの突き合わせ
* `github.enabled == true` のときだけ、`gh pr list --state all --limit 200 --json number,state,headRefName,headRefOid,isCrossRepository` を 1 回呼ぶ（cwd は既存の `list_pull_requests` と同じ worktree 選び）。
* `pr/<番号>` のブランチ（`imported_pr_number` が `Some`）はその番号の PR と、それ以外のブランチは `headRefName` が同じで `isCrossRepository == false` の PR と結び付ける。同じブランチに PR が複数あれば番号が一番大きいものを使う。
* `gh` がない・未ログイン・GitHub のリポジトリでない・worktree がない・タイムアウトなどのエラー（`list_pr_states` の `Err`、JSON の解析失敗を含む）は失敗にせず、PR を使わずに分類して `CleanupPlan.github` にその状態（`gh_not_found` / `not_authenticated` / `not_github_repo` / `no_worktree` / `failed`）を返す（UI は「PR の状態は使っていません」と一言出す）。

#### 3.1.5 並び順
プロジェクトの中で、worktree（Worktrees 一覧と同じ順）→ branch（名前順）→ stale worktree records の順。

#### 3.1.6 遅れているローカルのベースブランチ
* 対象はローカルブランチのうち、名前が既定ブランチ・`main`・`master`・`develop` のどれかで、追跡先が設定されていて消えていない（`upstream_gone` でない）もの。`protected_branches` のパターンに一致するだけのブランチは対象にしない。
* `git rev-list --left-right --count refs/heads/<branch>...<upstream>` で、追跡先にないコミット数（`ahead`）と追跡先より遅れているコミット数（`behind`）を取る。`behind == 0` のものは出さない。
* 状態（`BaseBranchState`）は次の順に決める。
  * `diverged`: `ahead > 0`（ローカルにだけあるコミットがある。fast-forward できないので更新しない）。
  * `dirty`: そのブランチを checkout している worktree の `dirty_count > 0`、または lock されている。
  * `updatable`: それ以外。`selected_by_default = true`。
* 更新するかはユーザーが決める（自動では更新しない）。片付けの候補の分類（`merged` など）は比較用 ref（`origin/main` 等）で判定するので、ベースブランチを更新してもしなくても変わらない。変わるのは `git branch -d` が通るかどうかだけ。

### 3.2 データ構造（Core）

```rust
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupKind { Worktree, Branch, StaleWorktrees }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupStatus { Protected, Blocked, Selectable }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupReason { Merged, PrMerged, PrClosed, UpstreamGone, Prunable }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupBlock { Dirty, Locked, Unpushed }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupPr { pub number: u64, pub state: String /* "open" | "merged" | "closed" */ }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupItem {
    pub kind: CleanupKind,
    pub branch: Option<String>,          // 短いブランチ名。detached・stale は None
    pub worktree_id: Option<String>,     // kind == Worktree のとき
    pub worktree_name: Option<String>,   // 表示用（フォルダ名）
    pub head_sha: String,                // stale は ""
    pub stale_count: usize,              // kind == StaleWorktrees のときの記録数、ほかは 0
    pub status: CleanupStatus,
    pub reasons: Vec<CleanupReason>,
    pub blocked_by: Vec<CleanupBlock>,
    pub pr: Option<CleanupPr>,
    pub selected_by_default: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupGithubStatus { Ok, Disabled, GhNotFound, NotAuthenticated, NotGithubRepo, NoWorktree, Failed }

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupFetchOutcome { Ok, Failed }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupPlan {
    pub project_id: String,
    pub default_branch: String,
    pub github: CleanupGithubStatus,
    pub fetch: Option<CleanupFetchOutcome>, // fetch しなかったら None（失敗しても候補は出す）
    pub base_branches: Vec<BaseBranchStatus>, // §3.1.6。遅れているものだけ
    pub items: Vec<CleanupItem>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum BaseBranchState { Updatable, Diverged, Dirty }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchStatus {
    pub branch: String,                  // 例: "main"
    pub upstream: String,                // 短い名前。例: "origin/main"
    pub tip: String,                     // ローカルの先頭（40 桁）
    pub upstream_tip: String,            // 追跡先の先頭（40 桁）
    pub ahead: usize,
    pub behind: usize,
    pub worktree_id: Option<String>,     // checkout している worktree（なければ None）
    pub state: BaseBranchState,
    pub selected_by_default: bool,       // state == Updatable
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchUpdateTarget {
    pub branch: String,
    pub tip: String,                     // 一覧で見たローカルの先頭
    pub upstream_tip: String,            // 一覧で見た追跡先の先頭
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum BaseBranchUpdateOutcome { Updated, Skipped, Failed }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchUpdateItem {
    pub branch: String,
    pub outcome: BaseBranchUpdateOutcome,
    /// "not_found", "up_to_date", "diverged", "dirty", "changed", "update_failed" のどれか。
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct BaseBranchUpdateResult { pub project_id: String, pub items: Vec<BaseBranchUpdateItem> }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupTarget {
    pub kind: CleanupKind,
    pub worktree_id: Option<String>,     // kind == Worktree のとき必須、ほかは None
    /// kind == Branch のとき必須。kind == Worktree のときは一覧で見たブランチ名（detached は None）で、
    /// 新しい分類のブランチと違えば消さない（Skipped("changed")）。StaleWorktrees は None。
    pub branch: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupOutcome { Deleted, Skipped, Failed }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupItemResult {
    pub target: CleanupTarget,
    pub outcome: CleanupOutcome,
    /// 分類済みの短い理由。次のどれか: "protected", "dirty", "unpushed", "locked", "not_found",
    /// "changed", "stale_worktree_record", "branch_not_fully_merged", "worktree_remove_failed",
    /// "worktree_remove_timeout", "branch_delete_failed", "prune_failed"。stderr は載せない。
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupResult { pub project_id: String, pub items: Vec<CleanupItemResult> }
```

### 3.3 Core の置き場所と依存

* 新しい機能 `crates/nod-core/src/features/cleanup/`（`model.rs`・`port.rs`・`service.rs`）を作る。依存は `cleanup → repo` と `cleanup → github` の一方向だけ足す（`repo` / `github` は `cleanup` を知らない）。
* `cleanup/model.rs`: §3.2 の型と、分類の純粋関数 `classify(input: &ClassifyInput) -> Vec<CleanupItem>`・パターン一致 `matches_protected_pattern(pattern, branch) -> bool`・パターンの検証。
* `cleanup/port.rs` の `CleanupGitPort`（`Send + Sync`、同期）:
  * `local_branch_refs(&self) -> Result<Vec<LocalBranch>, AppError>`（`GitRunner` が実装する `RepoGitPort::local_branches` と名前が重なると、両方のトレイトを import した呼び出しが曖昧になるため別名にする）: `git for-each-ref --format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:track) refs/heads/`。`LocalBranch { name, tip, upstream: Option<String>, upstream_gone: bool }`。
  * `is_ancestor(&self, tip, of_ref) -> Result<bool, AppError>`: `git merge-base --is-ancestor`（終了コード 1 は `false`）。
  * `rev_parse(&self, rev) -> Result<Option<String>, AppError>`: 比較用 ref の先頭と、削除直前のブランチの先頭（`refs/heads/<branch>`）を得る（`git rev-parse --verify --quiet <rev>^{commit}`。ない場合は `None`）。
  * `first_parent_boundary(&self, tip, of_ref) -> Result<Option<String>, AppError>`: §3.1.3 の `git rev-list --first-parent --parents <tip>..<of_ref>` の最後の行の第 1 親（出力が空なら `None`）。判定（`== tip`）は Core が行う。
  * `count_unreachable(&self, tip, merge_base_ref: Option<&str>) -> Result<usize, AppError>`: §3.1.2 の `rev-list --count`。
  * `fetch_prune(&self) -> Result<(), AppError>`: `git fetch --all --prune`（タイムアウト 60 秒）。
  * `remove_worktree(&self, path) -> Result<(), AppError>`: `git worktree remove -- <path>`（`--force` なし）。タイムアウトは `AppError::Timeout`。
  * `delete_branch(&self, branch, force: bool) -> Result<DeleteBranchOutcome, AppError>`: `git branch -d -- <branch>`（`force` のとき `-D`）。`DeleteBranchOutcome { Deleted, NotFullyMerged }`。`-d` が「完全にはマージされていない」で断ったら `NotFullyMerged` を返す。
  * `prune_worktrees(&self) -> Result<(), AppError>`: `git worktree prune`。
  * `ahead_behind(&self, branch, upstream) -> Result<(usize, usize), AppError>`: §3.1.6 の `rev-list --left-right --count`。
  * `update_branch_ref(&self, branch, new_sha, old_sha) -> Result<(), AppError>`: checkout されていないブランチを `git update-ref refs/heads/<branch> <new_sha> <old_sha>` で動かす（`old_sha` と違えば Git が断る）。fast-forward であることは Core が `is_ancestor(old_sha, new_sha)` で確かめてから呼ぶ。
  * `fast_forward_worktree(&self, worktree_path, new_sha) -> Result<(), AppError>`: checkout されているブランチを、その worktree で `git merge --ff-only --no-edit <new_sha>` で進める（作業ツリーとインデックスも合わせるため `update-ref` は使わない）。
* `RepoService` に `worktree_entries(&self) -> Result<Vec<WorktreeEntry>, AppError>`（新しい `git worktree list` を `parse_worktree_list` した生の一覧。bare・prunable を含む）を pub で足す。`cleanup` は worktree の一覧・ブランチの有無・`is_bare` をここから取り、`dirty_count` は `RepoService::list_worktrees` の結果を正規化済みパス（`worktree_id`）で結び付けて使う。既定ブランチは `RepoService::resolve_default_branch`（`merge_base_ref` を含む）を使う。
* `cleanup/service.rs` の `CleanupService`:
  * `CleanupService::new(git: Arc<dyn CleanupGitPort>)`。`GitRunner` はリポジトリごとに作られるので、`CleanupService` もプロジェクトごとに作り（`app.rs` の `Project` に `RepoService` と同じ `GitRunner` を渡して持たせる）、`delete` は `CleanupService` が持つ 1 つの `std::sync::Mutex` で直列化する（＝プロジェクトごとの直列化）。
  * `plan(&self, project_id, repo_service: &RepoService, github: Option<&GithubService>, protected: &[String], fetch: bool) -> Result<CleanupPlan, AppError>`: `github` は `github.enabled == false` のとき `None`（`CleanupPlan.github = Disabled`）。`fetch` が真なら先に `fetch_prune`（失敗は `fetch: Some(Failed)` にして続ける）→ `worktree_entries` と `list_worktrees` → ブランチ一覧 → PR の状態 → `classify`。
  * `delete(&self, project_id, repo_service, github, protected, targets: &[CleanupTarget]) -> Result<CleanupResult, AppError>`: `targets` を **新しく `plan`（`fetch: false`）し直した結果と突き合わせ**、`Selectable` のものだけを消す（UI から来た分類を信じない）。突き合わせは `Worktree` は `worktree_id`、`Branch` はブランチ名、`StaleWorktrees` は種類だけで行う。同じ対象が重なっていれば最初の 1 つだけを扱う。結果は次のとおり。
    * 見つからない → `Skipped("not_found")`。`Protected` → `Skipped("protected")`。`Blocked` → `Skipped(<最初の blocked_by>)`。
    * `Worktree` で `target.branch` が新しい分類のブランチ（detached は `None`）と違う → `Skipped("changed")`（一覧を出した後で worktree のブランチが切り替わった）。
    * `Branch` で、そのブランチを prunable の記録が checkout していて、`targets` に `StaleWorktrees` がない → `Skipped("stale_worktree_record")`。
  * 消す手順（1 件ずつ、失敗しても次へ進む）:
    1. `Worktree`: `remove_worktree` → 成功したらブランチがあれば §3.3.1 のブランチ削除。worktree を消せなければブランチは消さない（`Failed("worktree_remove_failed")`、タイムアウトは `Failed("worktree_remove_timeout")`）。worktree を消せてブランチを消せなかったときは、その対象の結果をブランチ削除の結果（`Failed("branch_not_fully_merged")` / `Failed("branch_delete_failed")` / `Skipped("changed")`）にする。worktree は戻さず、ブランチは次の一覧で `branch` の候補として出る。
    2. `Branch`: §3.3.1 のブランチ削除。
    3. `StaleWorktrees`: `prune_worktrees`（失敗は `Failed("prune_failed")`）。
  * 処理順は `StaleWorktrees` → `Worktree` → `Branch`（記録を prune してから、その記録が checkout していたブランチを消せるようにするため）。prune で worktree を持たなくなったブランチのうち、`targets` にないものは消さない。
  * `update_base_branches(&self, project_id, repo_service, targets: &[BaseBranchUpdateTarget]) -> Result<BaseBranchUpdateResult, AppError>`: §3.1.6 の一覧を取り直して突き合わせる（`delete` と同じ `Mutex` で直列化）。
    * 一覧にない → `Skipped("not_found")`（遅れていなければ `Skipped("up_to_date")`）。`Diverged` → `Skipped("diverged")`。`Dirty` → `Skipped("dirty")`。`tip` か `upstream_tip` が一覧で見た値と違う → `Skipped("changed")`。
    * `Updatable` は `is_ancestor(tip, upstream_tip)` を確かめてから、worktree があれば `fast_forward_worktree`、なければ `update_branch_ref(branch, upstream_tip, tip)`。失敗は `Failed("update_failed")` にして次へ進む。
* `GithubService` に `list_pr_states(&self, repo_service: &RepoService) -> Result<Option<GhOutcome<Vec<PrState>>>, AppError>`（`None` は `gh` を動かす worktree がない＝`CleanupGithubStatus::NoWorktree`。cwd の選び方は `list_pull_requests` の `gh_worktree` と共通にする。`Err` は `plan` が `Failed` にして続ける）を、`GhPort` に `list_all_prs(&self, cwd) -> Result<GhOutcome<String>, AppError>` を、`github/model.rs` に `parse_pr_states(json) -> Result<Vec<PrState>, AppError>`（`PrState { number, state, head_ref, head_sha, is_cross_repository }`）を足す。

#### 3.3.1 ブランチの削除
1. `git branch -d -- <branch>` を試す。Git の `-d` は追跡先（なければ実行場所の `HEAD`。bare なら `.bare` の `HEAD`）と比べるため、`origin/main` にはマージ済みでもローカルの `main` が古いと断られる。これは §3.1.6 でローカルの `main` を先に更新して解消する（`-D` に広げない）。
2. `NotFullyMerged` で断られたとき、次の両方を満たすときだけ `git branch -D -- <branch>` で消す。
   * squash マージを確かめた: そのブランチの PR が `MERGED` で、その `headRefOid == tip`。
   * 直前の `rev_parse("refs/heads/<branch>")` が、新しい分類の `head_sha` と同じ（分類の後でコミットが足されていない）。違えば `Skipped("changed")`。
3. それ以外は消さずに `Failed("branch_not_fully_merged")`（`pr_closed`・`upstream_gone` で `-d` に断られたものもここに入る。UI はローカルのベースブランチが遅れていればその更新を案内する）。`-d` / `-D` のほかの失敗は `Failed("branch_delete_failed")`。

### 3.4 Infra（`src-tauri/src/infra/git_runner.rs`, `gh_runner.rs`）

* `GitRunner` が `CleanupGitPort` を実装する。リポジトリ全体のコマンドは既存どおり `GitRunner::new(git_dir)` の場所（bare なら `.bare`、通常リポジトリなら本体）で動かす。
* 書き込みのコマンド（`fetch`・`worktree remove`・`worktree prune`・`branch -d/-D`・`update-ref`・`merge --ff-only`）には、既存の共通設定（`GIT_OPTIONAL_LOCKS=0`・`GIT_TERMINAL_PROMPT=0`・`core.fsmonitor=false` 等）に加えて `-c core.hooksPath=<空の一時ディレクトリ>` を渡し、`reference-transaction` などのフックを動かさない。一時ディレクトリは呼び出し後に消す。`fetch` にはさらに `-c gc.auto=0 -c maintenance.auto=false` を渡し、fetch の後の自動メンテナンスでタイムアウトしないようにする。
* `merge --ff-only` は対象の worktree を cwd にして動かし、`-c core.hooksPath=<空の一時ディレクトリ>` で `post-merge` などのフックを動かさない。
* タイムアウト: `fetch` 60 秒、`worktree remove` 120 秒、`merge --ff-only` 60 秒（`.gitignore` された `target/` などのビルド成果物も一緒に消すため、Windows では時間がかかる）、ほかは既存の単発 5 秒（`first_parent_boundary`・`count_unreachable` は古いブランチで長い履歴をたどるので既存の長い方の 10 秒）。
* 失敗は stderr を載せずに `GitCommandFailed`（サブコマンド名・終了コード・分類のみ）。`branch -d` の「not fully merged」だけは終了コードと stderr の決まり文句（`not fully merged`）で見分けて `NotFullyMerged` にする（既存の共通設定の `LC_ALL=C` で英語で出る）。
* `GhRunner` が `list_all_prs` を実装する（`gh pr list --state all --limit 200 --json number,state,headRefName,headRefOid,isCrossRepository`、タイムアウト 20 秒、既存の環境変数と分類を使う）。

### 3.5 設定（`settings.jsonc`）

```jsonc
"worktree_cleanup": {
  // Clean up で消さないブランチ名のパターン。* は任意の文字列（/ を含む）。
  // 既定ブランチ・main・master・develop は書かなくても常に守られる。
  "protected_branches": []
}
```
* `AppSettings` に `worktree_cleanup: WorktreeCleanupSettings { protected_branches: Vec<String> }` を足す。欠けていれば既定（空）。
* `sanitized()` で、空・256 バイト超・制御文字を含むパターンを捨て、重複を除き、先頭から 64 件までにする。配列でない・文字列でない要素は項目単位で捨てる（`settings.jsonc` を作り直さない）。
* `settings_repo.rs` の `render_template` に上の説明コメントを足す。`SettingsChanges` には足さない（UI から保存しない）。
* Settings ダイアログなどがほかの項目を保存したとき（`save_app_settings` の `changes` / `settings`）も、読み込んだ `worktree_cleanup.protected_branches` を消さない（`changes` は読み込んだ設定に当てるので残る。`settings` で丸ごと渡す経路も、UI は `get_app_settings` で受け取った値をそのまま返す）。

### 3.6 IPC（`src-tauri/src/commands/git_cmds.rs`。IPC コマンドは 26 → 29 個）

* `list_cleanup_candidates(project_id: String, fetch: bool) -> Result<CleanupPlan, AppError>`
* `delete_cleanup_items(project_id: String, targets: Vec<CleanupTarget>) -> Result<CleanupResult, AppError>`
* `update_base_branches(project_id: String, targets: Vec<BaseBranchUpdateTarget>) -> Result<BaseBranchUpdateResult, AppError>`
* どれも `spawn_blocking`。WebView からパス文字列は受け取らない（worktree は `worktree_id`、ブランチは名前で指定し、Core が新しい一覧と突き合わせる）。
* 既存の `list_pull_requests` と同じく呼び出し元のウィンドウのラベルを取り、`NodService::resolve_project(label, project_id)` でそのウィンドウに開いているプロジェクトに限る（ほかのウィンドウのプロジェクトは `NotFound`）。
* 入力検証（Presentation）: `targets` は 1〜200 件。`kind` に合わない欄の組み合わせ（`Worktree` で `worktree_id` がない、`Branch` で `branch` がない・`worktree_id` がある、`StaleWorktrees` で `worktree_id` / `branch` がある）、`worktree_id` が 16 桁小文字 hex でない、`branch`（`Worktree` の任意の `branch` も含む）が空・256 バイト超・制御文字を含む・`-` で始まるものは `InvalidInput`。`update_base_branches` の `targets` は 1〜8 件で、`branch` は同じ規則、`tip` / `upstream_tip` は 40 桁小文字 hex でなければ `InvalidInput`。
* `NodService`（`app.rs`）は `project_id` から `Project`（`RepoService`・`CleanupService`）を引き、`GithubService`（`github.enabled` が偽なら `None`）・設定の `protected_branches` を渡して `CleanupService` を呼ぶだけにする。

### 3.7 UI（`ui/index.html`, `ui/app.js`, `ui/style.css`）

* Worktrees パネルのヘッダー（Refresh の隣）に **Clean up** アイコンボタン（ほうき）を足す。
* 押すと片付けモードになる。パネルの上に操作帯（`Fetch`・`Select default`・`Clear`・`Delete (N)`・`Cancel`）を出し、ウィンドウの各プロジェクトについて `list_cleanup_candidates(project_id, false)` を呼んで一覧を作る。
  * 各行は `プロジェクト名: ブランチ名`（detached は `HEAD@<短い SHA>`、stale は `Stale worktree records (N)`）、種類（`worktree` / `branch`）、基準のタグ（`merged`・`PR #12 merged`・`PR #12 closed`・`upstream gone`・`prunable`）、`PR #12 open` の印を出す。`pr` があって `reasons` に PR の基準がない `merged` / `closed` の PR（先頭が PR と違う）は `PR #12 merged · local commits differ` の印だけを出す。
  * `Selectable` はチェックボックス付き。`selected_by_default` を初期値にする。
  * `Blocked` は無効のチェックボックスと理由（`uncommitted changes`・`locked`・`unpushed commits`）。
  * `Protected` は鍵の印でチェックボックスなし。
  * **ローカルのベースブランチ**: 一覧の一番上（プロジェクトごと）に、`base_branches` を `main — 3 behind origin/main` の形で出す。`Updatable` はチェックボックス付き（初期値は `selected_by_default`）、`Diverged` / `Dirty` は無効のチェックボックスと理由（`has local commits` / `uncommitted changes`）。`Update` ボタンで、チェックしたものを `update_base_branches` に渡し（一覧で見た `tip` / `upstream_tip` を付ける）、結果を出してから一覧を出し直す。遅れているものがなければこの欄は出さない。
  * `Fetch` は全プロジェクトに `fetch: true` で呼び直す（ユーザーが変えたチェックは、同じ候補が残っていればそのまま）。`fetch` が `failed` なら「Fetch に失敗しました（候補は前回の取得のまま）」を出す。
  * `github` が `ok` / `disabled` 以外なら「PR の状態は使っていません（gh が使えません）」を出す。
* `Delete (N)` は確認ダイアログを出す。消す worktree・ブランチを並べ、「nod のターミナルで開いているタブは閉じます」「リモートのブランチは消しません」と書く。そのプロジェクトに `Updatable` のベースブランチが残っていれば、「ローカルの main が origin/main より遅れているため、一部のブランチは消せないことがあります。先に Update してください」と書く（そのまま消すこともできる）。OK で:
  1. 消す worktree に結び付いた nod のターミナルのタブを閉じる（`pty_close`）。
  2. プロジェクトごとに `delete_cleanup_items` を呼ぶ。`Worktree` の対象には一覧で見たブランチ名（detached は `null`）を `branch` に入れる。1 つのプロジェクトで 200 件を超えるときは、`StaleWorktrees` を含む最初の呼び出しから 200 件ずつに分けて順に呼ぶ（IPC の上限 §3.6）。
  3. 結果を行に出す（`Deleted` は消す、`Skipped` / `Failed` は理由を出して残す）。`detail` は短い英語の説明に置き換えて出す（例: `changed` → `changed since listed`、`stale_worktree_record` → `select stale worktree records too`、`worktree_remove_failed` → §3.8 の案内、`branch_not_fully_merged` → `not merged into local main — update it and retry`）。
  4. `get_workspace_context` で一覧を更新する。選択中の worktree を消したときは、そのプロジェクトの既定ブランチの worktree（なければ先頭）を選ぶ。
* `Cancel` または片付けモードのボタンをもう一度押すと通常の表示に戻る。片付けモードの間は worktree の選択を変えない。片付けモードの間に走る既存の一覧の更新（ウィンドウのフォーカス・`nod:workspace-changed`・CI のポーリングなど）は、片付けの一覧とチェックを上書きしない（通常の表示に戻ったときに最新の一覧を描く）。
* 削除中はボタンを無効にし、二重に押せないようにする。
* DOM API だけで組み立て、`innerHTML` などは使わない。

### 3.8 エッジケース
* Windows で外のシェル・エディタが worktree のフォルダを開いていると `git worktree remove` が失敗する → `Failed("worktree_remove_failed")` として残し、UI は「ほかのアプリがフォルダを使っていないか確かめてください」と出す。
* 一覧を出してから消すまでの間に変更が入った（未コミットの変更ができた、新しいコミットができた、worktree のブランチが切り替わった）→ `delete` での分類のやり直しで `Skipped("dirty")` / `Skipped("unpushed")` / `Skipped("changed")` になる。
* `git worktree remove` は `.gitignore` された成果物（`target/` など）も消す。消し終わる前にタイムアウトしたときは `Failed("worktree_remove_timeout")` とし、次の一覧で worktree か stale の記録として出し直す（`--force` で消し直さない）。
* 同じプロジェクトを別のウィンドウでも開いている場合、そのウィンドウのターミナルのタブは閉じない（Windows ではフォルダが使用中で `worktree_remove_failed` になりうる）。
* nod 自身が開いているプロジェクトのフォルダ（bare の親）は消さない（worktree として列挙されないため対象にならない）。
* ベースブランチの更新の後で、その worktree のターミナルやエディタが古い内容を表示していることがある（nod は差分の一覧を更新するだけ）。
* 既定ブランチが解決できない（`default_branch == ""`）→ `merged` の基準は使わず、`unpushed` の判定は `refs/remotes/*` と PR だけで行う。
* 空のリポジトリ・ブランチが 1 つもない → 選べる候補はない（通常リポジトリでは本体の worktree が `Protected` で 1 行だけ出る。bare では空の一覧）。

---

## 4. セキュリティ
* 消すのは Core が新しく取り直した一覧で `Selectable` と判定したものだけ。WebView から来た分類やパスは使わない。
* `git worktree remove --force` は使わない。`git branch -D` は、PR が `MERGED` でその `headRefOid` がブランチの先頭と同じ（squash マージ）で、先頭が分類のときから変わっていないときだけ使う。
* ベースブランチは fast-forward だけで動かす（`update-ref` に古い値を渡し、`merge` は `--ff-only`）。未コミットの変更がある worktree・lock された worktree・追跡先より進んだブランチは動かさない。
* ブランチ名は `--` の後ろに置き、`-` で始まる名前は Presentation で拒否する（Git が返した名前と一致しないものは Core が `not_found` にする）。`rev_parse` などに渡すブランチは `refs/heads/<branch>` の完全な名前にし、同名のタグや `HEAD` などと取り違えない。
* IPC は呼び出し元のウィンドウで開いているプロジェクトだけを対象にする（§3.6）。
* 書き込みのコマンドはフックを動かさない（§3.4）。
* 片付けの入口は nod のウィンドウのボタンだけ。CLI・シングルインスタンスの引数からは呼べない。

---

## 5. 受け入れ基準

### Core（`cleanup/model.rs`・`service.rs`）
- [x] [自動テスト] 既定ブランチ・`main`・`master`・`develop`・`protected_branches` に一致するブランチが `Protected` になり、`selected_by_default == false` になる。
- [x] [自動テスト] `*` のパターン（`release/*` が `release/1.0` と `release/a/b` に一致し `releases/1` に一致しない、`*` だけで全部に一致）の一致を確かめる。
- [x] [自動テスト] 通常リポジトリの本体の worktree が `Protected` になる。
- [x] [自動テスト] `dirty_count > 0`・`is_locked`・`unpushed` のそれぞれで `Blocked` になり、`blocked_by` に理由が入り、ほかの基準に当たっても `selected_by_default == false` になる。
- [x] [自動テスト] `unpushed` の数が 0 でも 1 以上でも、PR が `MERGED` / `CLOSED` で `headRefOid == tip` なら `unpushed` にならない。
- [x] [自動テスト] `merged`・`pr_merged`・`pr_closed`・`upstream_gone`・`prunable` のそれぞれで `selected_by_default == true` になる。
- [x] [自動テスト] 先頭が比較用 ref と同じブランチと、`first_parent_boundary` が先頭と同じ（first-parent の履歴の上にある）ブランチは `merged` にならず、マージコミットの第 2 親側にある先頭は `merged` になる。
- [x] [自動テスト] 先頭がない worktree は `unpushed` にならず、`default_branch == ""` のときは `merged` の判定（`is_ancestor`）を呼ばない。
- [x] [自動テスト] `PR open` のブランチは、`upstream_gone` に当たっても `selected_by_default == false` になる。
- [x] [自動テスト] PR が `MERGED` / `CLOSED` でも `headRefOid` がブランチの先頭と違えば `pr_merged` / `pr_closed` にならず（ほかの基準がなければ `selected_by_default == false`）、`pr` には PR が入る。
- [x] [自動テスト] `pr/<番号>` は番号で、ほかは `headRefName` と `isCrossRepository == false` で PR と結び付き、複数あれば番号が一番大きいものを使う。
- [x] [自動テスト] `gh` が使えないとき（`GhNotFound` 等）・worktree がないとき・`list_all_prs` が `Err`（タイムアウト）や壊れた JSON を返したとき・`github.enabled == false` のとき、エラーにせず PR なしで分類され `CleanupPlan.github` に状態（`gh_not_found` / `no_worktree` / `failed` / `disabled` 等）が入る。
- [x] [自動テスト] `fetch: true` で `fetch_prune` が失敗しても候補が返り、`fetch == Some(Failed)` になる。
- [x] [自動テスト] `delete` が新しい分類と突き合わせ、`Protected` / `Blocked` / 見つからない対象を `Skipped` にし、`Selectable` だけを消す（モックの `CleanupGitPort` で呼ばれたコマンドを確かめる）。重なった対象は 1 回だけ扱う。
- [x] [自動テスト] `Worktree` の対象のブランチ名が新しい分類と違えば `Skipped("changed")` になり、何も消さない。
- [x] [自動テスト] prunable の記録が checkout しているブランチは `branch` の候補に出て、`targets` に `StaleWorktrees` がなければ `Skipped("stale_worktree_record")`、あれば prune の後に消される。
- [x] [自動テスト] worktree の削除に失敗（タイムアウトを含む）したらブランチを消さず、次の対象へ進む。worktree を消せてブランチの `-d` が断られたときは、その対象が `Failed("branch_not_fully_merged")` になる。
- [x] [自動テスト] `-d` が `NotFullyMerged` のとき、PR が `MERGED` で `headRefOid == tip` で、かつ `rev_parse` の先頭が分類と同じときだけ `-D` を呼ぶ。先頭が変わっていれば `Skipped("changed")`。`count_unreachable == 0` だけ・PR が `CLOSED` のときは `-D` を呼ばず `Failed("branch_not_fully_merged")` にする。
- [x] [自動テスト] `base_branches` に、既定ブランチ・`main`・`master`・`develop` のうち遅れているものだけが入り、`ahead > 0` は `Diverged`、checkout している worktree が dirty・lock は `Dirty`、それ以外は `Updatable`（`selected_by_default == true`）になる。追跡先がない・消えたもの、`protected_branches` に一致するだけのものは入らない。
- [x] [自動テスト] `update_base_branches` が一覧を取り直し、`not_found` / `up_to_date` / `diverged` / `dirty` / `changed` を `Skipped` にし、`Updatable` だけを、worktree があれば `fast_forward_worktree`、なければ `update_branch_ref(branch, upstream_tip, tip)` で動かす（モックで呼ばれたコマンドを確かめる）。
- [x] [自動テスト] 処理順が `StaleWorktrees` → `Worktree` → `Branch` になる。
- [x] [自動テスト] `parse_pr_states` が `MERGED` / `CLOSED` / `OPEN` と欠けた欄を扱える。

### Settings
- [x] [自動テスト] `worktree_cleanup` がない設定を既定（空）で読み、空・256 バイト超・制御文字・重複・文字列でない要素を捨て、64 件までにする。
- [x] [自動テスト] ひな形に `worktree_cleanup.protected_branches` の説明コメントが入る。
- [x] [自動テスト] `protected_branches` を書いた `settings.jsonc` に `save_app_settings` の `changes`（`layout` など）を保存しても、`protected_branches` が残る。

### Infra（実 Git の結合テスト `src-tauri/tests/integration_git.rs`）
- [ ] [自動テスト] 一時ディレクトリの `.bare` + worktree のフィクスチャで、マージ済み（`--no-ff` のマージコミット）ブランチの worktree・`.bare` から `git worktree add -b` で作ったばかりのブランチの worktree（既定ブランチがその後に進んでいる）・未コミットの変更がある worktree・push していないコミットがあるブランチ・フォルダを消した worktree・保護ブランチを作り、`list_cleanup_candidates` 相当の結果が §3.1 のとおりに分かれる（作ったばかりのブランチは `merged` にならない）。
- [ ] [自動テスト] 消すと worktree のフォルダ・ブランチ・stale の記録が消え、`Blocked` / `Protected` のものと未選択のものは残る。
- [ ] [自動テスト] `upstream_gone` を、ローカルの bare をリモートにしたフィクスチャでリモートのブランチを消して `fetch_prune` した後に確かめる。同じフィクスチャで、リモートの `main` にだけマージされ（ローカルの `main` は古いまま）追跡先が消えたブランチが、`-d` で断られて `-D` は使われずに残り（`branch_not_fully_merged`）、ローカルの `main` を `update_base_branches` で更新した後には `-d` で消える。
- [ ] [自動テスト] `branch -d` の「not fully merged」が `NotFullyMerged` に分類される。
- [ ] [自動テスト] `first_parent_boundary` が、first-parent の履歴の上の先頭では先頭そのものを、マージコミットの第 2 親側の先頭ではそれ以外を返す。
- [ ] [自動テスト] `update_base_branches` で、checkout されていないベースブランチは `update-ref` で、worktree で checkout されているベースブランチは `merge --ff-only` で追跡先に合い、その worktree の作業ツリーも新しい内容になる。追跡先より進んだブランチは動かない。
- [ ] [自動テスト] 書き込みのコマンドで、リポジトリに置いた `reference-transaction` / `post-checkout` / `post-merge` フックが動かない。

### Presentation / 構成
- [ ] [自動テスト] `targets` の件数（0 件・201 件）・欄の組み合わせ・16 桁 hex でない `worktree_id`・`-` で始まるブランチ名・制御文字を `InvalidInput` にする。`update_base_branches` の件数（0 件・9 件）と 40 桁 hex でない `tip` / `upstream_tip` も `InvalidInput` にする。
- [ ] [自動テスト] `architecture.rs` の `generate_handler!` 登録コマンド数の期待値が 29 になり、`ui/app.js` の `invoke` 名がすべて登録されている。

### 手動確認
- [ ] [手動確認] Clean up を押すと、マージ済み・PR マージ済み・リモートのブランチが消えたものに最初からチェックが入り、`main`・`develop` は鍵の印で、作業中のブランチはチェックなしで出る。
- [ ] [手動確認] チェックを外したものは消えず、チェックを足したものは消える。
- [ ] [手動確認] `Fetch` の後に、GitHub でブランチを消した PR のブランチが `upstream gone` で出る。
- [ ] [手動確認] `Fetch` の後にローカルの `main` が遅れていれば一番上に出て、`Update` で追跡先に合い、そのあと普通のマージで消したブランチを `-d` で消せる。
- [ ] [手動確認] 消した worktree のターミナルのタブが閉じ、選択中の worktree を消したときに別の worktree が選ばれる。
- [ ] [手動確認] Windows で、外のエディタが開いている worktree を消そうとすると失敗が表示され、ほかの対象は消える。
