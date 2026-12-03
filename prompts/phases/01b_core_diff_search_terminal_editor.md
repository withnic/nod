# Phase 1b: `nod-core` 純粋ドメイン層 後半（`diff`・`search`・`terminal`・`editor`・`lsp`）

* **想定所要時間**: 約 15〜20 分（Phase 1a で Tauri v2 依存ビルド済みのため高速）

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
* `docs/lessons/spec_review.md`

## 前フェーズからの引き継ぎ

* Phase 1a で Cargo workspace（`crates/nod-core`, `src-tauri`）、`crates/nod-core/clippy.toml`、`src-tauri/tests/architecture.rs`、`nod-core` の `shared/`（`error`, `clock`, `hash`）および `features/repo/`, `features/viewed/` が実装・テスト通過済みである。
* `crates/nod-core` には OS / FS / Process / Stdout / `SystemTime::now` を一切持ち込まず、必要な I/O はすべて最小限の**同期ポートトレイト（`Send + Sync`）**経由で抽象化すること。
* Core 内の機能間依存は `repo` → `diff` → `viewed` の一方向のみ許可し、循環依存を作らないこと。

## 今回の実装タスク

1. **`features/diff/`（`model.rs`, `port.rs`, `service.rs`）の実装と `RepoService` の `viewed_count` 統合**:
   * `DiffScopeType`, `FileStatus`（`M`, `A`, `D`, `R`, `C`, `T`, `U`, `Untracked ("?")`）, `DiffFileSummary`, `DiffDetail`, `TreeEntry`, `FileContentResponse` および同期トレイト `DiffGitPort`（`status`・`diff`・`show`・`rev-parse --verify` の単純実行のみ）と `WorktreeFsPort`（`Send + Sync`）を定義する。**`diff` は `repo` の型・ポート・関数を一切 import しない**（`repo` → `diff` の逆向き依存による循環を防ぐ）。`DiffService` の各メソッドは `worktree_id` ではなく Phase 1a の `RepoService::resolve_worktree` で解決済みの worktree パス（正規化済み文字列）と `worktree_id` 文字列を引数に受け取る。
   * 単一 Git ref バリデーション（`-` 始まり・`..`・空白・制御文字・NUL 拒否）を `diff` に実装し、`commit` / `range` の `target_ref` / `base_ref` に適用する。
   * `WorktreeFsPort` には、通常のファイル読取（`read_worktree_file` 用）とは別に、差分・ハッシュ・Untracked 疑似 diff 向けに **symlink をたどらずに通常ファイルバイト列またはリンク先パス文字列（`read_link` 相当）を返すメソッド**（例: `read_entry_for_diff`）を定義すること（Git と同じ扱いに揃え、worktree 外を指す symlink で外部ファイルを読まず、かつ `list_worktree_diff` 全体を失敗させないため）。
   * `git status --porcelain=v1 -z --untracked-files=all` および `git diff --name-status -z` パーサーを実装する（`R`/`C` の 2/3 フィールド形式、`T`、`UU` 等 Unmerged、`??` 対応、Untracked 処理上限 `MAX_UNTRACKED_FILES = 1000`）。
   * 先頭 8KB（8,192 バイト）の `0x00` バイトによるバイナリ判定、UTF-8 文字境界での安全な切り詰め（本文 2MB / Split 用 1MB）、拡張子からの言語 ID 推定、Untracked ファイル向け疑似 Unified Diff 生成、`content_hash` 算出（シンボリックリンクはリンク先パス文字列バイト列から算出）、HEAD 未作成時の空ツリー（`4b825dc642cb6eb9a060e54bf8d69288fbee4904`）フォールバックを実装する。
   * `DiffService`: `Uncommitted`（追跡分は `diff HEAD --name-status -z`、未追跡は `status` の `??` からパスで重複排除して統合）/ `Commit`（40 桁 SHA 正規化、第 1 親比較）/ `Range`（`base_ref=from`, `target_ref=to` 個別検証＆`<from_sha>..<to_sha>` 正規化、2 点比較）の差分一覧・詳細組立、`viewed` 突合と Stale Reset を実装する。`content_hash` の変更後内容は `Uncommitted` では `WorktreeFsPort` の非追跡読取、`Commit` / `Range` では `DiffGitPort` の `show <to_sha>:<path>` 生バイト列から取得する（`docs/design/02_data_modeling.md` の `content_hash` 定義）。
   * `DiffService` が受け取る `path` 引数は Phase 1a の `shared/rel_path.rs` で検証する（`set_file_viewed` の `path` 検証は Phase 1a の `ViewedService` で実装済み。ファイル実在は要求しない）。
   * **`RepoService` への `viewed_count` 集計統合**: `features/repo/service.rs` の `get_repo_context` に `DiffService`（またはその集計メソッド）を連携させ、各 worktree の `Uncommitted` スコープにおける `viewed == true` ファイル件数を `WorktreeInfo.viewed_count` として正確に集計するようにする（`repo` → `diff` → `viewed` の一方向依存）。

2. **`features/search/`（`model.rs`, `port.rs`, `service.rs`）の実装**:
   * `SearchMode`, `SearchQuery`, `SearchMatch` および同期トレイト `SearchPort`（`Send + Sync`）を定義する。`SearchService` は `repo` を import せず、解決済みの対象 worktree 一覧（`id`・`name`・`path`。`"all"` 時は全 worktree）を引数で受け取る。
   * クエリ検証（空パターン拒否、512 バイト上限、`max_results` デフォルト 200 / 上限 1000 クランプ、正規表現コンパイル検証）および `SearchMatch.line_text` の最大 **512 文字**（UTF-8 文字境界）切り詰めヘルパーを実装する。

3. **`features/terminal/`（`model.rs`, `service.rs`）の実装**:
   * `OsKind`（`MacOs` / `Linux` / `Windows`）・`shell_env: Option<String>`（Infra が読んだ `$SHELL` 値）・`has_pwsh: bool`（Infra で判定したフラグ）を引数で受け取り、シェルコマンドを決定する純粋ロジック（Core 内で `std::env::var` や `cfg!(target_os)` を使わない）（macOS `$SHELL`/`/bin/zsh`、Linux `$SHELL`/`/bin/sh`、Windows `pwsh.exe`/`powershell.exe`）および `cols`/`rows`（`1..=1000`、`0→1`, `1001→1000`）の境界クランプを実装する。

4. **`features/editor/`（`model.rs`, `port.rs`, `service.rs`）の実装**:
   * `ExternalEditor`（`Code`, `Cursor`, `Zed` の 3 種のみ）許可リスト検証、同期トレイト `EditorPort`（`Send + Sync`。`resolve_target(worktree_path, rel_path: Option<&str>) -> Result<String, AppError>` と `launch(editor, abs_path) -> Result<(), AppError>` の 2 メソッド）定義、検証済み絶対パスを使った起動引数構築ロジックを実装する（`editor` は `diff` の `WorktreeFsPort` に依存しない）。

5. **`features/lsp/`（`model.rs`, `service.rs`）の実装**:
   * MVP 外の将来拡張予約として `LspLocation`, `LspServerConfig`, `LspManager` トレイトの型定義のみを配置する（実プロセス起動実装は行わない）。

## テスト要件

* `crates/nod-core` の各 `features/*/service.rs` に `#[cfg(test)]` 単体テストを実装する（ポートはテスト用フェイク実装で差し替え、I/O なしで高速実行すること）。
* **必須テストケース**:
  * `status --porcelain=v1 -z --untracked-files=all` および `diff --name-status -z` の Rename（`-z` 複数フィールド）・Copy・TypeChange・Unmerged（`UU`）・Untracked（上限 `MAX_UNTRACKED_FILES = 1000` 含む）パース検証
  * バイナリ判定（先頭 8KB 内 `0x00` / 8KB 外 `0x00`）、UTF-8 マルチバイト文字境界での切り詰め（2MB / 1MB）、Untracked 疑似 Unified Diff 生成（シンボリックリンクのリンク先文字列扱い含む）、HEAD 未作成（空ツリー比較）の扱い
  * `DiffService` の `Uncommitted` / `Commit`（40 桁 SHA 正規化）/ `Range`（`base_ref=from`, `target_ref=to` → `<from_sha>..<to_sha>` 正規化）と Stale Reset 突合、`Commit` / `Range` の `content_hash` が `show <to_sha>:<path>` のバイト列から算出されること、および `RepoService::get_repo_context` での `viewed_count` 集計（Stale Reset 後の件数減少含む）
  * `-` 始まり ref / `..` 含む単一 ref / 空白・制御文字含む ref の `AppError::InvalidInput` 拒否、`get_diff_file_detail` 相当の `path` 引数で `../x`・`.git/config` が `PathOutOfBounds` になること
  * `SearchQuery` の境界値（空文字拒否、512 バイト超拒否、`max_results` クランプ、不正正規表現拒否）および `SearchMatch.line_text` の 512 文字 UTF-8 境界切り詰め
  * `terminal` の `cols`/`rows` クランプ（`0→1`, `1001→1000`）、`OsKind` × `shell_env`（`Some` / `None` / 空文字）× `has_pwsh` の全分岐
  * `ExternalEditor` の許可リスト外デシリアライズ拒否

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（詳細出力オプション `-v` / `--nocapture` は付けず、二重検査となる `cargo check` は回さない）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（Level 1 局所修正 3 回 → Level 2 周辺・構造修正 3 回 → Level 3 代替設計 3 回、計 9 回上限）で自律修復すること。同一エラー 3 回連続時は即座に次 Level へ移行し、全 9 回で未解決の場合は `BLOCKED_REPORT.md` を出力して終了すること。
* テスト改ざん（アサーション緩和・削除・スキップ）は厳禁。
* 一時ファイルや不要な成果物をリポジトリ内に残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test`）
3. **次フェーズ（Phase 2a）への引き継ぎ事項**（`nod-core` の全公開ポートトレイト・サービス API 概要・注意点）
