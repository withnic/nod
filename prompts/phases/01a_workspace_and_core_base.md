# Phase 1a: Cargo Workspace 骨格・アーキテクチャ検査・`nod-core` 基盤（`shared/`・`repo`・`viewed`）

* **想定所要時間**: 約 15〜25 分（WSL / Linux での Tauri v2 初回依存ビルド時間 5〜15 分を含む）

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/` の設計書に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* **Linux ビルド前提パッケージ**: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`（または `libappindicator3-dev`）, `librsvg2-dev`, `patchelf`, `pkg-config`, `build-essential` が環境に導入されていること（未導入でリンク失敗する場合は `BLOCKED_REPORT.md` に不足パッケージを明記して終了すること）。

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

* 初回実装フェーズ（前フェーズなし）。設計書一式が整備済みの状態から開始する。

## 今回の実装タスク

1. **Cargo Workspace 骨格と最小ビルド対象の構築**:
   * ルート `Cargo.toml`（`workspace.members = ["crates/nod-core", "src-tauri"]`, `resolver = "2"`, `workspace.package.rust-version = "1.77.2"` — Windows `.cmd` 引数エスケープ脆弱性 CVE-2024-24576 対策）を作成する。
   * `crates/nod-core/Cargo.toml`: 純粋ドメイン層クレート（`rust-version.workspace = true`）。依存は `serde`, `serde_json`, `thiserror`, `sha2`, `regex` 等に限定し、`tauri` / `tokio` / `portable-pty` / `ignore` / `dirs` / `dunce` / `uuid` 等の UI・OS・I/O クレートを一切含めないこと。
   * `src-tauri/Cargo.toml`: `rust-version.workspace = true`、バイナリ名を `nod` にするため `[[bin]] name = "nod"`（または `package.name = "nod"`）を設定する。ライブラリは `[lib] name = "nod_lib"`、`crate-type = ["rlib"]` のみ（`cdylib` / `staticlib` は付けない。bin との出力名衝突とビルド時間増を避けるため）とし、`lib.rs` で `app`・`infra`・`commands` を `pub mod` 公開する（`tests/` から使うため）。主要依存に `tauri` v2, `tokio`, `ignore`, `portable-pty`, `dirs`, `dunce`, `uuid`（`v4`）、`dev-dependencies` に `tempfile` を配置する（CLI 引数パースは手書きのため `clap` は不要）。
   * `src-tauri/build.rs`, `src-tauri/tauri.conf.json`:
     * `identifier`（例: `"dev.nod.app"`）を必ず設定する。
     * `build.frontendDist: "../ui"` を設定する。
     * `app.withGlobalTauri: true` を設定する（Vanilla JS から `window.__TAURI__` を利用するため）。
     * `app.security.csp` に厳格な CSP（`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ipc: http://ipc.localhost; img-src 'self' data:`）を設定する（`ipc:` / `http://ipc.localhost` は Tauri v2 IPC 用で必須）。
     * `app.windows` にラベル `main` のウィンドウを 1 つ定義する。
     * `bundle.icon` が参照する最小アイコンを `src-tauri/icons/` に配置する（**8bit RGBA**（カラータイプ 6）の有効な PNG: `32x32.png`, `128x128.png`, `icon.png` および Windows 用の有効な `icon.ico`。RGB・グレースケール・パレット PNG は `tauri::generate_context!` がコンパイルエラーにする）。
   * `src-tauri/capabilities/default.json` に `"windows": ["main"]` と最小権限（`core:event:allow-listen`, `core:event:allow-unlisten`, `core:window:default` の 3 つのみ）を設定し（`tauri_build::Attributes::app_manifest` によるアプリコマンド権限定義は行わない）、`src-tauri/src/lib.rs`, `src-tauri/src/main.rs`, `src-tauri/src/commands/mod.rs` の最小ビルド対象を作成する。
   * `ui/index.html`, `ui/style.css`, `ui/app.js` のプレースホルダ、および `README.md`（Linux ビルド前提パッケージ・ビルド・テスト手順）を作成する。

2. **3 層アーキテクチャ依存方向＆設定ファイルの機械検査（`04_architecture_rules.md` §5-B）**:
   * `crates/nod-core/clippy.toml` を作成し、`disallowed-methods` / `disallowed-types` / `disallowed-macros` で `std::fs` 系、`std::process::Command`、`std::net` 系、`std::io::stdout`、`std::io::stderr`、`std::env::var` / `std::env::var_os` / `std::env::current_dir`、`println!`、`eprintln!`、`print!`、`std::time::SystemTime::now` を禁止する。**clippy はワイルドカード（`std::fs::*`）を解釈しない**ため、`std::fs::read` / `read_to_string` / `write` / `read_dir` / `metadata` / `symlink_metadata` / `read_link` / `canonicalize` / `create_dir_all` / `remove_file` / `rename` 等の関数、`std::fs::File` / `OpenOptions` / `ReadDir` 型、`std::net::TcpStream` / `TcpListener` / `UdpSocket` 型を個別に列挙し、マクロは `std::println` / `std::eprintln` / `std::print` / `std::eprint` / `std::dbg` の完全パスで書く。
   * `src-tauri/tests/architecture.rs` を作成し、以下を自動テストとして実装する：
     * Presentation 層（`src-tauri/src/commands/` 配下の `.rs` ファイルおよび `src-tauri/src/main.rs`）に `std::fs`、`std::process::Command`、`tokio::process::Command` の直接利用がないこと。
     * ルート `Cargo.toml` に `rust-version = "1.77.2"` 以上が設定され、`src-tauri/Cargo.toml` にバイナリ名 `nod`（`[[bin]] name = "nod"` または `package.name = "nod"`）が設定されていること。
     * `crates/nod-core/clippy.toml` に必須禁止ルール（`std::fs`, `std::process::Command`, `std::net`, `println!`, `std::time::SystemTime::now` 等）が含まれていること。
     * `src-tauri/tauri.conf.json` を JSON としてパースし、`identifier` が非空、`build.frontendDist == "../ui"`、`app.withGlobalTauri == true`、`app.security.csp` に必須ディレクティブ（`connect-src` の `ipc:` と `http://ipc.localhost` を含む）が含まれること、`bundle.icon` の参照先ファイルがすべて実在し PNG は IHDR のカラータイプが 6（RGBA）であること。
     * `src-tauri/capabilities/default.json` を JSON としてパースし、`windows` が `["main"]` であり、許可された権限集合が `core:event:allow-listen`, `core:event:allow-unlisten`, `core:window:default` の 3 つのみであり、FS / Shell / HTTP / `core:event:default` 等の余計な権限が含まれていないこと。

3. **`crates/nod-core` 共有基盤（`shared/`）の実装**:
   * `shared/error.rs`: `AppError`（`InvalidInput`, `PathOutOfBounds`, `NotFound`, `GitCommandFailed`, `Timeout`, `Io`, `Pty`, `ExternalEditorFailed`）を `thiserror` + `serde::Serialize` で実装する。
   * `shared/clock.rs`: 現在 UNIX 秒を返す `Clock` トレイト、UNIX 秒から UTC の RFC3339 文字列を自前生成する純粋関数（`SystemTime::now` や外部日付クレート不使用）、テスト用 `FakeClock`（時刻を任意に進められる）を実装する。
   * `shared/hash.rs`: SHA-256 hex（64 桁小文字）および短縮 16 桁 hex 生成・64 桁 hex 検証ユーティリティを実装する。
   * `shared/rel_path.rs`: I/O なしの相対パス構文検証（空文字は worktree ルート扱い、`Component::ParentDir` 相当の要素単位 `..`（`foo..bar` は許可）・絶対パス / UNC・`\`・NUL・`.git` / `.bare` 要素（大小文字無視、末尾ドット/空白トリム後の `.git.` / `.git ` / `.bare.`、8.3 短縮名 `GIT~1` 等）を `AppError::PathOutOfBounds`）。`viewed`（`set_viewed` の `path`）、Phase 1b の `diff`、Phase 2a の Infra `path_guard` が共用する。

4. **`crates/nod-core` 機能別純粋ドメイン層 前半（`features/repo/`, `features/viewed/`）の実装**:
   * **ポートの同期規約**: `RepoGitPort`・`ViewedStore` を含む Core のポートトレイトはすべて**同期トレイト（`Send + Sync`）**として定義すること（`tokio` を Core へ持ち込まないため。Tauri コマンド層で `spawn_blocking` する）。
   * **機能間依存（循環防止）**: `repo` → `diff` → `viewed` の一方向のみ。Git ポートは機能ごとに分け、`repo` は `RepoGitPort`、Phase 1b の `diff` は独自の `DiffGitPort` を持つ（`docs/design/03_architecture.md` §2「機能間依存とポート配置の具体ルール」）。単一 Git ref 検証は `diff` 側（Phase 1b）に置くため本フェーズでは実装しない。
   * `features/repo/`（`model.rs`, `port.rs`, `service.rs`）:
     * `RepoContext`, `WorktreeInfo`, `CommitInfo` および同期トレイト `RepoGitPort`（`worktree list`・`status`・`symbolic-ref`・ブランチ存在確認 / `for-each-ref`・`merge-base`・`log` の単純実行メソッドのみ）定義。
     * 正規化済み絶対パス文字列のみを入力とする `worktree_id` 算出（SHA-256 先頭 16 桁 hex）、`git worktree list --porcelain` 出力パーサー（`bare` 属性エントリは `worktrees` 一覧から除外）、デフォルトブランチ解決ルール（`origin/HEAD` → `main` → `master` → 先頭ブランチ。`origin/HEAD` 由来時は merge-base 計算用 ref として `origin/<branch>` を優先使用）。
     * `RepoService`:
       * `resolve_worktree(worktree_id) -> Result<WorktreeInfo, AppError>`: 呼び出しごとに `worktree list` を取り直して解決し、不在は `AppError::NotFound`（他サービスはこの解決済み `WorktreeInfo` を受け取る）。
       * `get_repo_context`: 呼び出しごとに再計算する。Phase 1a では worktree 一覧 + `dirty_count` 集計までを実装する（`viewed_count` の集計には Phase 1b で実装する `DiffService` が必要なため、1a では `viewed_count = 0` の初期実装とし、1b で `DiffService` 経由の集計へ統合する）。
       * `list_worktree_commits`: `HEAD` 未作成の空リポジトリ時は `[]` を返す。`merge-base` が解決でき `merge_base != HEAD` の場合は `git log --reverse <merge_base>..HEAD` で古い順（昇順）に返す。`merge-base` 未解決またはデフォルトブランチ上（`merge_base == HEAD`）の場合は直近 50 件フォールバック（`git log -n 50 --reverse HEAD`、古い順）を返す。
   * `features/viewed/`（`model.rs`, `port.rs`, `service.rs`）:
     * 永続化ドキュメント構造（`version: 1`）および同期トレイト `ViewedStore`（`load() -> Result<ViewedDocument>` / `save(&ViewedDocument) -> Result<()>` のみ）定義。
     * `ViewedService` は `std::sync::Mutex` で保持したドキュメントに対し「読み込み → 変更 → GC → 保存」をロック内で直列化する（並行 `set_file_viewed` の更新消失防止。GC は保存直前に Core で適用し、Infra には置かない）。
     * 複合キー生成、`shared/rel_path.rs` による `path` 検証、スコープ別 `target_ref` 検証（`WORKTREE` / 40 桁 hex / `<40桁hex>..<40桁hex>`）、64 桁 hex `content_hash` 検証、`set_viewed`（`viewed=false` 時はエントリ削除、`viewed=true` 設定時のみ `updated_at_unix` 更新）/ `is_viewed`（`content_hash` 不一致時の Stale Reset、ハッシュ一致時の参照では `updated_at_unix` を更新しない）、`Clock` を用いた 7 日（604,800 秒以上：`>= 604_800`）経過エントリの GC。

## テスト要件

* `crates/nod-core` の `shared/`, `features/repo/service.rs`, `features/viewed/service.rs` に `#[cfg(test)]` 単体テストを実装する（ポートはテスト用フェイク実装で差し替え、I/O なしで高速実行すること）。
* **必須テストケース**:
  * `worktree list --porcelain`（bare エントリ除外・通常・detached・locked）のパース検証と、正規化済みパス文字列からの安定した `worktree_id` 算出
  * `resolve_worktree` の解決と未存在 `worktree_id` の `AppError::NotFound`
  * `shared/rel_path.rs` の拒否（`../x`, `a/../b`, `/abs`, `C:/x`, `\\server\x`, `a\b`, NUL, `.git/config`, `.GIT/x`, `.git./x`, `.git /x`, `GIT~1/x`, `.bare/x`）と許可（`foo..bar`, `.github/workflows/ci.yml`, 空文字）
  * デフォルトブランチ解決フォールバック順（`origin/<branch>` 優先の merge-base 計算含む）・コミット一覧の `--reverse` 昇順・`merge-base == HEAD` 時および未解決時の 50 件フォールバック・空リポジトリ時の `[]` 返却
  * `viewed` の保存・`viewed=false` 削除・`content_hash` 形式検証・スコープ別 `target_ref` 検証・Stale Reset・`FakeClock` を使った 7 日 GC 境界テスト（`604_799` 秒は保持、`604_800` 秒は削除。参照時に `updated_at_unix` が延長されないこと。**実時間を待たないこと**）、および複数スレッドからの並行 `set_viewed` で全エントリがフェイク `ViewedStore` に保存されること（更新消失なし）
  * `src-tauri/tests/architecture.rs` による Presentation 層依存検査、および `Cargo.toml`（`rust-version`, `[[bin]] name = "nod"`） / `clippy.toml` / `tauri.conf.json` / `capabilities/default.json` の構成検証の通過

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
3. **次フェーズ（Phase 1b）への引き継ぎ事項**（`shared/`・`repo`・`viewed` の公開ポートトレイト・サービス API 概要・注意点）
