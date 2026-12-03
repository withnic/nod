# **nod — 統合設計仕様書（reifu / Rust \+ Tauri v2 / 将来LSP拡張対応版）**

本ドキュメントは、AIコーディング時代向け worktree コードレビュー専用デスクトップエディタ **「nod」** の設計仕様一式（`reifu` 初期化設定・プロジェクト概要・データモデル・アーキテクチャ・将来LSP拡張設計・`AGENTS.md` 憲法・フェーズ別自律実装プロンプト）を 1 つに統合したマスタードキュメントである。

# **1\. プロジェクト初期化（reifu 用 `.reifu.jsonc`）**

`reifu init` 実行後、リポジトリルートの `.reifu.jsonc` に以下を設定して `reifu sync` を実行することで、`AGENTS.md`（単一ソース）、`CLAUDE.md` / `GEMINI.md`（ハードリンク）、および `.claude/settings.json` / `.codex/config.toml` / `.gemini/settings.json` を一括生成・同期する。

```
{
  "version": 1,
  "project": {
    "name": "nod",
    "preset": "minimal"
  },
  "agents": {
    "targets": ["claude", "codex", "gemini"],
    "create_missing": true
  },
  "links": {
    "mode": "auto",
    "targets": ["CLAUDE.md", "GEMINI.md"]
  },
  "permissions": {
    "allow_commands": [
      "cargo check *",
      "cargo test *",
      "cargo build *",
      "cargo clippy *",
      "cargo fmt *"
    ],
    "deny_commands": [],
    "deny_paths": [
      ".env",
      ".env.*"
    ]
  },
  "sandbox": {
    "mode": "workspace-write",
    "network_access": false
  },
  "hooks": {
    "verify_command": "cargo fmt --manifest-path src-tauri/Cargo.toml --check 1>&2 && cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings 1>&2 && cargo test --manifest-path src-tauri/Cargo.toml 1>&2 || exit 2",
    "verify_command_windows": "",
    "verify_command_unix": ""
  }
}
```

# **2\. プロジェクト概要（`docs/01_project_overview.md`）**

## **2.1 目的と背景**

AIコーディングエージェント（Claude Code / Codex CLI / Gemini CLI / Antigravity 等）が並列で実装した `.bare` Git リポジトリ配下の複数 `worktree` 差分を、人間が高速に精査・承認（nod＝うなずく・検収する）するための軽量ネイティブレビューエディタ。

* **Zed 並みの軽さ・起動速度と単一ウィンドウ完結**: Rust ＋ Tauri v2（OS標準 WebView: macOS WKWebView / Windows WebView2）を採用し、Chromium 同梱の重い Electron を避けつつ独立したネイティブウィンドウで複数 worktree を瞬時に切り替える。  
* **差分スコープと進捗管理**: 未コミット差分（Staged / Unstaged / Untracked）と、ベースブランチ分岐点（`merge-base`）からの個別コミット／範囲指定差分を切り替え、ファイル単位で `viewed`（確認済み）状態を永続管理する。  
* **worktree 連動統合ターミナル**: 選択中の worktree を作業ディレクトリとする本物の対話シェル（`portable-pty` による macOS Unix PTY / Windows Win32 ConPTY）を同一画面内に埋め込み、AI CLI の会話画面確認・テスト実行・コミットを完結させる。  
* **将来的な LSP（定義ジャンプ・ホバー型情報）拡張への余白**: 独自プラグインシステムは作らず、既存の Language Server（`gopls`, `rust-analyzer`, `typescript-language-server` 等）を標準入出力 JSON-RPC で直接つなぐ LSP クライアント層を後付けできる設計にする。

## **2.2 MVP スコープ（Phase 1〜3 実装対象）**

1. **Rust \+ Tauri v2 デスクトップアプリ基盤（macOS / Windows 11 両対応）**:  
   * CLI 引数（`nod [path]`、未指定時はカレントディレクトリ）からのリポジトリ起動。  
   * `.bare` リポジトリおよび通常リポジトリからの全 worktree 自動列挙とリアルタイム状態取得。  
2. **差分ビューア & コミット選択機能**:  
   * Uncommitted diff（Staged / Unstaged / Untracked 統合）表示。  
   * ブランチ分岐点（`merge-base`）からのコミット一覧取得と、個別コミット／範囲指定 diff 表示。  
   * Unified / Side-by-Side（Split）ビュー切替、シンタックスハイライト、バイナリファイル安全スキップ。  
3. **`viewed`（レビュー確認済み）状態管理**:  
   * worktree・スコープ・ファイルパス・コンテンツハッシュに紐づくローカル JSON 永続化。  
   * ファイル内容が再編集されてハッシュが変わった場合の `viewed` 自動リセット検知（Stale Reset）。  
4. **高速ファイルオープン & worktree 指定検索**:  
   * `ignore` クレート（ripgrep 基盤）による並列・高速なファイル名検索およびコード全文検索（worktree 指定 / 全 worktree 横断、大文字小文字区別、正規表現）。  
   * 任意ファイルのツリー閲覧・全文プレビュー。  
5. **worktree 連動統合ターミナル**:  
   * `portable-pty` による macOS / Windows 対話シェル（複数タブ、リサイズ同期、worktree 切替時の作業ディレクトリ追従）。

## **2.3 スコープ外（MVP Non-Goals / 将来拡張領域）**

* **Phase 4 以降（将来拡張としてインターフェースのみ先行定義）**:  
  * 既存 LSP サーバー（`gopls`, `rust-analyzer` 等）と連携する定義ジャンプ（`textDocument/definition`）・参照検索・ホバー型表示。  
  * コード補完やリファクタリング、ステップ実行デバッガ。  
* **対象外**: GitHub PR API とのリモート同期、独自拡張機能マーケットプレイス・プラグインシステム。

## **2.4 非機能要件・セキュリティ**

* **起動・切替応答**: ウィンドウ起動から初期 worktree 一覧表示まで 300ms 以内、worktree 切替時の差分・検索応答は 100ms 以内。  
* **Tauri IPC 境界セキュリティ**: Tauri v2 の Capabilities（権限設定）で不要なシステムAPIや外部ネットワーク通信を遮断し、すべてのファイルパス要求に対して対象 `worktree.path` 配下であることを Rust 側で厳密検証する。

# **3\. データモデル & Tauri IPC / 将来 LSP 仕様（`docs/02_data_modeling.md`）**

## **3.1 コアドメインモデル（Rust `serde` 型定義）**

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoContext {
    pub root_dir: String,        // .bare の親ディレクトリまたはリポジトリルート
    pub bare_dir: String,        // .bare 実体パス（通常リポジトリ時は .git パス）
    pub is_bare: bool,
    pub default_branch: String,  // 例: "main", "master"
    pub worktrees: Vec<WorktreeInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub id: String,              // パスから生成する安定したSHA-256短縮ID (16桁hex)
    pub name: String,            // ディレクトリ名またはブランチ短縮名
    pub path: String,            // 正規化済み絶対パス
    pub branch: String,          // 例: "feat/auth" (detached時は "HEAD@<short_sha>")
    pub head_sha: String,        // 現在のHEADコミットハッシュ (40桁)
    pub base_commit_sha: String, // DefaultBranchとのmerge-baseコミットハッシュ
    pub is_main: bool,
    pub is_locked: bool,
    pub dirty_count: usize,      // 未コミット変更ファイル数（Staged+Unstaged+Untracked）
    pub viewed_count: usize,     // Uncommittedスコープでのviewed済みファイル数
    pub updated_at: String,      // RFC3339
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffScopeType {
    Uncommitted, // 作業ツリーの未コミット差分（Staged + Unstaged + Untracked）
    Commit,      // 特定1コミットの差分 (sha^..sha)
    Range,       // 範囲指定差分 (from_sha..to_sha、例: base..HEAD)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub author: String,
    pub authored_at: String,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffFileSummary {
    pub path: String,            // リポジトリルートからの相対パス（常に '/' 区切り）
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: usize,
    pub deletions: usize,
    pub is_binary: bool,
    pub content_hash: String,    // 変更後ファイル内容（またはdiffテキスト）のSHA-256
    pub viewed: bool,            // 永続化ストアと突合した現在の確認済み状態
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffDetail {
    pub worktree_id: String,
    pub scope: DiffScopeType,
    pub target_ref: String,      // uncommitted時は "WORKTREE", commit時は SHA
    pub summary: DiffFileSummary,
    pub unified_diff: String,
    pub old_content: Option<String>, // Splitビュー・ハイライト用（上限1MB）
    pub new_content: Option<String>, // Splitビュー・ハイライト用（上限1MB）
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileContentResponse {
    pub worktree_id: String,
    pub path: String,
    pub size_bytes: u64,
    pub is_binary: bool,
    pub truncated: bool,         // 2MB超過時は先頭2MBで切り詰め
    pub language: String,        // 拡張子から推定したハイライト言語ID
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchQuery {
    pub worktree_id: String,     // 必須（または "all" で全worktree横断）
    pub pattern: String,
    pub mode: String,            // "file" or "grep"
    pub case_sensitive: bool,
    pub regex: bool,
    pub max_results: usize,      // デフォルト 200、上限 1000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMatch {
    pub worktree_id: String,
    pub worktree_name: String,
    pub path: String,
    pub line: Option<usize>,     // mode=="grep" の場合 1-based 行番号
    pub column: Option<usize>,
    pub line_text: Option<String>,
}
```

## **3.2 `viewed` 永続化スキーマと Stale Reset ルール**

* **保存先**: macOS `~/Library/Application Support/nod/state/<repo_root_sha256_16>.json`、Windows `%LOCALAPPDATA%\nod\state\<repo_root_sha256_16>.json`（`dirs` クレートまたは標準環境変数で解決）  
* **Stale Reset**: 保存済み `content_hash` と現在の `content_hash` が完全一致する場合のみ `Viewed: true`。AI が再編集してハッシュが変化した場合は自動で `Viewed: false` に戻す。7日経過した不要エントリは次回保存時に GC 削除する。

## **3.3 Tauri IPC コマンド & イベント仕様（`#[tauri::command]`）**

* `get_repo_context(repo_path: Option<String>) -> Result<RepoContext, AppError>`  
* `list_worktree_commits(worktree_id: String) -> Result<Vec<CommitInfo>, AppError>`  
* `list_worktree_diff(worktree_id: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>) -> Result<Vec<DiffFileSummary>, AppError>`  
* `get_diff_file_detail(worktree_id: String, path: String, scope: DiffScopeType, target_ref: Option<String>, base_ref: Option<String>) -> Result<DiffDetail, AppError>`  
* `set_file_viewed(worktree_id: String, scope: DiffScopeType, target_ref: String, path: String, content_hash: String, viewed: bool) -> Result<(), AppError>`  
* `list_worktree_tree(worktree_id: String, dir: Option<String>) -> Result<Vec<TreeEntry>, AppError>`  
* `read_worktree_file(worktree_id: String, path: String) -> Result<FileContentResponse, AppError>`  
* `search_worktrees(query: SearchQuery) -> Result<Vec<SearchMatch>, AppError>`  
* `open_in_external_editor(worktree_id: String, path: Option<String>, editor: String) -> Result<(), AppError>`  
* **PTY ターミナル IPC**:  
  * `pty_spawn(worktree_id: String, cols: u16, rows: u16) -> Result<String, AppError>`（`session_id` 返却）  
  * `pty_write(session_id: String, data: Vec<u8>) -> Result<(), AppError>`  
  * `pty_resize(session_id: String, cols: u16, rows: u16) -> Result<(), AppError>`  
  * `pty_close(session_id: String) -> Result<(), AppError>`  
  * Tauri Event `pty-output://{session_id}`（バイト列チャンク配信） / `pty-exit://{session_id}`

## **3.4 将来 LSP 拡張インターフェース（Phase 4 予約・型定義のみ先行整備）**

独自プラグイン機構は持たず、既存の Language Server バイナリ（`gopls`, `rust-analyzer`, `typescript-language-server` 等）を子プロセス（stdio JSON-RPC 2.0）として起動・多重化する `LspManager` トレイトを `src-tauri/src/lsp/mod.rs` に予約定義する。

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspLocation {
    pub worktree_id: String,
    pub path: String,
    pub line: u32,       // 0-based LSP座標
    pub character: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspServerConfig {
    pub language_id: String, // 例: "go", "rust", "typescript"
    pub command: String,     // 例: "gopls", "rust-analyzer"
    pub args: Vec<String>,
}
// 将来追加される Tauri コマンド予約シグネチャ:
// lsp_goto_definition(worktree_id, path, line, character) -> Result<Vec<LspLocation>, AppError>
// lsp_find_references(worktree_id, path, line, character) -> Result<Vec<LspLocation>, AppError>
// lsp_hover(worktree_id, path, line, character) -> Result<Option<String>, AppError>
```

## **3.5 エラー仕様・境界値ガード**

* **パストラバーサル防止**: すべての `path` パラメータは正規化・シンボリックリンク解決（`std::fs::canonicalize` 相当、未存在ファイル時は親ディレクトリ解決）を行い、対象 `worktree.path` 配下であることを検証する。範囲外は `AppError::PathOutOfBounds` で即拒否する。  
* **巨大ファイル・バイナリ保護**: 先頭 8KB に `0x00` を含む場合は `is_binary: true` としてスキップ。テキスト上限は 2MB（超過時は `truncated: true` で安全切り詰め）。

# **4\. アーキテクチャ & OS差異吸収（`docs/03_architecture.md`）**

## **4.1 ディレクトリ構成（Node.js ビルド不要・ピュアフロントエンド＋Rust構成）**

フロントエンドのビルドツールチェーン（Node.js / npm）に依存せず `cargo build` 一発で Tauri アプリがビルドできるよう、`ui/` 配下はビルド不要の Vanilla JS（ES2022）＋ CSS ＋ HTML とし、`tauri.conf.json` の `frontendDist` に `../ui` を直接指定する。

```
nod/
├── AGENTS.md                       # 全エージェント共通マスター定義（実体）
├── CLAUDE.md                       # AGENTS.md へのハードリンク（reifu管理）
├── GEMINI.md                       # AGENTS.md へのハードリンク（reifu管理）
├── .reifu.jsonc                    # reifu プロジェクト設定マスター
├── README.md                       # セットアップ・ビルド・起動方法
├── .claude/settings.json           # Claude Code 設定（reifu生成）
├── .codex/config.toml              # Codex CLI 設定（reifu生成）
├── .gemini/settings.json           # Gemini CLI / Antigravity 設定（reifu生成）
├── docs/
│   ├── 01_project_overview.md
│   ├── 02_data_modeling.md
│   └── 03_architecture.md
├── prompts/
│   ├── phase1.md
│   ├── phase2.md
│   └── phase3.md
├── ui/                             # Tauri frontendDist（ビルド不要・セルフホスト資産）
│   ├── index.html                  # 3ペイン構成（Worktree/File一覧・Diff/Fileビューア・統合ターミナル）
│   ├── app.js                      # Tauri IPC (`window.__TAURI__.core.invoke`) 連携・Diff/検索UI
│   └── style.css                   # ダークテーマ・Split/Unified diff スタイル
└── src-tauri/
    ├── Cargo.toml                  # Rust 2021 edition (tauri v2, serde, tokio, portable-pty, ignore, sha2)
    ├── tauri.conf.json             # ウィンドウ設定・Capabilities・frontendDist: "../ui"
    ├── build.rs
    └── src/
        ├── main.rs                 # CLI引数解析・Tauri起動エントリーポイント
        ├── lib.rs                  # アプリ状態（AppState）初期化・IPCコマンド登録
        ├── error.rs                # 構造化エラー型（thiserror + Serialize）
        ├── model.rs                # ドメインモデル・IPC型定義
        ├── infra/
        │   ├── mod.rs
        │   ├── path_guard.rs       # パストラバーサル防止・シンボリックリンク境界検証
        │   └── atomic_fs.rs        # 一時ファイル＋sync_all＋rename アトミック書き込み
        ├── git/
        │   ├── mod.rs
        │   ├── runner.rs           # GIT_OPTIONAL_LOCKS=0 / core.quotepath=false / タイムアウト付Git実行
        │   ├── worktree.rs         # .bare 検出・worktree list --porcelain 解析
        │   ├── commit.rs           # merge-base 特定・コミット履歴一覧取得
        │   └── diff.rs             # uncommitted / commit / range 差分・Untracked統合・ハッシュ算出
        ├── state/
        │   ├── mod.rs
        │   └── viewed_store.rs     # RwLock 保護インメモリ管理＋アトミックJSON永続化＋Stale Reset
        ├── search/
        │   ├── mod.rs
        │   └── searcher.rs         # ignore クレートによる並列ファイル名検索・全文検索
        ├── terminal/
        │   ├── mod.rs
        │   └── pty_manager.rs      # portable-pty による macOS PTY / Windows ConPTY 管理・プロセス終了回収
        ├── lsp/
        │   └── mod.rs              # 将来拡張用 LSP クライアントトレイト・JSON-RPC型予約定義
        └── commands/
            ├── mod.rs
            ├── git_cmds.rs         # リポジトリ・差分・viewed・ファイル・検索 IPC ハンドラ
            └── pty_cmds.rs         # ターミナル IPC ハンドラ
```

## **4.2 OS差異吸収・安全設計（macOS & Windows 11）**

* **Git ロック非干渉 & UTF-8（`src-tauri/src/git/runner.rs`）**:  
  * 裏で AI エージェントが `git` コマンドを実行中でも `index.lock` 競合を起こさないよう、すべての読み取り系 Git コマンドに環境変数 `GIT_OPTIONAL_LOCKS=0` と `-c core.quotepath=false` を付与し、出力の `\r\n` を `\n` に正規化する。  
  * すべての Git サブプロセスには `tokio::time::timeout`（単発5秒、検索10秒）を設定する。  
* **Untracked 統合差分**: `git status --porcelain=v1 -z` で抽出した `??` ファイルを読み取り、疑似 Unified Diff（`--- /dev/null` 〜 `+++ b/<path>`）を生成して統合する。  
* **ベースブランチ分岐点特定**: `refs/remotes/origin/HEAD` → ローカル `main` → ローカル `master` → 最初のブランチの順でデフォルトブランチを解決し、`git merge-base <default_branch> HEAD` から `git log --reverse <merge_base>..HEAD` を取得する（フォールバックは直近50件）。  
* **クロスプラットフォーム PTY（`portable-pty`）**:  
  * macOS では `$SHELL`（未設定時は `/bin/zsh`）の Unix PTY、Windows 11 では `pwsh.exe`（未存在時は `powershell.exe`）の Win32 ConPTY を統一 API で制御する。  
  * セッション終了時およびアプリ終了フック（`RunEvent::Exit`）で全 PTY 子プロセスを確実に `kill` し、ゾンビプロセスを残さない。

# **5\. プロジェクト憲法（`AGENTS.md`）**

## **5.1 プロジェクト概要と参照ドキュメント**

このリポジトリは、AIコーディング時代向け worktree コードレビュー専用エディタ **「nod」**（Rust \+ Tauri v2）の実装である。実装前に必ず以下の設計書をすべて読み込むこと。

* docs/01\_project\_overview.md  
* docs/02\_data\_modeling.md  
* docs/03\_architecture.md

本ファイル AGENTS.md を単一ソース（Single Source of Truth）とし、`CLAUDE.md` および `GEMINI.md` は `reifu` によりハードリンクとして同期管理される。

## **5.2 自律実行における行動規範**

* **質問・確認の禁止**: 実行中にユーザーへ質問したり、選択肢を提示して判断を仰いだりしないこと。仕様に明記されていない細部は最も安全でシンプルかつ標準的な設計判断を自律的に採用すること。  
* **3段階エスカレーション修復ループ（各段階3回・計9回上限）**:  
  * **Level 1（試行 1〜3回目：実装デバッグ）**: 該当関数・型不整合・コンパイルエラーの局所修正。3回で解決しなければ Level 2 へ移行。  
  * **Level 2（試行 4〜6回目：周辺調査・構造変更）**: パッチを整理した上で、テスト前提・OS差異（Windows / macOS / Linux のパス・改行・ConPTY/PTY・プロセス終了）・非同期ロック競合など別レイヤーを調査し構造修正（最大3回）。  
  * **Level 3（試行 7〜9回目：代替アプローチへのピボット）**: 設計書の受け入れ基準を満たすシンプルな代替設計へ方針転換して組み直し検証（最大3回）。  
  * 計9回やり切っても解決しない場合のみ、検証結果と根本原因を `BLOCKED_REPORT.md` にまとめて終了すること。  
* **テスト改ざんの禁止**: テスト削除・アサーション緩和・スキップは厳禁。

## **5.3 技術スタック・コーディング原則**

* **言語 / フレームワーク**: Rust（2021 edition）＋ Tauri v2。フロントエンド（`ui/`）は Node.js ビルド不要の Vanilla JS \+ CSS \+ HTML で構築すること。  
* **YAGNI と将来拡張余白**: MVP では LSP サーバーの実プロセス起動は実装せず、`src-tauri/src/lsp/mod.rs` にトレイトと型定義の予約のみ行うこと。  
* **Git ロック非干渉**: 読み取り系 Git コマンドには必ず `GIT_OPTIONAL_LOCKS=0` と `-c core.quotepath=false` を付与する。  
* **セキュリティ・境界値**: すべてのファイルアクセス系コマンドで `infra::path_guard` による `worktree.path` 配下検証を行い、パストラバーサルを完全に防ぐこと。

## **5.4 ビルド・テスト・検証コマンド**

* フォーマット / Lint: `cargo fmt --manifest-path src-tauri/Cargo.toml --check && cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`  
* テスト実行: `cargo test --manifest-path src-tauri/Cargo.toml`

# **6\. 自律実装プロンプト集（`prompts/phase1.md` 〜 `phase3.md`）**

## **Phase 1: Rust コアエンジン（Git・Viewed永続化・検索・LSP予約型）基盤（`prompts/phase1.md`）**

### **実行前提・行動規範（厳守）**

* 本タスクは自律型コーディングエージェントにより完全非対話で実行されている。ユーザーへの質問・確認は一切行わず、`AGENTS.md` および `docs/` 配下の設計書に従って自律的に実装を完了させること。  
* ローカルファイル操作・ビルド・テストコマンドの範囲内に厳密にとどめ、`git push` や許可外のシステム変更は絶対に行わないこと。

### **参照ドキュメント**

* `AGENTS.md`, `docs/01_project_overview.md`, `docs/02_data_modeling.md`, `docs/03_architecture.md`

### **Phase 1 実装タスク**

6. **プロジェクト骨格・依存関係整備**: `src-tauri/Cargo.toml`（`serde`, `serde_json`, `tokio`, `thiserror`, `sha2`, `ignore`, `regex`, `portable-pty`, `tauri` v2 等）、`ui/` プレースホルダ、`README.md` を作成する。`src-tauri/src/model.rs`, `src-tauri/src/error.rs`, `src-tauri/src/lsp/mod.rs`（将来LSP拡張用の型とトレイト予約）を実装する。  
7. **セキュリティ・ファイル基盤（`src-tauri/src/infra/`）**: `path_guard.rs`: `worktree.path` 配下限定・`..` トラバーサルおよびシンボリックリンク脱出防止検証。`atomic_fs.rs`: 同一ディレクトリ内一時ファイル＋`sync_all()`＋`rename` によるアトミック書き込み（Windows 共有違反リトライ含む）。  
8. **Git 操作エンジン（`src-tauri/src/git/`）**: `runner.rs`: `GIT_OPTIONAL_LOCKS=0`、`-c core.quotepath=false`、タイムアウト、LF正規化を備えた非同期 Git 実行ラッパー。`worktree.rs`: `.bare` / 通常リポジトリ自動検出、`git worktree list --porcelain` パース、dirty件数集計。`commit.rs`: デフォルトブランチ自動解決、`git merge-base` 分岐点特定、先頭コミットからの履歴一覧取得。`diff.rs`: `uncommitted`（Untracked統合）・`commit`・`range` の差分一覧・詳細（Old/New・バイナリ判定・2MB切り詰め・SHA-256 `content_hash`）。  
9. **`viewed` 永続化と高速検索エンジン（`src-tauri/src/state/`, `src-tauri/src/search/`）**: `viewed_store.rs`: `RwLock` 保護、`<repo_root_sha256_16>.json` へのアトミック永続化、`content_hash` 不一致時の自動無効化、7日経過GC。`searcher.rs`: `ignore` クレートを用いた指定 worktree（または `all`）に対するファイル名検索・全文検索。  
10. **単体・結合テスト（`#[tokio::test]` / `#[test]`）**: 実一時ディレクトリで `git init --bare` ＋ 複数 `git worktree add` フィクスチャを構築し、uncommitted diff（Untracked含む）、ブランチ分岐点からのコミット選択 diff、`viewed` のハッシュ変化時自動リセット、パストラバーサル拒否、worktree 指定検索をすべて検証する。

### **完了条件（Exit Criteria / 3段階エスカレーション修復ループ）**

* `cargo fmt --manifest-path src-tauri/Cargo.toml --check`、`cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`、`cargo test --manifest-path src-tauri/Cargo.toml` をすべてパスすること。  
* 失敗時は Level 1（局所修正3回）→ Level 2（構造・OS差異修正3回）→ Level 3（代替設計3回）の計9回上限で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。

## **Phase 2: 統合ターミナル（`portable-pty`）と Tauri IPC コマンド層（`prompts/phase2.md`）**

### **実行前提・行動規範（厳守）**

* 完全非対話で実行されている。質問・確認は行わず、`AGENTS.md` および `docs/` に従って実装を完了させること。

### **参照ドキュメント**

* `AGENTS.md`, `docs/01_project_overview.md`, `docs/02_data_modeling.md`, `docs/03_architecture.md`

### **Phase 2 実装タスク**

1. **PTY セッションマネージャの実装（`src-tauri/src/terminal/pty_manager.rs`）**: `portable-pty` を用い、指定 `worktree.path` をカレントディレクトリとしてシェル（macOS: `$SHELL` / `/bin/zsh`、Windows: `pwsh.exe` / `powershell.exe`）を起動する `PtyManager` を実装する。`spawn`, `write`, `resize`, `close`, `close_all` を実装し、読み取りスレッドからコールバック/チャネル経由で出力バイト列を配信する。`pty_manager` 単体テストで、コマンド入出力エコー・ウィンドウリサイズ・`close()` 後のプロセス終了を検証する。  
2. **Tauri IPC コマンド＆状態管理の実装（`src-tauri/src/commands/`, `src-tauri/src/lib.rs`）**: `AppState`（`RepoContext`, `ViewedStore`, `PtyManager`）の初期化と `#[tauri::command]` ハンドラ群（`git_cmds.rs`, `pty_cmds.rs`）を実装する。`tauri.conf.json` と Capabilities を設定し、`RunEvent::Exit` 時の全 PTY セッション確実終了を組み込む。コマンド層の統合テスト（パストラバーサル拒否、worktree 切替、viewed トグル、search 呼び出し）を作成する。

### **完了条件（Exit Criteria / 3段階エスカレーション修復ループ）**

* `cargo fmt --manifest-path src-tauri/Cargo.toml --check`、`cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`、`cargo test --manifest-path src-tauri/Cargo.toml` をパスすること。  
* 失敗時は Level 1（3回）→ Level 2（3回）→ Level 3（3回）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力。テスト改ざん禁止。

## **Phase 3: ネイティブUIフロントエンド（`ui/`）・CLI起動・E2E結合検証（`prompts/phase3.md`）**

### **実行前提・行動規範（厳守）**

* 完全非対話で実行されている。質問・確認は行わず、`AGENTS.md` および `docs/` に従って実装を完了させること。

### **参照ドキュメント**

* `AGENTS.md`, `docs/01_project_overview.md`, `docs/02_data_modeling.md`, `docs/03_architecture.md`

### **Phase 3 実装タスク**

1. **WebView フロントエンドの実装（`ui/index.html`, `ui/style.css`, `ui/app.js`）**: 外部 CDN や Node.js ビルドに依存しない Vanilla JS \+ CSS \+ HTML で以下を実装する：  
   * **Worktree スイッチャー（左ペイン上）**: 全 worktree のブランチ名・dirty件数・viewed進捗バーとワンクリック／`Alt+1..9` 切替。  
   * **スコープ＆コミットセレクタ**: `Uncommitted` と `merge-base` 以降の個別コミット／範囲選択ドロップダウン。  
   * **ファイルツリー＆`viewed`管理（左ペイン下）**: 変更ファイル一覧の `viewed` チェックボックス・一括Viewed・ハッシュ変化時自動リセット反映、および全ファイルツリー閲覧。  
   * **差分＆ファイルビューア（中央ペイン）**: Unified / Split（Side-by-Side）切替、行番号・追加/削除ハイライト、キーワードシンタックス色分け。  
   * **worktree 指定検索モーダル（`Ctrl/Cmd+P` ファイル検索、`Ctrl/Cmd+Shift+F` 全文検索）**: 対象 worktree プルダウン選択（現在の worktree または全 worktree）と結果クリックでの即時ジャンプ。  
   * **worktree 連動統合ターミナル（下部ペイン・開閉/ドラッグ高さリサイズ可能）**: 選択中の worktree を作業ディレクトリとする複数タブ対応ターミナル（Tauri IPC `pty_spawn` / `pty_write` / `pty_resize` / `pty-output` イベント連携）。  
2. **CLI エントリーポイント完成（`src-tauri/src/main.rs`）**: `nod [path]` で対象リポジトリを開き、Tauri ウィンドウを起動する処理を完成させる。  
3. **E2E 結合テスト**: 実 `.bare` ＋ 複数 `worktree` 環境上でバックエンド一連のワークフロー（worktree検出 → uncommitted diff → viewed登録 → ファイル再編集後のviewed自動リセット → コミット履歴diff → worktree指定検索 → PTYコマンド実行）を一貫テストで検証する。

### **完了条件（Exit Criteria / 3段階エスカレーション修復ループ）**

* `cargo fmt --manifest-path src-tauri/Cargo.toml --check`、`cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`、`cargo test --manifest-path src-tauri/Cargo.toml` をすべてパスすること。  
* 失敗時は Level 1（3回）→ Level 2（3回）→ Level 3（3回）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力。テスト改ざん禁止。

