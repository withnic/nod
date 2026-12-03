# Phase 2: Infra 層（セキュリティ・Git・`viewed` 永続化・検索・外部エディタ）& 結合テスト

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/` の設計書に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/01_project_overview.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/001_initial_mvp.md`

## 前フェーズからの引き継ぎ

* Phase 1 で Cargo workspace（`crates/nod-core`, `src-tauri`）、`crates/nod-core/clippy.toml`、`src-tauri/tests/architecture.rs`、および `nod-core` の全純粋ドメインモデル・ロジックが実装済みである。
* 業務判断は `nod-core` に置き、`src-tauri/src/infra/` は受動的な I/O・OS 操作に徹すること。

## 今回の実装タスク

1. **セキュリティ・ファイル基盤（`src-tauri/src/infra/`）**:
   * `path_guard.rs`: 対象 `worktree.path` と相対パスを受け取り、NUL 文字・絶対パス・`..`・シンボリックリンク解決後の境界外脱出（未存在ファイル時は存在する最も近い親ディレクトリを解決して結合）を検証し、範囲外は `AppError::PathOutOfBounds` で即拒否する。
   * `atomic_fs.rs`: 親ディレクトリ自動作成 + 同一ディレクトリ内一時ファイル作成 + `sync_all()` + `rename()` によるアトミック書き込みを実装する（Windows 共有違反エラー時は短いバックオフで最大 3 回リトライ。リトライ間隔はテスト用に差し替えまたは極短値とする）。

2. **Git 実行エンジン（`src-tauri/src/infra/git_runner.rs`）**:
   * `tokio::process::Command::new("git")` でシェルを介さず引数配列渡しで実行する。
   * すべての読み取り系実行に `GIT_OPTIONAL_LOCKS=0` と `-c core.quotepath=false` を付与し、標準出力の `\r\n` を `\n` に正規化する。
   * タイムアウト（デフォルト単発 5 秒・検索/ログ 10 秒、テスト用にコンストラクタから任意の `Duration` を注入可能）を `tokio::time::timeout` で設定し、超過時は子プロセスを kill して `AppError::Timeout` を返す。
   * リポジトリ検出（`.bare` / 通常 `.git`）、`worktree list --porcelain`、`status --porcelain=v1 -z`、デフォルトブランチ解決、`merge-base`、`log`、`diff`、`show`（`old_content` / `new_content` 取得）の実行メソッドを提供する。

3. **`viewed` 永続化リポジトリ（`src-tauri/src/infra/viewed_repo.rs`）**:
   * OS 標準データディレクトリ（macOS `~/Library/Application Support/nod/state/`、Windows `%LOCALAPPDATA%\nod\state\`、Linux `$XDG_DATA_HOME/nod/state/` または `~/.local/share/nod/state/`）を解決し、`<repo_root_sha256_16>.json` の読み書きを `atomic_fs` 経由で行う（テスト用に保存先ベースディレクトリを差し替え可能にすること）。
   * `RwLock` でインメモリ状態を保護し、保存時に `nod-core` の 7 日 GC を適用する。

4. **高速検索エンジン（`src-tauri/src/infra/searcher.rs`）**:
   * `ignore` クレートを用いて、指定 worktree（または `"all"` で全 worktree 横断）に対し、`file`（ファイル名検索）と `grep`（コード全文検索：大文字小文字区別、正規表現、バイナリ・2MB 超スキップ、`max_results` 上限適用）を実装する。

5. **外部エディタ起動（`src-tauri/src/infra/editor_launcher.rs`）**:
   * `nod-core` の `ExternalEditor` 許可リスト検証結果と `path_guard` 検証済みパスのみを使い、シェルを経由せずに外部エディタを非同期起動する。

6. **ユースケース調停層（`src-tauri/src/app.rs`）**:
   * `nod-core` の純粋ロジックと `infra/` を束ねる `NodService` を実装する：
     * `get_repo_context`（worktree 一覧 + `dirty_count` + `viewed_count` 集計）
     * `list_worktree_commits`（`merge-base` からのコミット履歴、フォールバック直近 50 件）
     * `list_worktree_diff` / `get_diff_file_detail`（`Uncommitted`（Untracked 統合含む）/ `Commit` / `Range`、`viewed` 突合と Stale Reset）
     * `set_file_viewed`
     * `list_worktree_tree` / `read_worktree_file`（`path_guard` 適用・バイナリ/2MB 保護）
     * `search_worktrees`
     * `open_in_external_editor`

## テスト要件

* **結合テスト（`src-tauri/tests/integration_git.rs`）**:
  * 一時ディレクトリに実 `git init --bare` + 複数 `git worktree add` フィクスチャを構築し、以下を検証する：
    * `.bare` および通常リポジトリの自動検出と worktree 一覧取得
    * `Uncommitted` diff（Staged / Unstaged / Untracked 統合）、`Commit` diff、`Range` diff の一覧・詳細取得
    * `viewed` 登録 → 永続化再読み込み維持 → ファイル再編集後のハッシュ変化による Stale Reset
    * 偽時計を用いた 7 日経過 GC の永続化ファイル反映（**実時間を待たないこと**）
    * ツリー閲覧・ファイル読み取り（バイナリ判定、2MB 切り詰め）
    * worktree 指定検索および `"all"` 全 worktree 横断検索（`file` / `grep` / 正規表現 / 大文字小文字区別）
    * Git タイムアウト動作（極短タイムアウト値で即座に検証、**実時間を長く待たないこと**）
* **セキュリティテスト（`src-tauri/tests/security_guard.rs`）**:
  * `..` トラバーサル、絶対パス、NUL 文字、worktree 外を指すシンボリックリンク、未存在ファイル経由のシンボリックリンク脱出がすべて `AppError::PathOutOfBounds` で拒否されること
  * `-` 始まりの Git ref 引数が `AppError::InvalidInput` で拒否されること
  * `ExternalEditor` の許可リスト制御が機能すること

## 完了条件（Exit Criteria）

* 以下のコマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* 一時テストディレクトリは `tempfile` 等で自動清掃され、リポジトリ内に不要な成果物を残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**
3. **次フェーズ（Phase 3）への引き継ぎ事項**（`NodService` の主要メソッドシグネチャ・状態管理上の注意点）
