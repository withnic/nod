# Phase 1: Cargo Workspace 骨格・アーキテクチャ検査・`nod-core` 純粋ドメイン層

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

* 初回実装フェーズ（前フェーズなし）。設計書一式が整備済みの状態から開始する。

## 今回の実装タスク

1. **Cargo Workspace 骨格と最小ビルド対象の構築**:
   * ルート `Cargo.toml`（`workspace.members = ["crates/nod-core", "src-tauri"]`, `resolver = "2"`）を作成する。
   * `crates/nod-core/Cargo.toml`: 純粋ドメイン層クレート。依存は `serde`, `serde_json`, `thiserror`, `sha2`, `regex` 等に限定し、`tauri` / `tokio` / `portable-pty` / `ignore` / `dirs` 等の UI・OS・I/O クレートを一切含めないこと。
   * `src-tauri/Cargo.toml`, `src-tauri/build.rs`, `src-tauri/tauri.conf.json`（最小設定・`frontendDist: "../ui"`）, `src-tauri/src/lib.rs`, `src-tauri/src/main.rs`, `src-tauri/src/commands/mod.rs` の最小ビルド対象を作成する。
   * `ui/index.html`, `ui/style.css`, `ui/app.js` のプレースホルダおよび `README.md`（ビルド・テスト手順）を作成する。

2. **3 層アーキテクチャ依存方向の機械検査（`04_architecture_rules.md` §5-B）**:
   * `crates/nod-core/clippy.toml` を作成し、`disallowed-methods` / `disallowed-types` / `disallowed-macros` で `std::fs::*`（主要関数・`File`・`OpenOptions`・`ReadDir` 等）、`std::process::Command`、`std::net::*`、`std::io::stdout`、`std::io::stderr`、`println!`、`eprintln!`、`print!`、`std::time::SystemTime::now` を禁止する。
   * `src-tauri/tests/architecture.rs` を作成し、Presentation 層（`src-tauri/src/commands/` 配下の `.rs` ファイル）に `std::fs`、`std::process::Command`、`tokio::process::Command` の直接利用がないことを検証するテストを実装する。

3. **`crates/nod-core` 共有基盤（`shared/`）の実装**:
   * `shared/error.rs`: `AppError`（`InvalidInput`, `PathOutOfBounds`, `NotFound`, `GitCommandFailed`, `Timeout`, `Io`, `Pty`, `ExternalEditorFailed`）を `thiserror` + `serde::Serialize` で実装する。
   * `shared/clock.rs`: 現在 UNIX 秒・RFC3339 文字列を返す `Clock` トレイトと、テスト用 `FakeClock`（時刻を任意に進められる）を実装する。
   * `shared/hash.rs`: SHA-256 hex および短縮 16 桁 hex 生成ユーティリティを実装する。

4. **`crates/nod-core` 機能別純粋ドメイン層（`features/`）の実装**:
   * `features/repo/`（`model.rs`, `service.rs`）: `RepoContext`, `WorktreeInfo`, `CommitInfo`。正規化パスからの `worktree_id` 算出、`git worktree list --porcelain` 出力パーサー、デフォルトブランチ解決ルール（`origin/HEAD` → `main` → `master` → 先頭ブランチ）、Git ref バリデーション（`-` 始まり・空白・制御文字拒否）。
   * `features/diff/`（`model.rs`, `service.rs`）: `DiffScopeType`, `FileStatus`, `DiffFileSummary`, `DiffDetail`, `TreeEntry`, `FileContentResponse`。先頭 8KB NULL バイトによるバイナリ判定、UTF-8 境界での安全な切り詰め（2MB / 1MB）、拡張子からの言語 ID 推定、Untracked ファイル向け疑似 Unified Diff 生成、`content_hash` 算出。
   * `features/viewed/`（`model.rs`, `service.rs`）: 永続化ドキュメント構造（`version: 1`）、複合キー生成、`set_viewed` / `is_viewed`（`content_hash` 不一致時の Stale Reset）、`Clock` を用いた 7 日（604,800 秒）経過エントリの GC。
   * `features/search/`（`model.rs`, `service.rs`）: `SearchMode`, `SearchQuery`, `SearchMatch`。クエリ検証（空パターン拒否、512 バイト上限、`max_results` デフォルト 200 / 上限 1000 クランプ、正規表現コンパイル検証）。
   * `features/terminal/`（`model.rs`, `service.rs`）: OS 種別と環境変数からシェルコマンドを決定する純粋ロジック（macOS `$SHELL`/`/bin/zsh`、Linux `$SHELL`/`/bin/sh`、Windows `pwsh.exe`/`powershell.exe`）および `cols`/`rows`（`1..=1000`）の境界クランプ。
   * `features/editor/`（`model.rs`, `service.rs`）: `ExternalEditor`（`Code`, `Cursor`, `Zed`）許可リスト検証および起動引数構築ロジック。
   * `features/lsp/`（`model.rs`, `service.rs`）: 将来拡張用の `LspLocation`, `LspServerConfig`, `LspManager` トレイトの予約定義のみ（実プロセス起動実装は行わない）。

## テスト要件

* `crates/nod-core` の各 `features/*/service.rs` に `#[cfg(test)]` 単体テストを実装する。
* **必須テストケース**:
  * `worktree list --porcelain`（bare / 通常 / detached / locked）のパース検証
  * デフォルトブランチ解決フォールバック順・`-` 始まり ref の拒否（セキュリティテスト）
  * バイナリ判定（先頭 8KB 内 `0x00` / 8KB 外 `0x00`）、UTF-8 マルチバイト文字境界での切り詰め、Untracked 疑似 Unified Diff 生成
  * `viewed` の保存・突合・`content_hash` 変化時の Stale Reset・`FakeClock` を使った 7 日経過 GC（**実時間を待たないこと**）
  * `SearchQuery` の境界値（空文字拒否、512 バイト超拒否、`max_results` クランプ、不正正規表現拒否）
  * `ExternalEditor` の許可リスト外デシリアライズ拒否
  * `src-tauri/tests/architecture.rs` による Presentation 層依存検査の通過

## 完了条件（Exit Criteria）

* 以下のコマンドがすべてエラー・警告なしで通過すること（詳細出力オプション `-v` / `--nocapture` は付けない）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
  * `cargo check --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（Level 1 局所修正 3 回 → Level 2 周辺・構造修正 3 回 → Level 3 代替設計 3 回、計 9 回上限）で自律修復すること。同一エラー 3 回連続時は即座に次 Level へ移行し、全 9 回で未解決の場合は `BLOCKED_REPORT.md` を出力して終了すること。
* テスト改ざん（アサーション緩和・削除・スキップ）は厳禁。
* 一時ファイルや不要な成果物をリポジトリ内に残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test` / `check`）
3. **次フェーズ（Phase 2）への引き継ぎ事項**（`nod-core` の公開 API 概要・注意点）
