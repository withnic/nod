# 005: GitHub の Pull Request 連携（一覧・状態・worktree への取り込み）

## 1. 背景・目的

`nod` はローカルの Git だけを見ているため、AI エージェントが作った PR のレビュー状態や CI の結果を確かめるにはブラウザを開く必要がある。また、手元に worktree のない PR（他の人やエージェントが別の環境で作った PR）は、自分で worktree を作ってからでないと `nod` でレビューできない。

本仕様では、ログイン済みの GitHub CLI（`gh`）を `nod` から呼び出し、次の 2 つを足す。

1. **PR の一覧と状態**: プロジェクトの開いている PR を「Pull Requests」パネルに一覧表示し、Worktrees 一覧の対応する worktree にも PR 番号・レビュー状態・CI の結果をバッジで出す。
2. **PR の差分をレビュー**: 手元に worktree のない PR を、既存の worktree の隣に worktree として取り込み、既存の差分ビューア・`viewed`・ターミナルでレビューできるようにする。取り込んだ PR に新しい push があれば、nod から最新を取り直せる。

---

## 2. スコープ定義

### In-Scope
* **`gh` CLI 経由の GitHub 連携**: `nod` は GitHub のトークンを持たず、HTTP クライアントも足さない。`gh` が `PATH` にない・未ログイン・GitHub のリポジトリでない場合は、Pull Requests パネルにその旨と対処（`gh auth login` 等）を表示し、他の機能は今までどおり動く。
* **連携のオン/オフと使えるかどうかの表示**: `settings.json` の `github.enabled`（既定 `true`）と Settings 画面のチェックボックスで切り替える。オンの間は外枠に Pull Requests のアイコンが常に出て、選択中のプロジェクトで `gh` が使えないときはアイコンを薄くし、ツールチップに理由（未インストール・未ログイン・GitHub のリポジトリでない）を出す。オフにするとアイコン・パネル・バッジを出さず、`gh` も一切呼ばない。
* **Pull Requests パネル**: 選択中のプロジェクトの開いている PR（最大 100 件、更新日時の新しい順）を一覧表示する。各行に番号・タイトル・作成者・Draft・レビュー状態・CI の結果・手元の worktree の有無を出す。起動時（各プロジェクト 1 回）・パネルを開いたとき・パネルの Refresh・Worktrees 一覧の Refresh・プロジェクト切替時・取り込み/更新の後・連携をオンにしたときに取得し直す（定期的な自動取得はしない。バッジは最後に取得した結果を表示し続ける）。
* **Worktrees 一覧のバッジ**: PR に対応する worktree の行に `#<番号>`・レビュー状態・CI の結果を小さく表示し、ツールチップに PR のタイトルを出す。
* **PR の取り込み**: Pull Requests パネルの PR を選ぶと、
  * PR のブランチがすでに手元の worktree で開かれていれば、その worktree を選択する（新しく作らない）。
  * なければ、`gh pr checkout <番号> --branch pr/<番号> --worktree <パス>` で既存の worktree の隣に作り、Worktrees 一覧に加えて選択する。
* **取り込んだ PR の更新**: nod が取り込んだ PR の worktree（ブランチ名 `pr/<番号>`）に「Update」操作を付け、PR の最新の head を fast-forward で取り込む。未コミットの変更がある・fast-forward できない（force push 等）場合は何も変えずに理由を表示する。
* **PR・CI のページをブラウザで開く**: PR 番号を押すと PR のページ、CI のアイコンを押すと CI のページ（失敗があれば最初に失敗したチェック、なければ実行中のチェック、どちらもなければ PR の Checks タブ）を既定のブラウザで開く。開けるのは `https://github.com/` の URL だけ。
* **`settings.json` への `pull_requests` パネル追加**: 既存の 4 パネルと同じく位置・スロット・表示を設定できる。

### Out-of-Scope
* PR へのコメント・レビュー（Approve / Request changes）の送信、PR の作成・マージ・クローズ。
* 取り込んだ worktree・`pr/<番号>` ブランチの nod からの削除（ターミナルで `git worktree remove` 等を使う）。
* 閉じた PR・マージ済み PR の一覧、PR の検索・絞り込み、101 件目以降の取得。
* `https://github.com/` 以外の URL を開くこと（GitHub Enterprise Server・外部 CI サービスのページ。外部 CI のチェックは PR の Checks タブで代わりに開く）。Tauri の opener / shell プラグインは足さない。
* GitHub Enterprise Server 固有の設定（`gh` が対応している範囲でそのまま動けばよく、nod 側で特別扱いしない）。
* 定期的な自動取得（ポーリング）・通知。
* WebView からの外部ネットワーク通信（CSP は変えない。通信するのは Rust 側から起動する `gh` だけ）。

---

## 3. 詳細仕様

### 3.1 Core（`crates/nod-core/src/features/github/`）

新しい機能 `github` を足す。機能間の依存は `github` → `repo`（`WorktreeInfo` を受け取って突き合わせる）の一方向とし、`repo` / `diff` / `viewed` は `github` を知らない。

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubStatus {
    Ok,
    GhNotFound,        // gh が PATH にない
    NotAuthenticated,  // gh auth status が未ログイン
    NotGithubRepo,     // GitHub のリモートがない／gh がリポジトリを決められない
    NoWorktree,        // プロジェクトに gh を実行できる worktree がない
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision { Approved, ChangesRequested, ReviewRequired, None }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiState { Success, Failure, Pending, None }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    pub author: String,                  // login。取得できない場合は空文字
    pub url: String,                     // PR のページ
    pub ci_url: Option<String>,          // CI のページ（下の規則。ci_state == None のときは None）
    pub head_ref: String,                // headRefName
    pub head_sha: String,                // headRefOid（40 桁）
    pub base_ref: String,                // baseRefName
    pub is_draft: bool,
    pub is_cross_repository: bool,       // フォークからの PR
    pub review_decision: ReviewDecision,
    pub ci_state: CiState,
    pub updated_at: String,              // RFC3339
    pub local_worktree_id: Option<String>, // 対応する手元の worktree
    pub is_imported: bool,               // 対応する worktree が nod の取り込み（pr/<番号>）か
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestListResponse {
    pub project_id: String,
    pub status: GithubStatus,
    pub items: Vec<PullRequestSummary>,  // status != Ok のときは空
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestCheckoutResult {
    pub worktree_id: String,
    pub created: bool,                   // true: 新しく取り込んだ / false: 既存の worktree を選んだ
}
```

* **`gh pr list` の JSON の解析（純粋関数）**: `gh pr list --state open --limit 100 --json number,title,author,url,headRefName,headRefOid,baseRefName,isDraft,isCrossRepository,reviewDecision,statusCheckRollup,updatedAt` の出力を解析する。未知のフィールドは無視し、欠けたフィールドは既定値（空文字・`false`・`None`）にする。`reviewDecision` の `APPROVED` / `CHANGES_REQUESTED` / `REVIEW_REQUIRED` 以外（空文字・`null` を含む）は `None`。結果は `updated_at` の新しい順に並べる。
* **CI の結果の集約（純粋関数）**: `statusCheckRollup` の各要素は、`CheckRun`（`status` と `conclusion`）または `StatusContext`（`state`）。次の順に判定する。
  1. 1 つでも失敗（`conclusion` が `FAILURE` / `TIMED_OUT` / `CANCELLED` / `ACTION_REQUIRED` / `STARTUP_FAILURE`、または `state` が `FAILURE` / `ERROR`）があれば `Failure`。
  2. 1 つでも未完了（`status` が `COMPLETED` 以外、または `state` が `PENDING` / `EXPECTED`）があれば `Pending`。
  3. 残りがすべて `SUCCESS` / `NEUTRAL` / `SKIPPED`（`state` は `SUCCESS`）なら `Success`。
  4. 要素が 0 件なら `None`。上記に当てはまらない未知の値は `Pending` として扱う。
* **CI のページの選択（純粋関数）**: 集約と同じ要素から、失敗した最初のチェック → 未完了の最初のチェック、の順に URL（`CheckRun` は `detailsUrl`、`StatusContext` は `targetUrl`）を選ぶ。選んだ URL が `https://github.com/` で始まらない・空のとき、およびすべて成功のときは `<PR の url>/checks` にする。`ci_state == None` なら `None`。`gh pr list` の `--json` には `statusCheckRollup` をそのまま使う（`detailsUrl` / `targetUrl` を含む）。
* **URL の検証（純粋関数）**: 開いてよいのは、`https://github.com/` で始まり、長さ 2048 以下で、ASCII の英数字と `-._~/?#&=%:+@!$,;` だけからなる URL。それ以外は `InvalidInput`。
* **手元の worktree との突き合わせ（純粋関数）**: 同じプロジェクトの `WorktreeInfo` 一覧と照らす。
  1. ブランチ名が `pr/<番号>` の worktree があれば、それを対応先とし `is_imported = true`。
  2. なければ、フォークでない PR（`is_cross_repository == false`）に限り、ブランチ名が `head_ref` と一致する worktree を対応先とする（`is_imported = false`）。フォークの PR はブランチ名が偶然一致しても対応させない。
  3. どちらもなければ `local_worktree_id = None`。
* **取り込み先のパス（純粋関数）**: `RepoContext` から決める。`.bare` 構成は `<root_dir>/pr-<番号>`、通常のリポジトリは `<root_dir の親>/<root_dir の末尾名>.pr-<番号>`。区切りは `/`。root_dir に親がない場合は `AppError::InvalidInput`。
* **`GithubService`**:
  * `list_pull_requests(project) -> Result<PullRequestListResponse, AppError>`: `gh` を実行する worktree（`is_main` を優先し、なければ一覧の先頭）を選ぶ。なければ `NoWorktree`。`GhPort` の結果が `GhNotFound` / `NotAuthenticated` / `NotGithubRepo` ならそれを `status` に入れて空の一覧を返す。成功したら解析・集約・突き合わせをして返す。
  * `checkout_pull_request(project, number) -> Result<PullRequestCheckoutResult, AppError>`: `number` は `1..=u32::MAX` 以外を `InvalidInput`。`gh pr view <番号>` 相当の PR 1 件を取得して突き合わせる（開いていない PR は `InvalidInput`）。対応する worktree があれば `created = false` で返す。なければ取り込み先のパスを決め、そのパスにすでに何かあれば（`GhPort` 側で存在確認）`InvalidInput` で止める。`GhPort::checkout_into_worktree` を呼んで作り、`RepoService` で worktree 一覧を取り直して、そのパスの worktree の ID を `created = true` で返す。
  * `update_pull_request_worktree(project, worktree) -> Result<(), AppError>`: worktree のブランチが `pr/<番号>` でなければ `InvalidInput`（nod が取り込んだもの以外は触らない）。`dirty_count > 0` なら `InvalidInput("uncommitted changes")`。`GhPort::update_worktree` を呼ぶ。fast-forward できない場合は Infra が `GitCommandFailed` を返し、worktree は変わらない。
* **`GhPort`（同期トレイト、`Send + Sync`）**:
  * `list_open_prs(cwd: &str) -> Result<GhOutcome<String>, AppError>`（成功時は `gh pr list` の stdout）
  * `view_pr(cwd: &str, number: u64) -> Result<GhOutcome<String>, AppError>`（`gh pr view <番号> --json <上と同じフィールド>,state`）
  * `path_exists(path: &str) -> Result<bool, AppError>`
  * `checkout_into_worktree(cwd: &str, number: u64, branch: &str, path: &str) -> Result<(), AppError>`
  * `update_worktree(worktree_path: &str, number: u64, branch: &str) -> Result<(), AppError>`
  * `GhOutcome<T>` は `Ok(T)` / `GhNotFound` / `NotAuthenticated` / `NotGithubRepo`。
* **`BrowserPort`（同期トレイト）**: `open(url: &str) -> Result<(), AppError>`。`GithubService::open_github_url(url)` は URL を検証してから呼ぶ。

### 3.2 Infra（`src-tauri/src/infra/gh_runner.rs`）

* `GhRunner` が `GhPort` を実装する。実行するプログラムは `GhRunner::new(program)` で注入できるようにする（既定は `PATH` 上の `gh`。Windows は `gh.exe` のみを探し、`.cmd` / `.bat` は使わない）。シェルを通さず `std::process::Command` に引数を配列で渡す。
* **環境変数**: `GH_PROMPT_DISABLED=1`・`GH_NO_UPDATE_NOTIFIER=1`・`GH_SPINNER_DISABLED=1`・`NO_COLOR=1`・`GIT_TERMINAL_PROMPT=0` を付ける。継承した `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` / `GIT_PREFIX` は外す。トークン類（`GH_TOKEN` / `GITHUB_TOKEN`）は nod が足しも消しもしない（ユーザーの環境のまま）。
* **フックの無効化**: `gh pr checkout` は内部で `git` を実行し、PR の中身を作業ツリーへ書き出す。PR 側が `core.hooksPath` で追跡対象のフォルダ（例: `.husky`）を指していると、checkout でその PR のスクリプトが動きうる。これを防ぐため、`gh` の子の `git` にも効く `GIT_CONFIG_COUNT=2`・`GIT_CONFIG_KEY_0=core.hooksPath`・`GIT_CONFIG_VALUE_0=<空の一時ディレクトリ>`・`GIT_CONFIG_KEY_1=core.fsmonitor`・`GIT_CONFIG_VALUE_1=false` を付ける。この環境変数の組み立ては純粋関数にして単体テストする。空の一時ディレクトリは `gh` の呼び出しごとに作り、子プロセスの終了（タイムアウトで `kill` + `wait` した場合を含む）の後に消す。
* **結果の分類**: 起動できない（`NotFound`）→ `GhNotFound`。終了コード 4（`gh` の認証エラー）→ `NotAuthenticated`。`gh` がリポジトリを決められない・GitHub のリモートがない → `NotGithubRepo`（`gh` の英語のエラー文 `none of the git remotes configured for this repository point to a known GitHub host` 等で判定する。`gh` のメッセージは翻訳されない）。それ以外の非ゼロ終了は `GitCommandFailed`。エラーメッセージには `gh` のサブコマンド名と終了コードだけを載せ、stderr（内部パスやトークンを含みうる）は載せない。ただし `checkout` / `update` の失敗では、fast-forward できない・ブランチの衝突など対処に必要な理由を、パスを含まない短い分類（`not_fast_forward` / `branch_exists` / `unknown_flag` / `other`）として載せる。`unknown_flag` は `gh` が古く `--worktree` を知らない場合で、UI は「gh を更新してください」と表示する。
* **取り込み**: `cwd` で `gh pr checkout <番号> --branch pr/<番号> --worktree <パス>` を実行する。実行の前に、`<パス>` の有無と `refs/heads/pr/<番号>` の有無（`git rev-parse --verify --quiet refs/heads/pr/<番号>`）を記録する。失敗したときは、`<パス>` がこの呼び出しで新しく作られていたら `git worktree remove --force <パス>` で片付け、`pr/<番号>` ブランチがこの呼び出しで新しく作られていたら `git branch -D pr/<番号>` で消してからエラーを返す（作ったばかりでユーザーの変更はない。残すと次の取り込みが `branch_exists` で失敗し続ける）。前から存在したパス・ブランチは消さない。片付けの `git` にも下のフックの無効化の環境変数を付ける。
* **前から残っている `pr/<番号>` ブランチ**: ユーザーが worktree だけを消して（`git worktree remove`）ブランチを残した場合は、worktree との突き合わせに当たらないので取り込みに進む。このとき `gh` が失敗したら分類 `branch_exists` とし、UI は「Branch pr/<番号> already exists. Delete it with `git branch -D pr/<番号>` and try again.」と表示する（nod は前から存在したブランチを消さない）。
* **更新**: `worktree_path` で `gh pr checkout <番号> --branch pr/<番号>` を `--force` なしで実行する（既存ブランチは fast-forward のみ）。
* **タイムアウト**: `pr list` / `pr view` は 20 秒、`pr checkout` は 120 秒。超えたら子プロセスを `kill` + `wait` して `AppError::Timeout`。テストでは注入したプログラムと短い値で確かめる。
* **ブラウザの起動（`src-tauri/src/infra/browser_opener.rs`）**: `BrowserPort` を実装する。新しいクレートは足さず、Windows は `rundll32.exe url.dll,FileProtocolHandler <url>`、macOS は `/usr/bin/open <url>`、Linux は `xdg-open <url>` を、シェルを通さず引数の配列で起動して待たない（起動に失敗したら `ExternalEditorFailed` ではなく `Io`）。IPC の呼び出しは待たずに返すが、子プロセスは別スレッドで `wait` して回収する（macOS・Linux でゾンビを残さないため）。URL は Core で検証済みのものだけを受け取るが、Infra でも `https://github.com/` で始まることを確かめる（多重防御）。テストでは起動するプログラムを注入して、渡した引数を確かめる。

### 3.3 Presentation（IPC）

* `list_pull_requests(project_id: String) -> Result<PullRequestListResponse, AppError>`
* `checkout_pull_request(project_id: String, number: u64) -> Result<PullRequestCheckoutResult, AppError>`
* `update_pull_request_worktree(worktree_id: String) -> Result<(), AppError>`
* `open_github_url(url: String) -> Result<(), AppError>`（Core で検証し、`https://github.com/` 以外は `InvalidInput`）
* いずれも `spawn_blocking` で実行する。未登録の `project_id` / `worktree_id` は `NotFound`。WebView からパス文字列は受け取らない（取り込み先は Core が決める）。登録コマンドは計 24 個になる。

### 3.4 UI（`ui/`）

* **取得のタイミング**: `github.enabled == true` のときだけ、起動時（各プロジェクト 1 回）・パネルを開いたとき・パネルの Refresh・Worktrees 一覧の Refresh・プロジェクト切替時・取り込み/更新の後・連携をオンにしたときに `list_pull_requests` を呼ぶ。同じプロジェクトの取得が実行中なら重ねて呼ばない。
* **外枠のアイコン**: `github.enabled == true` の間は常に出す。選択中のプロジェクトの最後の `status` が `ok` 以外ならアイコンを薄くし、ツールチップに状態ごとの理由を出す（押せばパネルが開き、案内が読める）。`false` のときはアイコン・パネル・バッジ・Update アイコンを出さない。
* **Pull Requests パネル**（`pull_requests`）: 上部にプロジェクト名と Refresh アイコン。各行は `#番号 タイトル`、2 行目に作成者・`Draft`・レビュー状態アイコン（Approved / Changes requested / Review required）・CI アイコン（成功 / 失敗 / 実行中）・手元に worktree があれば「Local」。`status != ok` のときは一覧の代わりに状態ごとの案内（`GhNotFound`: GitHub CLI をインストールする、`NotAuthenticated`: `gh auth login` を実行する、`NotGithubRepo`: GitHub のリモートがない、`NoWorktree`: worktree がない）を出す。
* **行の選択**: `local_worktree_id` があればその worktree を選ぶ。なければ確認なしで `checkout_pull_request` を呼び、実行中は行に進行表示を出して二重実行を防ぎ、終わったら Worktrees 一覧を取り直してその worktree を選ぶ。どちらの場合も、`base_commit_sha` があればスコープを範囲（`base_commit_sha..head_sha`）にして PR 全体の差分を出す。`base_commit_sha` は既存の `WorktreeInfo` のもの（手元の `origin/<既定のブランチ>` との merge-base）をそのまま使い、PR の `base_ref` での計算や `fetch` はしない（PR の向き先が既定のブランチでない・手元のリモート追跡ブランチが古い場合は、GitHub の差分と一致しないことがある。README に書く）。`base_commit_sha` が空なら今のスコープのままにする。失敗はパネル内にメッセージで出す（`branch_exists` は §3.2 の案内、`unknown_flag` は「gh を更新してください」）。
* **リンク**: PR の行と Worktrees のバッジの `#番号` を押すと `open_github_url(url)`、CI のアイコンを押すと `open_github_url(ci_url)` を呼ぶ（`ci_url` がなければ押せない）。行の選択（worktree の選択・取り込み）とはクリック範囲を分け、ツールチップに「Open on GitHub」「Open CI」を出す。
* **Update**: `is_imported` の行と、Worktrees 一覧の `pr/<番号>` の worktree の行に Update アイコンを出す。押すと `update_pull_request_worktree` を呼び、成功したら差分と一覧を取り直す。
* **Worktrees 一覧のバッジ**: 最後に取得した PR 一覧から `local_worktree_id` で引いて、`#番号`・レビュー状態・CI のアイコンを出す。ツールチップに PR のタイトルと状態の文言。プロジェクトごとに最後の一覧を保持し、Worktrees 一覧の表示のたびに `gh` は呼ばない（上記の取得のタイミングでだけ新しくなる）。
* すべて DOM API で組み立て、`innerHTML` 等は使わない。アイコンには `aria-label` / `title` を付ける。

### 3.5 `settings.json`

* `layout.panels.pull_requests` を足す。既定値は `(Left, 1, false)`（Projects と同じ場所に置き、外枠のアイコンで切り替える）。既存の `settings.json` にない場合は既定値で補う（既存の欠損補完の仕組み）。
* 同じ `(position, slot)` で複数が `visible == true` のときの優先順は `projects` → `diff_files` → `project_files` → `terminal` → `pull_requests`（仕様 009 で `project_files` は `worktree_files` に改名され、最後に `project_tree` が加わる）。
* Settings 画面の配置の選択肢に Pull Requests を加える。
* トップレベルに `github: { enabled: bool }` を足す（既定 `true`、欠けていれば既定値で補う）。Settings 画面に「GitHub integration（gh CLI）」のチェックボックスを置き、保存と同時に反映する（オフにしたら表示を消し、オンにしたら取得する）。オン/オフは UI の表示と `gh` を呼ぶかどうかだけを決め、IPC 側では見ない。

---

## 4. セキュリティ・互換性

* WebView の CSP・Capabilities は変えない。外部と通信するのは Rust 側から起動する `gh` だけ。
* nod が Git に書き込むのは、取り込み（`gh pr checkout --worktree`、失敗時の片付けの `git worktree remove --force`）と更新（fast-forward）だけ。いずれも `pr/<番号>` のブランチと nod が決めたパスに限り、既存の worktree・他のブランチ・未コミットの変更には触れない。読み取り系の Git コマンドの方針（`GIT_OPTIONAL_LOCKS=0` 等）は変えない。
* PR の中身（フォークを含む）は信頼しない。checkout の間はフック・fsmonitor を無効にし、nod は取り込んだファイルを実行しない（ユーザーがターミナルで実行するのは今までどおりユーザーの判断）。
* `gh` の stderr・トークンを IPC のエラーやログに載せない。
* **nod の操作は画面からだけ**: 取り込み・Update・ブラウザで開く操作は、nod のウィンドウのボタンからだけ行える。`nod` の CLI でできるのはリポジトリを開くこと（仕様 006 のウィンドウの選択を含む）と `--help` / `--version` だけで、操作用のサブコマンド・ローカルの HTTP サーバー・URL スキーム（ディープリンク）は作らない（仕様 006 のシングルインスタンスの仕組みが受け取るのも「パスを開く」要求だけ）。Tauri の IPC は nod 自身の WebView からしか呼べないので、AI エージェント（nod の統合ターミナルで動くものを含む）が nod 経由でこれらの操作をすることはできない。エージェントが自分で `gh` / `git` を実行するかどうかは、そのエージェントの権限設定（push の禁止など）で決まり、nod はそれを広げない。
* ブラウザで開けるのは Core と Infra の両方で確かめた `https://github.com/` の URL だけ。WebView から任意の URL・コマンドを開く経路は作らず、Tauri の opener / shell プラグインと権限も足さない。
* 既存の `projects.json` / `viewed` の形式は変えない。`settings.json` は欠けた `pull_requests` を既定値で補うので、古いファイルもそのまま読める。

---

## 5. 受け入れ基準チェックリスト

### Core
- [ ] `[自動テスト]` `gh pr list` の JSON の解析（欠けたフィールド・未知のフィールド・`reviewDecision` の空文字と `null`・更新日時順の並べ替え）が単体テストで検証されている。
- [ ] `[自動テスト]` CI の結果の集約（失敗が 1 つ・実行中が 1 つ・すべて成功／NEUTRAL／SKIPPED・`StatusContext` の `ERROR` / `PENDING`・0 件・未知の値）が単体テストで検証されている。
- [ ] `[自動テスト]` CI のページの選択（失敗したチェック優先・実行中・すべて成功で Checks タブ・github.com 以外の URL や空の URL で Checks タブ・0 件で `None`）と URL の検証（`http://`・別ホスト・`https://github.com.evil.example/`・空白や引用符や制御文字・長すぎる URL を拒否）が単体テストで検証されている。
- [ ] `[自動テスト]` 手元の worktree との突き合わせ（`pr/<番号>` 優先・フォークでない PR の `head_ref` 一致・フォークの PR は `head_ref` が一致しても対応させない・対応なし）が単体テストで検証されている。
- [ ] `[自動テスト]` 取り込み先のパス（`.bare` 構成・通常のリポジトリ・親のない root）が単体テストで検証されている。
- [ ] `[自動テスト]` 偽の `GhPort` を使い、`list_pull_requests` の各 `status`（`ok` / `gh_not_found` / `not_authenticated` / `not_github_repo` / `no_worktree`）、`checkout_pull_request`（既存の worktree を選ぶ・新しく取り込む・パスがすでにある・閉じた PR・範囲外の番号）、`update_pull_request_worktree`（`pr/<番号>` 以外を拒否・未コミットの変更があると拒否・成功）が検証されている。

### Infra
- [ ] `[自動テスト]` `gh` の環境変数（プロンプト無効・フック無効の `GIT_CONFIG_*`・継承した `GIT_DIR` 等の除去）の組み立てが単体テストで検証されている。
- [ ] `[自動テスト]` 注入したプログラムで、起動できない場合の `GhNotFound`、終了コード 4 の `NotAuthenticated`、GitHub のリモートがない場合の `NotGithubRepo`、その他の失敗の `GitCommandFailed`（stderr を含まない）、タイムアウト時の `Timeout` と子プロセスの回収が検証されている。
- [ ] `[自動テスト]` 注入したプログラムでブラウザの起動引数（OS ごとのコマンドと URL が 1 つの引数で渡ること。`&` などを含む URL も 1 つの引数のまま）と、`https://github.com/` 以外を Infra でも拒否することが検証されている。
- [ ] `[自動テスト]` 取り込みに失敗したとき、この呼び出しで作られたパスと `pr/<番号>` ブランチだけが片付けられ、前から存在したパス・ブランチは残ることが検証されている（注入した偽の `gh` と、テスト用に隔離した Git 環境の一時リポジトリで確かめる）。

### Presentation・設定
- [ ] `[自動テスト]` `settings.json` の `pull_requests` の既定値・欠損補完・優先順の正規化と、`github.enabled` の既定値（`true`）・欠損補完が単体テストで検証されている。
- [ ] `[自動テスト]` `architecture.rs`（IPC 24 個の登録・`ui/app.js` の `invoke` 名・生 HTML シンク禁止・CSP と Capabilities が変わっていないこと）と `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` が通る。

### 手動確認
- [ ] `[手動確認]` `gh auth login` 済みの環境で、Pull Requests パネルに開いている PR が出て、レビュー状態・CI のアイコンが GitHub の表示と一致する。Worktrees 一覧の対応する行にバッジが出る。
- [ ] `[手動確認]` 手元に worktree がある PR を選ぶとその worktree が選ばれ、ない PR を選ぶと既存の worktree の隣（`.bare` は `<root>/pr-<番号>`、通常は `<親>/<名前>.pr-<番号>`）に作られて選ばれ、PR 全体の差分が出る。フォークからの PR も取り込める。
- [ ] `[手動確認]` 取り込んだ PR に push したあと Update で最新になる。未コミットの変更がある場合と force push された場合は、何も変わらずに理由が表示される。
- [ ] `[手動確認]` `gh` を `PATH` から外した場合・`gh auth logout` の後・GitHub のリモートがないリポジトリで、外枠のアイコンが薄くなってツールチップに理由が出て、パネルに案内が出て、他の機能は今までどおり動く。
- [ ] `[手動確認]` Settings で GitHub 連携をオフにするとアイコン・パネル・バッジが消え、`gh` が呼ばれない（再起動後も維持）。オンに戻すと取得されて表示が戻る。
- [ ] `[手動確認]` PR 番号から PR のページ、CI のアイコンから失敗した（または実行中の）チェックのページが既定のブラウザで開く（Windows・macOS・Linux）。番号やアイコンを押しても worktree の選択・取り込みは起きない。
- [ ] `[手動確認]` GitHub 上で CI が終わったあと、Worktrees 一覧の Refresh かパネルの Refresh を押すとバッジが新しくなる。
- [ ] `[手動確認]` `core.hooksPath` に `post-checkout` フックを置いた PR を取り込んでも、フックが実行されない。
