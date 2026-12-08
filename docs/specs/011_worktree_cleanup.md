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
* 片付けモードの **Fetch** ボタンで `git fetch --all --prune` を走らせ、リモートのブランチが消えたかを最新にしてから候補を出し直す（自動では fetch しない）。
* **Delete** で確認ダイアログを出し、OK で選んだものを消す。結果（消せた・飛ばした・失敗）を候補ごとに表示する。
* `settings.jsonc` に `worktree_cleanup.protected_branches`（保護するブランチ名のパターン）を足す。

### Out-of-Scope
* リモートのブランチ（`git push --delete`）・GitHub の PR への書き込み。
* 未コミットの変更がある worktree・push していないコミットがあるブランチの削除（`git worktree remove --force` / 根拠のない `git branch -D`）。
* 自動での片付け（起動時・定期実行）と自動の `fetch`。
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
* `unpushed`: ブランチ（detached はその HEAD）に、どこにもないコミットがある。「どこにもない」は次のすべてを満たすこと。
  * 既定ブランチの比較用 ref（`DefaultBranch.merge_base_ref`。例: `origin/main`）から届かないコミットが 1 つ以上ある。
  * `refs/remotes/*` のどれからも届かないコミットが 1 つ以上ある。
  * そのブランチの PR（§3.1.4）がマージ済み・クローズ済みで、その `headRefOid` がブランチの先頭と同じ、ではない。
  * Infra は `git rev-list --count <tip> --not <merge_base_ref> --remotes`（`merge_base_ref` が空なら省く）の数だけを返し、Core が PR との一致と合わせて判定する。

#### 3.1.3 選べる（Selectable）と既定のチェック
保護でも消せないでもないものは選べる。そのうち次の **基準（`reasons`）** のどれかに当たるものに最初からチェックを入れる（`selected_by_default = true`）。どれにも当たらないもの（作業中の topic ブランチなど）はチェックなしで出し、ユーザーが自分でチェックすれば消せる。
* `merged`: ブランチの先頭が既定ブランチの比較用 ref から届く（`git merge-base --is-ancestor <tip> <merge_base_ref>`）。ただし次は `merged` にしない（作ったばかりのブランチを消さないため）。
  * 先頭が比較用 ref の先頭と同じ。
  * ブランチの reflog が 1 件以下（作ってから 1 度もコミットが動いていない）か、reflog がない。
* `pr_merged`: そのブランチの PR がマージ済み（`MERGED`）。
* `pr_closed`: そのブランチの PR がマージされずにクローズ済み（`CLOSED`）。
* `upstream_gone`: 追跡先が設定されていて、その ref が消えている（`git for-each-ref` の `%(upstream:track)` が `[gone]`）。
* `prunable`: stale worktree records の行は常にこの基準を持つ（`git worktree prune` は記録を消すだけで、ファイルやコミットは消さない）。

PR が開いている（`OPEN`）ブランチは `pr_open` の印を付けて表示し、基準には数えない（ほかの基準に当たってもチェックは入れない）。

detached HEAD の worktree はブランチを持たないので `merged` / PR / `upstream_gone` の基準に当たらず、チェックなしで出す（`unpushed` なら Blocked）。

#### 3.1.4 PR とブランチの突き合わせ
* `github.enabled == true` のときだけ、`gh pr list --state all --limit 200 --json number,state,headRefName,headRefOid,isCrossRepository` を 1 回呼ぶ（cwd は既存の `list_pull_requests` と同じ worktree 選び）。
* `pr/<番号>` のブランチ（`imported_pr_number` が `Some`）はその番号の PR と、それ以外のブランチは `headRefName` が同じで `isCrossRepository == false` の PR と結び付ける。同じブランチに PR が複数あれば番号が一番大きいものを使う。
* `gh` がない・未ログイン・GitHub のリポジトリでない・タイムアウトは失敗にせず、PR を使わずに分類して `CleanupPlan.github` にその状態を返す（UI は「PR の状態は使っていません」と一言出す）。

#### 3.1.5 並び順
プロジェクトの中で、worktree（Worktrees 一覧と同じ順）→ branch（名前順）→ stale worktree records の順。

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

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupPlan {
    pub project_id: String,
    pub default_branch: String,
    pub github: CleanupGithubStatus,     // ok | disabled | gh_not_found | not_authenticated | not_github_repo | failed
    pub fetch: Option<CleanupFetchOutcome>, // fetch しなかったら None。ok | failed（失敗しても候補は出す）
    pub items: Vec<CleanupItem>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupTarget {
    pub kind: CleanupKind,
    pub worktree_id: Option<String>,     // kind == Worktree
    pub branch: Option<String>,          // kind == Branch
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CleanupOutcome { Deleted, Skipped, Failed }

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupItemResult {
    pub target: CleanupTarget,
    pub outcome: CleanupOutcome,
    /// 分類済みの短い理由。例: "protected", "dirty", "unpushed", "locked", "not_found",
    /// "branch_not_fully_merged", "worktree_remove_failed", "branch_delete_failed"。stderr は載せない。
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CleanupResult { pub project_id: String, pub items: Vec<CleanupItemResult> }
```

### 3.3 Core の置き場所と依存

* 新しい機能 `crates/nod-core/src/features/cleanup/`（`model.rs`・`port.rs`・`service.rs`）を作る。依存は `cleanup → repo` と `cleanup → github` の一方向だけ足す（`repo` / `github` は `cleanup` を知らない）。
* `cleanup/model.rs`: §3.2 の型と、分類の純粋関数 `classify(input: &ClassifyInput) -> Vec<CleanupItem>`・パターン一致 `matches_protected_pattern(pattern, branch) -> bool`・パターンの検証。
* `cleanup/port.rs` の `CleanupGitPort`（`Send + Sync`、同期）:
  * `local_branches(&self) -> Result<Vec<LocalBranch>, AppError>`: `git for-each-ref --format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:track) refs/heads/`。`LocalBranch { name, tip, upstream: Option<String>, upstream_gone: bool }`。
  * `is_ancestor(&self, tip, of_ref) -> Result<bool, AppError>`: `git merge-base --is-ancestor`（終了コード 1 は `false`）。
  * `rev_parse(&self, rev) -> Result<Option<String>, AppError>`: 比較用 ref の先頭を得る。
  * `reflog_len(&self, branch) -> Result<usize, AppError>`: `git reflog show --format=%H refs/heads/<branch> --`（ない場合は 0）。
  * `count_unreachable(&self, tip, merge_base_ref: Option<&str>) -> Result<usize, AppError>`: §3.1.2 の `rev-list --count`。
  * `fetch_prune(&self) -> Result<(), AppError>`: `git fetch --all --prune`（タイムアウト 60 秒）。
  * `remove_worktree(&self, path) -> Result<(), AppError>`: `git worktree remove -- <path>`（`--force` なし）。
  * `delete_branch(&self, branch, force: bool) -> Result<DeleteBranchOutcome, AppError>`: `git branch -d -- <branch>`（`force` のとき `-D`）。`-d` が「完全にはマージされていない」で断ったら `NotFullyMerged` を返す。
  * `prune_worktrees(&self) -> Result<(), AppError>`: `git worktree prune`。
* `cleanup/service.rs` の `CleanupService`:
  * `plan(&self, project_id, repo_service: &RepoService, github: Option<&GithubService>, protected: &[String], fetch: bool) -> Result<CleanupPlan, AppError>`: `fetch` が真なら先に `fetch_prune`（失敗は `fetch: Some(Failed)` にして続ける）→ 新しい `git worktree list`（`prunable` を含む生の一覧と `RepoService::list_worktrees` の `dirty_count`）→ ブランチ一覧 → PR の状態 → `classify`。
  * `delete(&self, project_id, repo_service, github, protected, targets: &[CleanupTarget]) -> Result<CleanupResult, AppError>`: `targets` を **新しく `plan` し直した結果と突き合わせ**、`Selectable` のものだけを消す（UI から来た分類を信じない）。`Protected` は `Skipped("protected")`、`Blocked` は `Skipped(<最初の blocked_by>)`、見つからないものは `Skipped("not_found")`。同じプロジェクトの `delete` は `Mutex` で直列化する。
  * 消す手順（1 件ずつ、失敗しても次へ進む）:
    1. `Worktree`: `remove_worktree` → 成功したらブランチがあれば §3.3.1 のブランチ削除。worktree を消せなければブランチは消さない（`Failed("worktree_remove_failed")`）。
    2. `Branch`: §3.3.1 のブランチ削除。
    3. `StaleWorktrees`: `prune_worktrees`。
  * 処理順は `StaleWorktrees` → `Worktree` → `Branch`（prune 後に worktree を持たなくなったブランチを、同じ呼び出しでは消さない。ユーザーが次の一覧で確かめてから消す）。
* `GithubService` に `list_pr_states(&self, repo_service: &RepoService) -> Result<GhOutcome<Vec<PrState>>, AppError>` を、`GhPort` に `list_all_prs(&self, cwd) -> Result<GhOutcome<String>, AppError>` を、`github/model.rs` に `parse_pr_states(json) -> Result<Vec<PrState>, AppError>`（`PrState { number, state, head_ref, head_sha, is_cross_repository }`）を足す。

#### 3.3.1 ブランチの削除
1. `git branch -d -- <branch>` を試す。
2. `NotFullyMerged` で断られたとき、そのブランチの PR が `MERGED` で `headRefOid == tip` なら（squash マージ）`git branch -D -- <branch>` で消す。
3. それ以外は消さずに `Failed("branch_not_fully_merged")`。

### 3.4 Infra（`src-tauri/src/infra/git_runner.rs`, `gh_runner.rs`）

* `GitRunner` が `CleanupGitPort` を実装する。リポジトリ全体のコマンドは既存どおり `GitRunner::new(git_dir)` の場所（bare なら `.bare`、通常リポジトリなら本体）で動かす。
* 書き込みのコマンド（`fetch`・`worktree remove`・`worktree prune`・`branch -d/-D`）には、既存の共通設定（`GIT_OPTIONAL_LOCKS=0`・`GIT_TERMINAL_PROMPT=0`・`core.fsmonitor=false` 等）に加えて `-c core.hooksPath=<空の一時ディレクトリ>` を渡し、`reference-transaction` などのフックを動かさない。一時ディレクトリは呼び出し後に消す。
* タイムアウト: `fetch` 60 秒、`worktree remove` 30 秒、ほかは既存の単発 5 秒。
* 失敗は stderr を載せずに `GitCommandFailed`（サブコマンド名・終了コード・分類のみ）。`branch -d` の「not fully merged」だけは終了コードと stderr の決まり文句（`not fully merged`）で見分けて `NotFullyMerged` にする（`LC_ALL=C` を付けて英語で出させる）。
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

### 3.6 IPC（`src-tauri/src/commands/git_cmds.rs`。IPC コマンドは 26 → 28 個）

* `list_cleanup_candidates(project_id: String, fetch: bool) -> Result<CleanupPlan, AppError>`
* `delete_cleanup_items(project_id: String, targets: Vec<CleanupTarget>) -> Result<CleanupResult, AppError>`
* どちらも `spawn_blocking`。WebView からパス文字列は受け取らない（worktree は `worktree_id`、ブランチは名前で指定し、Core が新しい一覧と突き合わせる）。
* 入力検証（Presentation）: `targets` は 1〜200 件。`kind` に合わない欄の組み合わせ（`Worktree` で `worktree_id` がない、`Branch` で `branch` がない等）、`branch` が空・256 バイト超・制御文字を含む・`-` で始まるものは `InvalidInput`。
* `NodService`（`app.rs`）は `project_id` から `RepoService` を引き、`GithubService`・設定の `protected_branches`・`github.enabled` を渡して `CleanupService` を呼ぶだけにする。

### 3.7 UI（`ui/index.html`, `ui/app.js`, `ui/style.css`）

* Worktrees パネルのヘッダー（Refresh の隣）に **Clean up** アイコンボタン（ほうき）を足す。
* 押すと片付けモードになる。パネルの上に操作帯（`Fetch`・`Select default`・`Clear`・`Delete (N)`・`Cancel`）を出し、ウィンドウの各プロジェクトについて `list_cleanup_candidates(project_id, false)` を呼んで一覧を作る。
  * 各行は `プロジェクト名: ブランチ名`（detached は `HEAD@<短い SHA>`、stale は `Stale worktree records (N)`）、種類（`worktree` / `branch`）、基準のタグ（`merged`・`PR #12 merged`・`PR #12 closed`・`upstream gone`・`prunable`）、`PR #12 open` の印を出す。
  * `Selectable` はチェックボックス付き。`selected_by_default` を初期値にする。
  * `Blocked` は無効のチェックボックスと理由（`uncommitted changes`・`locked`・`unpushed commits`）。
  * `Protected` は鍵の印でチェックボックスなし。
  * `Fetch` は全プロジェクトに `fetch: true` で呼び直す（ユーザーが変えたチェックは、同じ候補が残っていればそのまま）。`fetch` が `failed` なら「Fetch に失敗しました（候補は前回の取得のまま）」を出す。
  * `github` が `ok` / `disabled` 以外なら「PR の状態は使っていません（gh が使えません）」を出す。
* `Delete (N)` は確認ダイアログを出す。消す worktree・ブランチを並べ、「nod のターミナルで開いているタブは閉じます」「リモートのブランチは消しません」と書く。OK で:
  1. 消す worktree に結び付いた nod のターミナルのタブを閉じる（`pty_close`）。
  2. プロジェクトごとに `delete_cleanup_items` を呼ぶ。
  3. 結果を行に出す（`Deleted` は消す、`Skipped` / `Failed` は理由を出して残す）。
  4. `get_workspace_context` で一覧を更新する。選択中の worktree を消したときは、そのプロジェクトの既定ブランチの worktree（なければ先頭）を選ぶ。
* `Cancel` または片付けモードのボタンをもう一度押すと通常の表示に戻る。片付けモードの間は worktree の選択を変えない。
* 削除中はボタンを無効にし、二重に押せないようにする。
* DOM API だけで組み立て、`innerHTML` などは使わない。

### 3.8 エッジケース
* Windows で外のシェル・エディタが worktree のフォルダを開いていると `git worktree remove` が失敗する → `Failed("worktree_remove_failed")` として残し、UI は「ほかのアプリがフォルダを使っていないか確かめてください」と出す。
* 一覧を出してから消すまでの間に変更が入った（未コミットの変更ができた、新しいコミットができた）→ `delete` での分類のやり直しで `Skipped("dirty")` / `Skipped("unpushed")` になる。
* nod 自身が開いているプロジェクトのフォルダ（bare の親）は消さない（worktree として列挙されないため対象にならない）。
* 既定ブランチが解決できない（`default_branch == ""`）→ `merged` の基準は使わず、`unpushed` の判定は `refs/remotes/*` と PR だけで行う。
* 空のリポジトリ・ブランチが 1 つもない → 候補なし（空の一覧）。

---

## 4. セキュリティ
* 消すのは Core が新しく取り直した一覧で `Selectable` と判定したものだけ。WebView から来た分類やパスは使わない。
* `git worktree remove --force` と、§3.3.1 の squash マージ以外での `git branch -D` は使わない。
* ブランチ名は `--` の後ろに置き、`-` で始まる名前は Presentation で拒否する（Git が返した名前と一致しないものは Core が `not_found` にする）。
* 書き込みのコマンドはフックを動かさない（§3.4）。
* 片付けの入口は nod のウィンドウのボタンだけ。CLI・シングルインスタンスの引数からは呼べない。

---

## 5. 受け入れ基準

### Core（`cleanup/model.rs`・`service.rs`）
- [ ] [自動テスト] 既定ブランチ・`main`・`master`・`develop`・`protected_branches` に一致するブランチが `Protected` になり、`selected_by_default == false` になる。
- [ ] [自動テスト] `*` のパターン（`release/*` が `release/1.0` と `release/a/b` に一致し `releases/1` に一致しない、`*` だけで全部に一致）の一致を確かめる。
- [ ] [自動テスト] 通常リポジトリの本体の worktree が `Protected` になる。
- [ ] [自動テスト] `dirty_count > 0`・`is_locked`・`unpushed` のそれぞれで `Blocked` になり、`blocked_by` に理由が入り、ほかの基準に当たっても `selected_by_default == false` になる。
- [ ] [自動テスト] `unpushed` の数が 0 でも 1 以上でも、PR が `MERGED` / `CLOSED` で `headRefOid == tip` なら `unpushed` にならない。
- [ ] [自動テスト] `merged`・`pr_merged`・`pr_closed`・`upstream_gone`・`prunable` のそれぞれで `selected_by_default == true` になる。
- [ ] [自動テスト] 先頭が比較用 ref と同じブランチと、reflog が 1 件以下のブランチは `merged` にならない。
- [ ] [自動テスト] `PR open` のブランチは、`upstream_gone` に当たっても `selected_by_default == false` になる。
- [ ] [自動テスト] `pr/<番号>` は番号で、ほかは `headRefName` と `isCrossRepository == false` で PR と結び付き、複数あれば番号が一番大きいものを使う。
- [ ] [自動テスト] `gh` が使えないとき（`GhNotFound` 等）・`github.enabled == false` のとき、PR なしで分類され `CleanupPlan.github` に状態が入る。
- [ ] [自動テスト] `delete` が新しい分類と突き合わせ、`Protected` / `Blocked` / 見つからない対象を `Skipped` にし、`Selectable` だけを消す（モックの `CleanupGitPort` で呼ばれたコマンドを確かめる）。
- [ ] [自動テスト] worktree の削除に失敗したらブランチを消さず、次の対象へ進む。
- [ ] [自動テスト] `-d` が `NotFullyMerged` のとき、PR が `MERGED` で `headRefOid == tip` なら `-D` を呼び、そうでなければ `Failed("branch_not_fully_merged")` にする。
- [ ] [自動テスト] 処理順が `StaleWorktrees` → `Worktree` → `Branch` になる。
- [ ] [自動テスト] `parse_pr_states` が `MERGED` / `CLOSED` / `OPEN` と欠けた欄を扱える。

### Settings
- [ ] [自動テスト] `worktree_cleanup` がない設定を既定（空）で読み、空・256 バイト超・制御文字・重複・文字列でない要素を捨て、64 件までにする。
- [ ] [自動テスト] ひな形に `worktree_cleanup.protected_branches` の説明コメントが入る。

### Infra（実 Git の結合テスト `src-tauri/tests/integration_git.rs`）
- [ ] [自動テスト] 一時ディレクトリの `.bare` + worktree のフィクスチャで、マージ済みブランチの worktree・作ったばかりのブランチの worktree・未コミットの変更がある worktree・push していないコミットがあるブランチ・フォルダを消した worktree・保護ブランチを作り、`list_cleanup_candidates` 相当の結果が §3.1 のとおりに分かれる。
- [ ] [自動テスト] 消すと worktree のフォルダ・ブランチ・stale の記録が消え、`Blocked` / `Protected` のものと未選択のものは残る。
- [ ] [自動テスト] `upstream_gone` を、ローカルの bare をリモートにしたフィクスチャでリモートのブランチを消して `fetch_prune` した後に確かめる。
- [ ] [自動テスト] `branch -d` の「not fully merged」が `NotFullyMerged` に分類される。
- [ ] [自動テスト] 書き込みのコマンドで、リポジトリに置いた `reference-transaction` / `post-checkout` フックが動かない。

### Presentation / 構成
- [ ] [自動テスト] `targets` の件数（0 件・201 件）・欄の組み合わせ・`-` で始まるブランチ名・制御文字を `InvalidInput` にする。
- [ ] [自動テスト] `architecture.rs` の `generate_handler!` 登録コマンド数の期待値が 28 になり、`ui/app.js` の `invoke` 名がすべて登録されている。

### 手動確認
- [ ] [手動確認] Clean up を押すと、マージ済み・PR マージ済み・リモートのブランチが消えたものに最初からチェックが入り、`main`・`develop` は鍵の印で、作業中のブランチはチェックなしで出る。
- [ ] [手動確認] チェックを外したものは消えず、チェックを足したものは消える。
- [ ] [手動確認] `Fetch` の後に、GitHub でブランチを消した PR のブランチが `upstream gone` で出る。
- [ ] [手動確認] 消した worktree のターミナルのタブが閉じ、選択中の worktree を消したときに別の worktree が選ばれる。
- [ ] [手動確認] Windows で、外のエディタが開いている worktree を消そうとすると失敗が表示され、ほかの対象は消える。
