# 02_data_modeling — nod

> 記入ガイド: 常に最新のデータ設計・ドメイン用語・永続化仕様を保つ正本。開発中に判明したドメインルールや制約もここへ追記して育てる。

## 1. ドメイン用語・ビジネスルール

| 用語 | 意味・制約 |
| :---- | :---- |
| **RepoContext** | 起動対象リポジトリのルート情報。`.bare` リポジトリ（親ディレクトリ配下に `.bare` と複数 worktree がある構成）と通常リポジトリ（`.git` ディレクトリ構成）の両方を統一的に扱う。 |
| **Worktree** | Git の作業ツリー単位。Infra で正規化した絶対パス（Windows では `dunce::canonicalize` 等で `\\?\` プレフィックスを除去し、区切り文字を `/` に統一、ドライブ文字を大文字に揃えた形式）のみを入力として算出した SHA-256 先頭 16 桁 hex を安定した `worktree_id` として使用する。 |
| **DiffScopeType** | 差分表示のスコープ。`uncommitted`（作業ツリーの Staged + Unstaged + Untracked 統合）、`commit`（特定 1 コミット `sha^..sha`、ルートコミット時は空ツリー比較）、`range`（範囲指定 `from_sha..to_sha`）の 3 種。 |
| **content_hash** | 差分対象ファイルの状態を一意に識別する SHA-256 hex 文字列（64 桁小文字）。変更後ファイルが存在する場合はその内容バイト列、削除ファイルの場合は unified diff テキストから算出する。変更後内容の取得元はスコープで固定する：`uncommitted` は作業ツリー上のバイト列（シンボリックリンクはリンク先をたどらず `read_link` のリンク先パス文字列バイト列）、`commit` / `range` は `git show <to_sha>:<path>` の blob 生バイト列（Git の symlink blob はリンク先パス文字列なので同一仕様になる）。 |
| **viewed / Stale Reset** | ファイル単位のレビュー確認済みフラグ。永続化レコードの `content_hash` が現在の `content_hash` と完全一致する場合のみ `viewed = true` とみなす。再編集によりハッシュが変化した場合は自動的に `false` へ戻る（Stale Reset）。 |
| **Viewed GC** | 最終更新（`updated_at_unix`、ユーザーが `set_file_viewed(..., true)` でマークした時刻のみ更新し、参照時のハッシュ一致では延長しない）から 7 日（604,800 秒）以上経過（`now_unix - updated_at_unix >= 604_800`）した `viewed` エントリは、次回保存時に自動削除する。現在時刻の取得は `Clock` トレイト経由とし、テストでは偽時計で決定論的に検証する。 |
| **Pull Request（PR）連携** | ログイン済みの `gh` CLI で取得した、プロジェクトの開いている PR（最大 100 件）。PR と手元の worktree は、ブランチ名 `pr/<番号>`（nod が取り込んだもの、`is_imported = true`）を優先し、なければフォークでない PR に限り `headRefName` とブランチ名の一致で対応させる。取り込み先は `.bare` 構成で `<root_dir>/pr-<番号>`、通常のリポジトリで `<root_dir の親>/<root_dir の末尾名>.pr-<番号>`。 |
| **ExternalEditor** | 外部エディタ起動で許可する識別子（`code`, `cursor`, `zed` の 3 種のみの明示的許可リスト）。任意パス・任意シェル文字列は拒否する。起動対象には `path_guard` で検証済みの絶対パスのみを渡す。 |

## 2. エンティティ・永続化設計

### 2.1 コアドメインモデル（`crates/nod-core`）

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceContext {
    pub projects: Vec<ProjectContext>,
    pub active_project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContext {
    pub id: String,              // 正規化 root_dir から生成する SHA-256 短縮 ID (16桁hex)
    pub name: String,            // root_dir の末尾ディレクトリ名
    pub repo: RepoContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoContext {
    pub root_dir: String,        // .bare の親ディレクトリまたは通常リポジトリルート
    pub bare_dir: String,        // .bare 実体パス（通常リポジトリ時は .git パス）
    pub is_bare: bool,
    pub default_branch: String,  // 例: "main", "master"
    pub worktrees: Vec<WorktreeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub id: String,              // 正規化パスから生成する SHA-256 短縮 ID (16桁hex)
    #[serde(default)]
    pub project_id: String,      // 所属プロジェクト ID (16桁hex)
    #[serde(default)]
    pub project_name: String,    // 所属プロジェクト表示名
    pub name: String,            // ディレクトリ名またはブランチ短縮名
    pub path: String,            // 正規化済み絶対パス
    pub branch: String,          // 例: "feat/auth" (detached時は "HEAD@<short_sha>")
    pub head_sha: String,        // 現在の HEAD コミットハッシュ (40桁、未コミット時は空文字)
    pub base_commit_sha: String, // default_branch との merge-base ハッシュ（未解決時は空文字）
    pub is_main: bool,
    pub is_locked: bool,
    #[serde(default)]
    pub is_detached: bool,       // detached HEAD のとき true
    #[serde(default)]
    pub has_upstream: bool,      // 追跡先があり [gone] でないとき true
    #[serde(default)]
    pub ahead_count: usize,      // 追跡先より先行しているコミット数
    #[serde(default)]
    pub behind_count: usize,     // 追跡先より遅れているコミット数
    pub dirty_count: usize,      // 未コミット変更ファイル数（Staged+Unstaged+Untracked）
    pub viewed_count: usize,     // Uncommitted スコープでの viewed 済みファイル数
    pub updated_at: String,      // RFC3339 (UTC)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffScopeType {
    Uncommitted,
    Commit,
    Range,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub author: String,
    pub authored_at: String,     // RFC3339
    pub is_merge: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileStatus {
    M, // Modified
    A, // Added
    D, // Deleted
    R, // Renamed
    C, // Copied
    T, // TypeChange
    U, // Unmerged (conflict)
    #[serde(rename = "?")]
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFileSummary {
    pub path: String,            // worktree ルートからの相対パス（常に '/' 区切り）
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
    pub content_hash: String,
    pub viewed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffDetail {
    pub worktree_id: String,
    pub scope: DiffScopeType,
    pub target_ref: String,      // uncommitted 時は "WORKTREE"、commit 時は解決済み 40 桁 SHA、range 時は "<from_sha>..<to_sha>"
    pub base_commit_sha: Option<String>,   // 変更前のコミット。空ツリーとの比較では None
    pub target_commit_sha: Option<String>, // 変更後のコミット。作業ツリーとの比較では None
    pub summary: DiffFileSummary,
    pub unified_diff: String,
    pub old_content: Option<String>, // Split ビュー・ハイライト用（上限 1MB）
    pub new_content: Option<String>, // Split ビュー・ハイライト用（上限 1MB）
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    pub name: String,
    pub path: String,            // worktree ルートからの相対パス（'/' 区切り）
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub is_ignored: bool,        // .gitignore に該当する場合 true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContentResponse {
    pub worktree_id: String,
    pub path: String,
    pub size_bytes: u64,
    pub is_binary: bool,
    pub truncated: bool,         // テキスト 2MB / 画像 5MB 超過時は true
    pub language: String,        // 拡張子から推定したハイライト言語 ID
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_data_url: Option<String>, // jpg/png/gif/webp かつ 5MB 以内・マジックバイト一致時に data:<mime>;base64,...
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    pub line: usize,             // 1-based 行番号
    pub sha: String,             // 40桁小文字 hex（未コミット行は 40 桁 '0'）
    pub short_sha: String,       // 先頭 7 桁（未コミット時は "uncomm."）
    pub author: String,
    pub authored_at: String,     // RFC3339 (UTC)
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    File,
    Grep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub worktree_id: String,     // 対象 worktree_id、"project:<project_id>"、または "all"（全プロジェクト横断）
    pub pattern: String,
    pub mode: SearchMode,        // "file" or "grep"
    pub case_sensitive: bool,
    pub regex: bool,
    pub max_results: usize,      // デフォルト 200、上限 1000
    #[serde(default)]
    pub extensions: Vec<String>, // 絞り込み拡張子（空なら全拡張子対象）
    #[serde(default = "default_true")]
    pub include_tests: bool,     // false のとき言語別テストファイルを除外
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub project_name: String,
    pub worktree_id: String,
    pub worktree_name: String,
    pub path: String,
    pub line: Option<usize>,     // mode == Grep の場合 1-based 行番号
    pub column: Option<usize>,   // mode == Grep の場合 1-based 列番号
    pub line_text: Option<String>, // mode == Grep の場合（最大 512 文字に UTF-8 境界で切り詰め）
    pub match_ranges: Vec<[usize; 2]>, // パスまたは抜粋内の UTF-16 オフセット [開始, 終了)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub version: u32,            // 1
    pub github: GithubSettings,  // { enabled: bool, poll_interval_minutes: u32, project_poll_intervals: BTreeMap<String, u32> }。既定 enabled = true、poll_interval_minutes = 3（0..=60、0 で無効）、project_poll_intervals = {}（root_dir と同規則で \\?\ 除去・'/' 統一・ドライブ文字大文字化した正規化キーごとの 0..=60 上書き）。欠損や型不正・負数時は設定を初期化せず既定値補完・クランプで安全復旧
    pub shortcuts: ShortcutSettings, // { back, forward, send_to_terminal }。既定 Alt+ArrowLeft / Alt+ArrowRight / Mod+Shift+KeyL。修飾キー(Ctrl/Alt/Shift/Meta/Mod)+KeyboardEvent.code、64 文字以下。違反は既定値
    pub terminal: TerminalSettings, // { send_template: String, auto_resume_ai: bool }。send_template の既定は "{path}:{lines}{at} "（{path} なし・200 文字超・制御文字を含むときは既定値に戻す）。auto_resume_ai の既定は false
    pub layout: LayoutSettings,  // viewer_visible(bool, 既定 true), remember_layout(bool, 既定 true), project_bar(top/bottom/left/right/hidden, 28..=320), docks(left/right 120..=10000, top/bottom 80..=10000), panels(projects/diff_files/worktree_files/terminal/pull_requests/project_tree/debug_console/panel_manager 各々の position/slot(left/right 1..=4, top/bottom 1..=2)/visible。worktree_files は旧名 project_files を読み替える。pull_requests の既定は (left, 1, false)、project_tree の既定は (left, 2, false)、debug_console の既定は (bottom, 2, false)、panel_manager の既定は (right, 1, false)、同じ場所で複数が visible のときはこの順で先のものを残す)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalEditor {
    Code,
    Cursor,
    Zed,
}
```

#### Git 状態コードと `FileStatus` の対応・エッジケース

| Git 出力コード（`status --porcelain=v1 -z --untracked-files=all` / `diff --name-status -z`） | `FileStatus` | 備考 |
| :---- | :---- | :---- |
| `M` | `M` | Modified |
| `A` | `A` | Added |
| `D` | `D` | Deleted |
| `R`（`R000`〜`R100`） | `R` | Renamed（`old_path` に元パスを格納） |
| `C`（`C000`〜`C100`） | `C` | Copied（`old_path` に元パスを格納） |
| `T` | `T` | TypeChange（ファイル種別変更） |
| `UU`, `AA`, `DD`, `AU`, `UA`, `DU`, `UD`, `U` | `U` | Unmerged（マージ・リベース競合中） |
| `??` | `Untracked`（`"?"`） | 未追跡ファイル |

* **`-z` 形式の Rename / Copy パースと未追跡ディレクトリ展開**:
  * `git status --porcelain=v1 -z --untracked-files=all` を常時使用し、未追跡ディレクトリ配下のファイルも個別に展開する（`dirty_count`・疑似 diff 生成の整合性確保）。大量の未追跡ファイルによる I/O 枯渇を防ぐため、Untracked の処理上限は `MAX_UNTRACKED_FILES = 1000` 件とする（超過分は安全に切り捨てる）。
  * `git status --porcelain=v1 -z --untracked-files=all` の `R` / `C` エントリは `XY path\0orig_path\0` の 2 フィールドで出力される（1 つ目が新パス、2 つ目が `old_path`）。
  * `git diff --name-status -z` の `R` / `C` エントリは `R100\0old_path\0new_path\0` の 3 フィールドで出力される。
* **`Uncommitted` 一覧の組み立て**: 追跡ファイルは `git diff HEAD --name-status -z`（Staged + Unstaged を 1 回で統合、同一パスは 1 件）、未追跡ファイルは `status` の `??` エントリから作り、パスで重複排除して 1 つの一覧にする。未解決の競合は `diff HEAD` が `M` 等を返す場合もあるため、`status` の競合エントリを優先して `U` とする。`commit` は第 1 親との比較（`<sha>^1..<sha>`、マージコミットも第 1 親）、`range` は 2 点比較（`git diff <from_sha> <to_sha>`）とする。
* **HEAD 未作成（空リポジトリ）の `Uncommitted` diff**: `HEAD` が解決できない場合は Git の空ツリーハッシュ（`4b825dc642cb6eb9a060e54bf8d69288fbee4904`）との比較＋Untracked 統合として扱う。
* **`.bare` エントリの除外**: `git worktree list --porcelain` に含まれる `bare` 属性エントリは `RepoContext.bare_dir` / `is_bare` の判定にのみ使用し、`RepoContext.worktrees` 一覧からは除外する。`prunable` 属性エントリ（ディレクトリが消えた worktree）も `status` が実行できないため一覧・`resolve_worktree` の対象から除外する。`HEAD` 行が全桁 `0`（コミット未作成）の場合は `head_sha = ""` とする。
* **`WorktreeInfo` の補足（Phase 1a 実装で確定）**:
  * `is_main` はデフォルトブランチ（`RepoContext.default_branch`）をチェックアウトしている worktree を `true` とする（`.bare` 構成には Git 上の main worktree が存在しないため、ブランチで判定する）。
  * `name` は正規化済みパスの末尾ディレクトリ名、detached 時の `branch` は `HEAD@<先頭7桁>`（コミット未作成なら `HEAD`）。
  * `git worktree list` が返す絶対パスは Core の純粋関数 `features::repo::model::normalize_abs_path`（`\\?\` 除去・`\`→`/`・ドライブ文字大文字・末尾 `/` 除去）で文字列正規化してから `worktree_id` を算出する。Infra も `dunce::canonicalize` 後に同じ関数を通して表記を揃える。
* **`git log` の出力契約**: `RepoGitPort::log` は `--no-color -z --format=%H%x00%h%x00%an%x00%at%x00%P%x00%s`（`features::repo::model::LOG_FORMAT`）で実行し、Core は 6 フィールド単位の NUL 区切りトークン列としてパースする（末尾 NUL の有無はどちらも許容）。`authored_at` は `%at`（UNIX 秒）から `shared::clock::unix_to_rfc3339` で生成し、`is_merge` は親が 2 つ以上のとき `true`。
* **`diff` / `search` / `editor` の補足（Phase 1b 実装で確定）**:
  * `DiffGitPort` は `status` / `rev_parse_commit(rev)`（`rev-parse --verify <rev>^{commit}`、未解決は `None`）/ `diff(DiffSpec)`（`from`・`to`（`None` = 作業ツリー）・出力種別 `NameStatus` / `Numstat` / `Patch`・`--` 以降の pathspec）/ `show(rev, path)`（不在は `None`）の 4 メソッド。`additions` / `deletions` と Git 側のバイナリ判定は `diff --numstat -z`（Rename は `a\td\t\0old\0new\0`、バイナリは `-\t-`）から得る。
  * `commit` の第 1 親は `rev_parse_commit("<sha>^1")` で解決し、`None`（ルートコミット）なら空ツリーと比較する。単一 ref 検証を通った ref が解決できない場合は `AppError::NotFound`、`rev-parse` 出力が 40 桁 hex でない場合は `AppError::GitCommandFailed`。
  * 変更後内容が取れない追跡ファイル（削除、または競合中で作業ツリーに無い `U` 等）の `content_hash` は単一ファイル patch（Rename / Copy は元パスと新パスの両 pathspec）のバイト列から算出する。`status` 取得後に消えた Untracked ファイルは一覧から除外する。
  * `DiffDetail.unified_diff` も `read_worktree_file` と同じ 2MB で UTF-8 境界切り詰めし、切り詰め時は `truncated = true`。`is_binary` の場合は `old_content` / `new_content` を返さない。
  * `viewed_count` は `get_repo_context()` でのみ集計する（`resolve_worktree` は全 IPC 呼び出しの前に走るため集計せず `0` を返す）。集計は `ViewedService::viewed_hashes` で記録のあるパスだけを対象にハッシュを計算し、記録が無い worktree では Git を呼ばない。
  * 検索の照合は Core が `regex` でコンパイルした `SearchRequest.matcher`（リテラル指定時はエスケープ、`case_sensitive = false` で大小文字無視）を `SearchPort` に渡して Infra と Core の解釈を一致させる。`file` モードは worktree 相対パスに照合する。
  * 外部エディタの起動先パス検証（絶対パス・`\\?\` なし・NUL と `cmd.exe` メタ文字の拒否）は OS を問わず Core の `EditorService` で行う（`EditorPort` をモックしても検証されるようにするため）。
* **`DiffScopeType` の置き場所**: 機能間依存が `diff` → `viewed` の一方向のため、`DiffScopeType` は `features/viewed/model.rs` に定義し `diff` から参照する。

### 2.2 将来 LSP 拡張予約型（MVP 外の将来拡張予約・実装なし）

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspLocation {
    pub worktree_id: String,
    pub path: String,
    pub line: u32,       // 0-based LSP 座標
    pub character: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerConfig {
    pub language_id: String, // 例: "go", "rust", "typescript"
    pub command: String,     // 例: "gopls", "rust-analyzer"
    pub args: Vec<String>,
}
```

### 2.3 `viewed` 永続化ファイル（ローカル JSON）

* **保存先パス**（`dirs` クレート相当で解決）:
  * macOS: `~/Library/Application Support/nod/state/<repo_root_sha256_16>.json`
  * Windows: `%APPDATA%\nod\state\<repo_root_sha256_16>.json`（仕様 008 以前は `%LOCALAPPDATA%\nod\state\`。起動時に移す）
  * Linux: `$XDG_DATA_HOME/nod/state/<repo_root_sha256_16>.json`（未設定時は `~/.local/share/nod/state/<repo_root_sha256_16>.json`）
* **書き込み方式**: 同一ディレクトリ内に一時ファイルを作成 → `sync_all()` → `rename()` によるアトミック書き込み（Windows の共有違反エラー時は短時間リトライ）。
* **破損・競合・削除ポリシー**:
  * JSON パース失敗または `version != 1` の場合は、破損ファイルを同一ディレクトリ内の `<file>.bak` へ退避（ベストエフォート）した上で空の状態から安全復旧する。
  * 同一プロセス内の並行 `set_file_viewed` は Core の `ViewedService` が `std::sync::Mutex` で「読み込み → 変更 → GC → 保存」を直列化し、更新消失を防ぐ（`ViewedStore` は load / save のみ）。
  * 複数インスタンスからの同時書き込みはアトミック書き込みによりファイル破損を防ぎ、最後の書き込みが勝つ（Last-Write-Wins）ことを許容する。
  * `set_file_viewed(..., viewed = false)` の場合は該当キーを `entries` マップから削除する（肥大化防止）。
* **JSON スキーマ**:

```json
{
  "version": 1,
  "repo_root": "/path/to/repo",
  "entries": {
    "<worktree_id>::<scope>::<target_ref>::<relative_path>": {
      "worktree_id": "a1b2c3d4e5f60708",
      "scope": "uncommitted",
      "target_ref": "WORKTREE",
      "path": "src/main.rs",
      "content_hash": "e3b0c44298fc1c149afbf4c8996fb924...",
      "viewed": true,
      "updated_at_unix": 1735689600
    }
  }
}
```

### 2.4 追加のローカル設定・プロジェクト永続化ファイル

* **登録済みプロジェクト一覧とウィンドウ**: `<data_dir>/nod/projects.json`（`version: 2`, `projects: [{ "root_dir": "<正規化パス>" }]`, `windows: [{ "projects": ["<root_dir>", ...], "active": "<root_dir>" }]`。アトミック書き込み・破損時 `.bak` 退避復旧）。`version: 1` は `projects` 全体を 1 つのウィンドウとして読む。`windows` は終了時に開いていたウィンドウで、最後以外のウィンドウを閉じたときはそのウィンドウを外す。詳細は `docs/specs/006_cli_windows_and_version.md` §3.6。
  * 新規登録は入力順を保って先頭に追加する。起動時は保存した `active` を選び、利用できない場合は開けた先頭のプロジェクトを選ぶ。終了時はその時点の選択を `active` に保存する。
  * 起動時に利用できない登録先は保存一覧に保持して、そのセッションのワークスペースから除外する。
* **本体設定**: `<config_dir>/nod/settings.jsonc`（`AppSettings`。コメントと末尾のカンマを書ける JSONC。未存在時は説明コメント付きのひな形で生成、欠損フィールドはデフォルト補完、数値は許可範囲へクランプ、構文エラー時は `settings.jsonc.bak-<時刻>` に退避して作り直す。Settings / Shortcuts 画面の保存は変わった値だけを書き換え、コメント・並び・未知の項目を残す）。
* **ショートカット**: `shortcuts.back`・`shortcuts.forward`・`shortcuts.send_to_terminal` の既定値は `Alt+ArrowLeft`・`Alt+ArrowRight`・`Mod+Shift+KeyL`。不正な値は項目単位で既定値に戻す。旧 WebView の履歴ショートカットでは、`Control` を `Ctrl` に変換してから移行する。
* **設定ファイルの互換性と復旧通知**: `settings.jsonc` の読み込み・編集と旧 `settings.json` の移行では UTF-8 の先頭 BOM を読み飛ばし、保存時は BOM なしで書く。構文エラーから復旧したときの通知は nod の読み書きを挟んでも維持し、ユーザーが編集した正常な設定ファイルを読み込んだときに消す。
* **片付けの保護ブランチ**: `worktree_cleanup.protected_branches`（文字列の配列、既定は空）。`*` だけを任意の文字列（`/` を含む）として扱うパターンで、既定ブランチ・`main`・`master`・`develop` は書かなくても常に保護する。空・256 バイト超・制御文字を含むものと重複は捨て、64 件までにする。Settings 画面からは保存しない。詳細は `docs/specs/012_worktree_cleanup.md` §3.5。
* **置き場所**: `<config_dir>` は `dirs::config_dir()`（Windows `%APPDATA%`、macOS `~/Library/Application Support`、Linux `$XDG_CONFIG_HOME` または `~/.config`）、`<data_dir>` は `dirs::data_dir()`（Windows `%APPDATA%`、macOS `~/Library/Application Support`、Linux `$XDG_DATA_HOME` または `~/.local/share`）。Windows のインストーラーが本体を入れる `%LOCALAPPDATA%\nod` とは分ける。古い場所（`dirs::data_local_dir()/nod`）からの移行は `docs/specs/008_settings_jsonc_and_data_location.md` §3.5。

### 2.5 Tauri IPC コマンド & イベント仕様

* `get_repo_context(project_id?: String) -> Result<RepoContext, AppError>`（既定はアクティブプロジェクトの `RepoContext` を返す。画面でプロジェクトを切り替えたときは、現在のウィンドウで開いている ID を指定して選択を更新する）
* `get_workspace_context() -> Result<WorkspaceContext, AppError>`（登録済み全プロジェクトと各 worktree の `dirty_count`・`viewed_count` を返す。WebView から任意パス文字列は受け取らない）
* `add_project_via_dialog() -> Result<Option<ProjectContext>, AppError>`（OS ネイティブフォルダ選択ダイアログ経由でプロジェクトを追加・永続化。キャンセル時は `None`）
* `remove_project(project_id: String) -> Result<(), AppError>`（登録済みプロジェクトを取り外して永続化）
* `list_worktree_commits(worktree_id: String) -> Result<Vec<CommitInfo>, AppError>`
* `push_worktree(worktree_id: String) -> Result<WorktreePushResult, AppError>`（仕様 017。`--force` なし・フック無効で対象 worktree のブランチを push。upstream 未設定時は `origin` または単一リモートへ `--set-upstream`）
* `list_worktree_diff(worktree_id: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>) -> Result<Vec<DiffFileSummary>, AppError>`
* `get_diff_file_detail(worktree_id: String, path: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>) -> Result<DiffDetail, AppError>`
* `get_file_blame(worktree_id: String, path: String, scope: DiffScopeType, target_ref: Option<String>) -> Result<Vec<BlameLine>, AppError>`（オンデマンド `git blame --porcelain`）
* `set_file_viewed(worktree_id: String, scope: DiffScopeType, target_ref: String, path: String, content_hash: String, viewed: bool) -> Result<(), AppError>`
* `list_worktree_tree(worktree_id: String, dir: Option<String>) -> Result<Vec<TreeEntry>, AppError>`
* `read_worktree_file(worktree_id: String, path: String) -> Result<FileContentResponse, AppError>`
* `search_worktrees(query: SearchQuery) -> Result<Vec<SearchMatch>, AppError>`
* `open_in_external_editor(worktree_id: String, path: Option<String>, editor: ExternalEditor) -> Result<(), AppError>`
* `get_app_settings() -> Result<SettingsResponse, AppError>`
* `save_app_settings(settings: Option<AppSettings>, changes: Option<SettingsChanges>) -> Result<SettingsResponse, AppError>`。`settings` または `changes` のどちらかを指定する。ダイアログ・パネルは変更対象の `layout`・`github`（`GithubChanges` による部分更新、プロジェクト別上書きの削除は `null`）・`shortcuts` を `changes` で渡し、Core が読み込みから保存までを直列化する。`SettingsResponse` は `AppSettings` の各フィールドと復旧時の `recovery_backup`（退避ファイル名）を持つ。
* `open_settings_in_editor(editor: ExternalEditor) -> Result<Option<String>, AppError>`（復旧時は退避ファイル名を返す）
* **GitHub PR / CI IPC**（すべて `spawn_blocking`。WebView からパス文字列は受け取らない）:
  * `list_pull_requests(project_id: String) -> Result<PullRequestListResponse, AppError>`（`gh` がない・未ログイン・GitHub のリポジトリでない・worktree がない場合はエラーにせず `status` で返す）
  * `checkout_pull_request(project_id: String, number: u64) -> Result<PullRequestCheckoutResult, AppError>`（対応する worktree があればそれを返し、なければ取り込む）
  * `update_pull_request_worktree(worktree_id: String) -> Result<(), AppError>`（`pr/<番号>` の worktree のみ。未コミットの変更があれば `InvalidInput`、fast-forward できなければ `GitCommandFailed`）
  * `get_ci_failure_log(project_id: String, run_id: u64) -> Result<CiFailureLogResult, AppError>`（仕様 016。`gh run view <run_id> --log-failed` の出力からエラー行と前後文脈のみを上限付きで抽出して返す）
  * `rerun_failed_ci(project_id: String, run_id: u64) -> Result<(), AppError>`（仕様 016。`gh run rerun <run_id> --failed` で失敗ジョブのみを再実行する）
* **片付け IPC**（仕様 012・018。すべて `spawn_blocking`。WebView からパス文字列は受け取らない）:
  * `list_cleanup_candidates(project_id: String, fetch: bool) -> Result<CleanupPlan, AppError>`（`fetch` が真なら先に `git fetch --all --prune`。fetch・`gh` の失敗はエラーにせず `CleanupPlan.fetch` / `github` で返す）
  * `inspect_worktree_usage(worktree_ids: Vec<String>) -> Result<Vec<WorktreeUsage>, AppError>`（仕様 018。1〜200 件の 16 桁 hex `worktree_id` に対し、稼働中 LSP サーバー名と自/他ウィンドウの PTY セッション数を返す）
  * `delete_cleanup_items(project_id: String, targets: Vec<CleanupTarget>) -> Result<CleanupResult, AppError>`（`targets` は 1〜200 件。対象 worktree の稼働中 LSP・PTY を終了してから Core が分類を取り直し、`Selectable` のものだけを消す。対象ごとの結果は `Deleted` / `Skipped` / `Failed` と分類済みの理由で返す）
  * `update_base_branches(project_id: String, targets: Vec<BaseBranchUpdateTarget>) -> Result<BaseBranchUpdateResult, AppError>`（`targets` は 1〜8 件。Core が遅れているベースブランチを取り直し、`Updatable` で先頭が一覧と同じものだけを fast-forward する）
  * 型と分類の規則は `docs/specs/012_worktree_cleanup.md` §3.1〜§3.2。
* **Project Files IPC**（仕様 009）:
  * `list_project_tree(project_id: String, dir: Option<String>) -> Result<Vec<ProjectTreeEntry>, AppError>`（`root_dir` からの相対パス。worktree のフォルダには `worktree: { worktree_id, branch }` を付ける。worktree の中のパスは `InvalidInput`、`.git` / `.bare` は出さない）
  * `read_project_file(project_id: String, path: String) -> Result<FileContentResponse, AppError>`（worktree の外のファイルを読み取り専用で読む。worktree の中のパスは `InvalidInput`。上限は `read_worktree_file` と同じ）
  * `open_github_url(url: String) -> Result<(), AppError>`（`https://github.com/` で始まり、2048 文字以下、ASCII の英数字と `-._~/?#&=%:+@!$,;` のみの URL だけを既定のブラウザで開く。それ以外は `InvalidInput`）
* **Repository Root IPC**（仕様 011。WebView からパスは受け取らない）:
  * `get_root_workspace_summary(project_id: String) -> Result<RootWorkspaceSummary, AppError>`（`root_dir` 直下の許可ファイルと `.reifu.jsonc` だけを見る。`RootWorkspaceSummary { root_dir, is_bare_parent, has_reifu_root, has_status_md, has_handoff_md, markdown_files }`）
  * `read_root_markdown_file(project_id: String, file_name: String) -> Result<FileContentResponse, AppError>`（`file_name` は `STATUS.md` / `HANDOFF.md` / `BASE.md` / `AGENTS.md` の完全一致のみ。それ以外は `InvalidInput`。読み取りは `read_project_file` と同じ `FileTreeRoot::Project` の経路・上限で、リンク・綴りの別名は `PathOutOfBounds`。`worktree_id` は空文字）
  * `open_repository_root(project_id: String, target: RootOpenTarget) -> Result<(), AppError>`（`{"editor": "code"|"cursor"|"zed"}` または `"file_manager"`）
* **PTY ターミナル IPC**:
  * `pty_spawn(target_kind: TerminalTargetKind, target_id: String, cols: u16, rows: u16) -> Result<String, AppError>`（`target_kind` は `worktree`（`target_id` = `worktree_id`）か `repository_root`（`target_id` = `project_id`、cwd は `root_dir`）。`session_id` 返却。同時セッション数上限 `MAX_PTY_SESSIONS = 16`）
  * `pty_write(session_id: String, data: Vec<u8>) -> Result<(), AppError>`
  * `pty_resize(session_id: String, cols: u16, rows: u16) -> Result<(), AppError>`
  * `pty_close(session_id: String, timeout_ms: Option<u64>) -> Result<(), AppError>`（終了要求を送り、猶予時間（既定 800ms、上限 1000ms）待ってから強制終了する）
  * `pty_spawn` に渡したセッション専用の Tauri Channel が `{type: "output", data: number[]}`（UTF-8 バイト列）または `{type: "exit"}`（最大 1 回）を配信する。チャンネルを起動前に登録するため、最初のプロンプトを受信できる。

* **PTY イベントの購読**: イベントはメイン WebView へ直接配信し、再送は行わない。購読前にシェルが出力したプロンプトなどは受信できない場合がある。

* **JS 側の引数キー**: Tauri v2 はコマンドのトップレベル引数名を camelCase で受け取る（`projectId`, `worktreeId`, `targetRef`, `baseRef`, `contentHash`, `sessionId`, `number`, `targetKind`, `targetId`, `timeoutMs`, `fileName`）。構造体引数の内部フィールド（`SearchQuery` の `worktree_id`, `case_sensitive`, `max_results`, `include_tests` や `AppSettings` の `project_bar`, `diff_files`, `worktree_files`, `project_tree` 等）および戻り値は serde 定義どおり snake_case とする。

#### スコープ別 `target_ref` / `base_ref` の受け渡しと正規化ルール

| `scope` | `list_worktree_diff` / `get_diff_file_detail` の引数 | 正規化後の `DiffDetail.target_ref` / `viewed` キー | `set_file_viewed` の `target_ref` 検証 |
| :---- | :---- | :---- | :---- |
| `uncommitted` | `target_ref` / `base_ref` 省略可（無視） | `"WORKTREE"` | `"WORKTREE"` 完全一致のみ許可 |
| `commit` | `target_ref` 必須（単一 ref 検証後 `rev-parse` で 40 桁 SHA に解決） | `"<40桁小文字hex>"` | 40 桁 hex SHA（小文字正規化）のみ許可 |
| `range` | `base_ref`（`from`）と `target_ref`（`to`）の双方必須（各々を単一 ref 検証後 `rev-parse` で 40 桁 SHA に解決） | `"<from_sha>..<to_sha>"` | `"<40桁hex>..<40桁hex>"`（小文字正規化）のみ許可 |

### 2.6 GitHub PR 連携のモデル（`features/github`）

```rust
pub enum GithubStatus { Ok, GhNotFound, NotAuthenticated, NotGithubRepo, NoWorktree } // snake_case
pub enum ReviewDecision { Approved, ChangesRequested, ReviewRequired, None }          // snake_case
pub enum CiState { Success, Failure, Pending, None }                                   // snake_case

pub struct FailedCiCheck {
    pub name: String,
    pub workflow_name: String,
    pub url: Option<String>,
    pub run_id: Option<u64>,
    pub job_id: Option<u64>,
}

pub struct CiFailureLogResult {
    pub run_id: u64,
    pub excerpt: String,                   // ANSI・タイムスタンプ除去済みエラー抜粋（最大 120 行 / 6KB）
    pub total_lines: usize,
    pub excerpt_lines: usize,
    pub truncated: bool,
}

pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    pub author: String,                    // login（取得できなければ空文字）
    pub url: String,
    pub ci_url: Option<String>,            // 失敗→実行中のチェックの github.com の URL、なければ <url>/checks。ci_state == none なら None
    #[serde(default)]
    pub failed_checks: Vec<FailedCiCheck>, // 失敗したチェック一覧（Actions の run_id / job_id を含む）
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub is_draft: bool,
    pub is_cross_repository: bool,         // フォークからの PR
    pub review_decision: ReviewDecision,
    pub ci_state: CiState,
    pub updated_at: String,                // RFC3339。一覧はこの新しい順
    pub local_worktree_id: Option<String>,
    pub is_imported: bool,                 // 対応する worktree が pr/<番号> か
}

pub struct PullRequestListResponse { pub project_id: String, pub status: GithubStatus, pub items: Vec<PullRequestSummary> }
pub struct PullRequestCheckoutResult { pub worktree_id: String, pub created: bool }
```

* **CI の結果の集約**: `statusCheckRollup` に失敗（`conclusion` が `FAILURE` / `TIMED_OUT` / `CANCELLED` / `ACTION_REQUIRED` / `STARTUP_FAILURE`、`state` が `FAILURE` / `ERROR`）が 1 つでもあれば `failure`、なければ未完了（`status` が `COMPLETED` 以外、`state` が `PENDING` / `EXPECTED`、未知の値）が 1 つでもあれば `pending`、残りがすべて成功・`NEUTRAL`・`SKIPPED` なら `success`、0 件なら `none`。
* **レビュー状態**: `reviewDecision` の `APPROVED` / `CHANGES_REQUESTED` / `REVIEW_REQUIRED` 以外（空文字・`null`）は `none`。
* 詳細は `docs/specs/005_github_pull_requests.md` を正とする。

## 3. バリデーション・セキュリティ制約

* **許可される入力形式**:
  * `path` / `dir`: worktree ルートからの相対パス（空文字または `/` 区切り）。`..` の判定はパス要素単位（`Component::ParentDir`）で行い、`foo..bar` のようなファイル名は誤拒否しない。バックスラッシュ `\` はクロスプラットフォームのトラバーサル回避防止のため拒否する。
  * 単一 Git ref（`list_worktree_diff` / `get_diff_file_detail` / `get_file_blame` の `target_ref`, `base_ref`）: `-` 始まり不可、`..`・空白・制御文字・NUL 文字を含まないこと。`commit` / `range` では `git rev-parse --verify <ref>^{commit}` で 40 桁 SHA に解決してから使用する（ただし `get_file_blame` の `range` スコープは `DiffDetail.target_ref` 由来の `<from>..<to>` 形式も受け付け、`split_once("..")` で `to` 側を抽出してから単一 ref 検証＋解決する）。
  * 相対パス構文検証（`shared/rel_path.rs`）は上記に加え、空要素（`a//b`・末尾 `/`）、`.` 要素、Windows で `.`/`..` に縮退するドット・空白のみの要素（`.. ` 等）、ドライブ指定（`C:x`）、NTFS 代替データストリーム別名（`.git::$INDEX_ALLOCATION`）も `AppError::PathOutOfBounds` で拒否する（`viewed` キーの表記ゆれ防止と Windows 別名対策）。
  * `set_file_viewed`: `worktree_id` が実在すること（不在は `AppError::NotFound`。実在確認は呼び出し側の `RepoService::resolve_worktree` が行い、`ViewedService` は 16 桁小文字 hex 形式のみ検証して不正は `AppError::InvalidInput`）。`path` が空文字（worktree ルート）の場合は `AppError::InvalidInput`。`path` は上記の相対パス規則（要素単位 `..`・絶対パス・`\`・NUL・`.git` / `.bare` 拒否）を満たすこと（違反は `AppError::PathOutOfBounds`。削除ファイルを扱うためファイル実在は要求しない）。`target_ref` は上表のスコープ別形式に一致すること。`content_hash` は 64 桁の小文字 hex 文字列であること（不一致は `AppError::InvalidInput`）。
  * `SearchQuery.pattern`: 空文字不可、最大 512 バイト。`max_results` は 0 指定時に 200、上限 1000 にクランプ。
  * `pty_spawn` / `pty_resize`: `cols` / `rows` は常に `1..=1000` の範囲にクランプする（`0` は `1`、`1001` 以上は `1000` に補正）。
* **拒否する入力**:
  * パストラバーサル（`Component::ParentDir` としての `..`、絶対パス、UNC パス、`\` 区切り、NUL 文字 `\0`、パス要素に `.git` または `.bare`（大小文字無視、および Windows の末尾ドット/空白トリム後の `.git.` / `.git ` / `.bare.` や 8.3 短縮名 `GIT~1` 等の別名を含む）を含むパス、シンボリックリンク解決後に `worktree.path` 外へ出るパス）→ `AppError::PathOutOfBounds`。
  * `-` で始まる Git ref 引数（例: `--exec=...`）や不正な `target_ref` / `content_hash` → `AppError::InvalidInput`。
  * 許可リスト外（`code` / `cursor` / `zed` 以外）の `editor` 指定 → デシリアライズまたは `AppError::InvalidInput` で拒否。
  * 存在しない `project_id`（`remove_project` / `search_worktrees` の `project:<id>`）・`worktree_id`、および `pty_write` / `pty_resize` における存在しないまたは終了済みの `session_id` → `AppError::NotFound`。
  * PTY 同時セッション数上限（`MAX_PTY_SESSIONS = 16`）超過時の `pty_spawn` → `AppError::Pty`。
* **シンボリックリンク・隠しファイル・`.gitignore` の扱い**:
  * **差分・ハッシュ対象（`list_worktree_diff` / `get_diff_file_detail`）**: Git と同じく `symlink_metadata` でリンクをたどらず、`read_link` で取得したリンク先パス文字列を内容として扱う。worktree 外を指す未追跡・追跡中 symlink があっても `list_worktree_diff` 全体は失敗させず、外部ファイルの中身も絶対に読まない。一方、`read_worktree_file` で worktree 外を指す symlink が直接指定された場合は `path_guard` で個別に `AppError::PathOutOfBounds` を返す。
  * **隠しファイル（`.` 始まり）**: 検索（`ignore::WalkBuilder::hidden(false)`）およびツリー表示（`worktree_fs`）の双方で**含める**（`.github/` 等を対象とするため）。ただし `.git` / `.bare`（大小文字無視・Windows 別名含む）は常に除外・拒否する。
  * **`.gitignore` 対象**: 検索（`searcher`）は `git_ignore(true)` で `.gitignore` 対象を除外して高速性を保つ。ツリー表示（`worktree_fs`）は `.git` / `.bare` および symlink を除いたディレクトリ直下の全エントリを表示する。
* **サイズ・バイナリ保護**:
  * 先頭 8KB（8,192 バイト）以内に `0x00` を含む場合は `is_binary = true` とし、本文読み込み・全文検索・Split コンテンツをスキップする。
  * `read_worktree_file` のテキスト上限は **2MB**（2,097,152 バイト）。超過時は UTF-8 文字境界で切り詰め `truncated = true`。
  * `DiffDetail` の `old_content` / `new_content` 上限は各 **1MB**（1,048,576 バイト）。超過時は切り詰め `truncated = true`。
  * `SearchMatch.line_text` の上限は **512 文字**（UTF-8 文字境界で切り詰め、minified ファイル等による巨大 IPC 応答を防ぐ）。

## 4. 状態遷移・処理フロー

### 4.1 `viewed` 状態遷移

| 状態 | 条件 | 期待される挙動 |
| :---- | :---- | :---- |
| 未確認 (`viewed = false`) | 初期状態、またはユーザーがチェック解除（エントリ削除） | UI に未確認として表示。`viewed_count` に含めない。 |
| 確認済み (`viewed = true`) | ユーザーがチェックし、`content_hash` と共に永続化 | UI に確認済みとして表示。次回読み込み時も `content_hash` 一致なら維持。 |
| Stale Reset (`viewed = false`) | 永続化済み `content_hash` != 現在の `content_hash` | 自動的に `viewed = false` として返却。再編集を人間に通知する。 |
| GC 削除 | `now_unix - updated_at_unix >= 7 * 86400`（604,800 秒以上） | 次回ストア保存時にエントリを破棄する（604,799 秒は保持、604,800 秒は削除）。`updated_at_unix` は `viewed = true` 設定時のみ更新し、ハッシュ一致による参照時には更新しない（7 日間操作されていない古い記録を確実に掃除する意図した仕様）。 |

### 4.2 デフォルトブランチ解決とコミット一覧取得ルール

1. **デフォルトブランチ解決フォールバック**:
   1. `git symbolic-ref refs/remotes/origin/HEAD` からブランチ名を抽出（`refs/remotes/origin/<branch>` → `default_branch = "<branch>"`、merge-base 計算用 ref は `origin/<branch>` を優先使用）
   2. ローカルブランチ `main` が存在すれば `main`（merge-base 計算用 ref は `main`）
   3. ローカルブランチ `master` が存在すれば `master`（merge-base 計算用 ref は `master`）
   4. `git for-each-ref --format=%(refname:short) refs/heads` の先頭ブランチ（merge-base 計算用 ref はそのブランチ名）
   5. 上記いずれも存在しない場合（初期空リポジトリ）は空文字とし、`merge-base` 取得をスキップ
2. **コミット一覧の取得・並び順・フォールバック**:
   * `HEAD` が存在しない空リポジトリ時は空配列 `[]` を返す。
   * `git merge-base <merge_base_ref> HEAD` が解決でき、かつ `merge_base != HEAD` の場合は `git log --reverse <merge_base>..HEAD` で分岐点直後から `HEAD` へ向かう**古い順（昇順）**に返す。
   * `merge-base` が未解決の場合、またはデフォルトブランチ上の worktree 等で `merge_base == HEAD`（`<merge_base>..HEAD` が空）の場合は、直近 50 件フォールバック（`git log -n 50 --reverse HEAD`、同じく**古い順（昇順）**）を返す。

3. **PR 選択時の差分スコープ**:
   * 選択先の `WorktreeInfo.base_commit_sha` と `WorktreeInfo.head_sha` がそろっていれば、その 2 点で範囲差分を表示する。GitHub 上の PR の head は手元に未取得の場合がある。
   * どちらかが空ならスコープ種別を維持する。選択済みの worktree を再選択するときだけ現在の ref を保持し、別の worktree に切り替えるときは選択先のコミット一覧から ref を選ぶ。

### 4.3 PTY セッション状態遷移

| 状態 | 条件 | 期待される挙動 |
| :---- | :---- | :---- |
| `Running` | `pty_spawn` 成功（同時数上限 `MAX_PTY_SESSIONS = 16` 内） | 検証済み `worktree.path`（Repository Root では検証済みの `root_dir`）を `cwd` としてシェル起動。読み取りスレッドが チャンネルで出力を配信。 |
| `Closing` | `pty_close` 呼び出し、ウィンドウ破棄、またはアプリ `RunEvent::Exit` | `pty_write` / `pty_resize` は `NotFound`。終了要求（Unix: 前面のプロセスグループへ `SIGTERM`・シェルへ `SIGHUP`、Windows: `ClosePseudoConsole` による `CTRL_CLOSE_EVENT`）を 1 回だけ送り、猶予時間（既定 800ms、上限 1000ms。まとめて閉じるときは共有）まで `try_wait` で待つ。回収まで登録簿に残り、後から来た `pty_close`・まとめて閉じる処理は要求を送り直さず自分の猶予時間まで待つ。 |
| `Closed` | `Closing` の猶予時間の経過・子プロセスの終了、またはシェル自発終了 | 残っていれば子プロセスを強制終了（`kill`）→ `wait` 回収 → マップから削除 → `AtomicBool` で排他制御し チャンネルで終了を最大 1 回のみ通知。`pty_close` は未存在・終了済み `session_id` に対しても冪等に `Ok(())` を返す（一方、`pty_write` / `pty_resize` は `AppError::NotFound` を返す）。 |

## 5. エラー方針・終了コード

### 5.1 構造化エラー型（`AppError`）

IPC でフロントエンドへシリアライズ可能な構造化エラーとして返す（内部パスや機密を含めない）。JSON 形式は `{"kind": "<バリアント名>", "message": "<詳細>"}`（serde の `tag = "kind", content = "message"`）。

| バリアント | 用途 |
| :---- | :---- |
| `InvalidInput(String)` | 不正な引数、`-` 始まり ref、空検索パターン、不正な正規表現 |
| `PathOutOfBounds(String)` | パストラバーサル、シンボリックリンク脱出 |
| `NotFound(String)` | リポジトリ未検出、存在しない `worktree_id` / ファイル / PTY セッション |
| `GitCommandFailed(String)` | Git / `gh` コマンドの非ゼロ終了・出力パース失敗（`gh` の stderr は載せず、サブコマンド名・終了コードと、取り込み・更新では `not_fast_forward` / `branch_exists` / `unknown_flag` / `other` の分類だけを載せる） |
| `Timeout(String)` | Git サブプロセス等のタイムアウト超過 |
| `Io(String)` | ファイル読み書き・権限エラー |
| `Pty(String)` | PTY 起動・書き込み・リサイズ失敗 |
| `ExternalEditorFailed(String)` | 外部エディタ起動失敗（未インストール等） |

### 5.2 CLI 終了コード（`nod [path...]`）

| コード | 種別 | 発生条件 |
| :---- | :---- | :---- |
| `0` | 正常終了 | ウィンドウを閉じて正常に終了、`--help` / `--version` 表示、または nod がすでに動いていて引数を渡せた（渡した側の nod はウィンドウを作らずに終わる） |
| `1` | 引数・対象エラー | 指定パスが存在しない（`NotFound`）、指定パスがディレクトリではない（`InvalidInput`）、Git リポジトリではない、不正な CLI 引数（未知のオプション・ウィンドウを選ぶオプションの重複・連結した短いオプション）。動いている nod に渡す前に、渡す側の nod が判定する |
| `2` | 起動・環境エラー | Tauri ランタイム初期化失敗などの致命的エラー（動いている nod に渡せなかった場合は、シングルインスタンスのプラグインが自分を 1 つ目として起動させるため、専用のコードはない） |
