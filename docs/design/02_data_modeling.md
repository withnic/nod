# 02_data_modeling — nod

> 記入ガイド: 常に最新のデータ設計・ドメイン用語・永続化仕様を保つ正本。開発中に判明したドメインルールや制約もここへ追記して育てる。

## 1. ドメイン用語・ビジネスルール

| 用語 | 意味・制約 |
| :---- | :---- |
| **RepoContext** | 起動対象リポジトリのルート情報。`.bare` リポジトリ（親ディレクトリ配下に `.bare` と複数 worktree がある構成）と通常リポジトリ（`.git` ディレクトリ構成）の両方を統一的に扱う。 |
| **Worktree** | Git の作業ツリー単位。正規化済み絶対パスから算出した SHA-256 先頭 16 桁 hex を安定した `worktree_id` として使用する。 |
| **DiffScopeType** | 差分表示のスコープ。`uncommitted`（作業ツリーの Staged + Unstaged + Untracked 統合）、`commit`（特定 1 コミット `sha^..sha`、ルートコミット時は空ツリー比較）、`range`（範囲指定 `from_sha..to_sha`）の 3 種。 |
| **content_hash** | 差分対象ファイルの状態を一意に識別する SHA-256 hex 文字列。変更後ファイルが存在する場合はその内容バイト列（削除ファイルの場合は unified diff テキスト）から算出する。 |
| **viewed / Stale Reset** | ファイル単位のレビュー確認済みフラグ。永続化レコードの `content_hash` が現在の `content_hash` と完全一致する場合のみ `viewed = true` とみなす。再編集によりハッシュが変化した場合は自動的に `false` へ戻る（Stale Reset）。 |
| **Viewed GC** | 最終更新（`updated_at`）から 7 日（604,800 秒）以上経過した `viewed` エントリは、次回保存時に自動削除する。現在時刻の取得は `Clock` トレイト経由とし、テストでは偽時計で決定論的に検証する。 |
| **ExternalEditor** | 外部エディタ起動で許可する識別子（`code`, `cursor`, `zed`, `vim`, `nvim` 等の明示的許可リスト）。任意パス・任意シェル文字列は拒否する。 |

## 2. エンティティ・永続化設計

### 2.1 コアドメインモデル（`crates/nod-core`）

```rust
use serde::{Deserialize, Serialize};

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
    pub name: String,            // ディレクトリ名またはブランチ短縮名
    pub path: String,            // 正規化済み絶対パス
    pub branch: String,          // 例: "feat/auth" (detached時は "HEAD@<short_sha>")
    pub head_sha: String,        // 現在の HEAD コミットハッシュ (40桁、未コミット時は空文字)
    pub base_commit_sha: String, // default_branch との merge-base ハッシュ（未解決時は空文字）
    pub is_main: bool,
    pub is_locked: bool,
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
    pub target_ref: String,      // uncommitted 時は "WORKTREE"、commit 時は SHA、range 時は "from..to"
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContentResponse {
    pub worktree_id: String,
    pub path: String,
    pub size_bytes: u64,
    pub is_binary: bool,
    pub truncated: bool,         // 2MB 超過時は先頭 2MB で切り詰め
    pub language: String,        // 拡張子から推定したハイライト言語 ID
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    File,
    Grep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub worktree_id: String,     // 対象 worktree_id、または "all" で全 worktree 横断
    pub pattern: String,
    pub mode: SearchMode,        // "file" or "grep"
    pub case_sensitive: bool,
    pub regex: bool,
    pub max_results: usize,      // デフォルト 200、上限 1000
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    pub worktree_id: String,
    pub worktree_name: String,
    pub path: String,
    pub line: Option<usize>,     // mode == Grep の場合 1-based 行番号
    pub column: Option<usize>,   // mode == Grep の場合 1-based 列番号
    pub line_text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalEditor {
    Code,
    Cursor,
    Zed,
}
```

### 2.2 将来 LSP 拡張予約型（Phase 4 予約・実装なし）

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
  * Windows: `%LOCALAPPDATA%\nod\state\<repo_root_sha256_16>.json`
  * Linux: `$XDG_DATA_HOME/nod/state/<repo_root_sha256_16>.json`（未設定時は `~/.local/share/nod/state/<repo_root_sha256_16>.json`）
* **書き込み方式**: 同一ディレクトリ内に一時ファイルを作成 → `sync_all()` → `rename()` によるアトミック書き込み（Windows の共有違反エラー時は短時間リトライ）。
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

### 2.4 Tauri IPC コマンド & イベント仕様

* `get_repo_context(repo_path: Option<String>) -> Result<RepoContext, AppError>`
* `list_worktree_commits(worktree_id: String) -> Result<Vec<CommitInfo>, AppError>`
* `list_worktree_diff(worktree_id: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>) -> Result<Vec<DiffFileSummary>, AppError>`
* `get_diff_file_detail(worktree_id: String, path: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>) -> Result<DiffDetail, AppError>`
* `set_file_viewed(worktree_id: String, scope: DiffScopeType, target_ref: String, path: String, content_hash: String, viewed: bool) -> Result<(), AppError>`
* `list_worktree_tree(worktree_id: String, dir: Option<String>) -> Result<Vec<TreeEntry>, AppError>`
* `read_worktree_file(worktree_id: String, path: String) -> Result<FileContentResponse, AppError>`
* `search_worktrees(query: SearchQuery) -> Result<Vec<SearchMatch>, AppError>`
* `open_in_external_editor(worktree_id: String, path: Option<String>, editor: ExternalEditor) -> Result<(), AppError>`
* **PTY ターミナル IPC**:
  * `pty_spawn(worktree_id: String, cols: u16, rows: u16) -> Result<String, AppError>`（`session_id` 返却）
  * `pty_write(session_id: String, data: Vec<u8>) -> Result<(), AppError>`
  * `pty_resize(session_id: String, cols: u16, rows: u16) -> Result<(), AppError>`
  * `pty_close(session_id: String) -> Result<(), AppError>`
  * Tauri Events: `pty-output://{session_id}`（`Vec<u8>` チャンク）/ `pty-exit://{session_id}`（終了通知）

## 3. バリデーション・セキュリティ制約

* **許可される入力形式**:
  * `path` / `dir`: worktree ルートからの相対パス（空文字または `/` 区切り）。
  * `target_ref` / `base_ref`: Git の安全なリビジョン表現のみ許可（`-` で始まる文字列はオプションインジェクション防止のため即拒否、`..` や空白・制御文字を含まないこと。`range` の場合は `from` と `to` を個別検証）。
  * `SearchQuery.pattern`: 空文字不可、最大 512 バイト。`max_results` は 0 指定時に 200、上限 1000 にクランプ。
  * `pty_spawn` / `pty_resize`: `cols` / `rows` は `1..=1000` の範囲にクランプ（0 は拒否または 1 に補正）。
* **拒否する入力**:
  * パストラバーサル（`..` を含むパス、絶対パス、UNC パス、NUL 文字 `\0` を含むパス、シンボリックリンク解決後に `worktree.path` 外へ出るパス）→ `AppError::PathOutOfBounds`。
  * `-` で始まる Git ref 引数（例: `--exec=...`）→ `AppError::InvalidInput`。
  * 許可リスト外の `editor` 指定 → デシリアライズまたは `AppError::InvalidInput` で拒否。
  * 存在しない `worktree_id` / `session_id` → `AppError::NotFound`。
* **サイズ・バイナリ保護**:
  * 先頭 8KB（8,192 バイト）以内に `0x00` を含む場合は `is_binary = true` とし、本文読み込み・全文検索・Split コンテンツをスキップする。
  * `read_worktree_file` のテキスト上限は **2MB**（2,097,152 バイト）。超過時は UTF-8 文字境界で切り詰め `truncated = true`。
  * `DiffDetail` の `old_content` / `new_content` 上限は各 **1MB**（1,048,576 バイト）。超過時は切り詰め `truncated = true`。

## 4. 状態遷移・処理フロー

### 4.1 `viewed` 状態遷移

| 状態 | 条件 | 期待される挙動 |
| :---- | :---- | :---- |
| 未確認 (`viewed = false`) | 初期状態、またはユーザーがチェック解除 | UI に未確認として表示。`viewed_count` に含めない。 |
| 確認済み (`viewed = true`) | ユーザーがチェックし、`content_hash` と共に永続化 | UI に確認済みとして表示。次回読み込み時も `content_hash` 一致なら維持。 |
| Stale Reset (`viewed = false`) | 永続化済み `content_hash` != 現在の `content_hash` | 自動的に `viewed = false` として返却。再編集を人間に通知する。 |
| GC 削除 | `now_unix - updated_at_unix > 7 * 86400` | 次回ストア保存時にエントリを破棄する。 |

### 4.2 デフォルトブランチ解決フォールバック

1. `git symbolic-ref refs/remotes/origin/HEAD` からブランチ名を抽出
2. ローカルブランチ `main` が存在すれば `main`
3. ローカルブランチ `master` が存在すれば `master`
4. `git for-each-ref --format=%(refname:short) refs/heads` の先頭ブランチ
5. 上記いずれも存在しない場合（初期空リポジトリ）は空文字とし、`merge-base` 取得をスキップ

### 4.3 PTY セッション状態遷移

| 状態 | 条件 | 期待される挙動 |
| :---- | :---- | :---- |
| `Running` | `pty_spawn` 成功 | 検証済み `worktree.path` を `cwd` としてシェル起動。読み取りスレッドが `pty-output://{id}` を配信。 |
| `Closed` | `pty_close` 呼び出し、シェル自発終了、またはアプリ `RunEvent::Exit` | 子プロセスへ終了要求（`kill`）→ `wait` 回収 → マップから削除 → `pty-exit://{id}` 通知。二重クローズは冪等に成功扱い。 |

## 5. エラー方針・終了コード

### 5.1 構造化エラー型（`AppError`）

IPC でフロントエンドへシリアライズ可能な構造化エラーとして返す（内部パスや機密を含めない）。

| バリアント | 用途 |
| :---- | :---- |
| `InvalidInput(String)` | 不正な引数、`-` 始まり ref、空検索パターン、不正な正規表現 |
| `PathOutOfBounds(String)` | パストラバーサル、シンボリックリンク脱出 |
| `NotFound(String)` | リポジトリ未検出、存在しない `worktree_id` / ファイル / PTY セッション |
| `GitCommandFailed(String)` | Git コマンドの非ゼロ終了・出力パース失敗 |
| `Timeout(String)` | Git サブプロセス等のタイムアウト超過 |
| `Io(String)` | ファイル読み書き・権限エラー |
| `Pty(String)` | PTY 起動・書き込み・リサイズ失敗 |
| `ExternalEditorFailed(String)` | 外部エディタ起動失敗（未インストール等） |

### 5.2 CLI 終了コード（`nod [path]`）

| コード | 種別 | 発生条件 |
| :---- | :---- | :---- |
| `0` | 正常終了 | ウィンドウを閉じて正常に終了、または `--help` / `--version` 表示 |
| `1` | 引数・対象エラー | 指定パスが存在しない、Git リポジトリではない、不正な CLI 引数 |
| `2` | 起動・環境エラー | Tauri ランタイム初期化失敗などの致命的エラー |
