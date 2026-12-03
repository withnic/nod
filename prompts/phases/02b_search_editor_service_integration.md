# Phase 2b: Infra 層 後半（ツリー/ファイル読取・検索・外部エディタ・DI 配線）& Git 結合テスト

* **想定所要時間**: 約 15〜20 分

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

* Phase 2a で `SystemClock`、`path_guard`、`atomic_fs`、`git_runner`（`RepoGitPort` / `DiffGitPort` 実装）、`viewed_repo`（`ViewedStore` 実装）、および `security_guard.rs` の基盤テストが完成済みである。
* 業務ロジック（`viewed_count` 集計・Stale Reset・Range diff 組立・50 件フォールバック等）は `nod-core` に置かれており、`src-tauri/src/app.rs` は Core サービスへ Infra 実装を注入する薄い DI 配線のみに留めること。

## 今回の実装タスク

1. **Worktree ファイルシステムアダプタ（`src-tauri/src/infra/worktree_fs.rs`）**:
   * `nod_core` の同期トレイト `WorktreeFsPort`（`Send + Sync`）を実装する。
   * すべてのパス解決に `path_guard` を適用し、`.git` / `.bare` 配下（Windows 別名含む）および境界外アクセスを拒否する。
   * **差分・ハッシュ用エントリ読取（`read_entry_for_diff` 等）**: `std::fs::symlink_metadata` を使ってシンボリックリンクをたどらず、リンクであれば `std::fs::read_link` で得たリンク先パス文字列を返す（Git と同一仕様。worktree 外を指す symlink があっても `list_worktree_diff` 全体を失敗させず、外部ファイルの実体も絶対に読まない）。一方、`read_worktree_file` で worktree 外を指す symlink が直接指定された場合は `path_guard` で個別に `AppError::PathOutOfBounds` を返す。
   * ディレクトリツリー取得では `follow_links(false)` とし、`.git` / `.bare`（Windows 別名含む）および symlink を除いたディレクトリ直下の全エントリ（`.github/` 等の隠しファイルを含む）を返す。

2. **高速検索エンジン（`src-tauri/src/infra/searcher.rs`）**:
   * `nod_core` の同期トレイト `SearchPort`（`Send + Sync`）を実装する。
   * `ignore::WalkBuilder` を用い、必ず `follow_links(false)`・`hidden(false)`（`.github/` 等の隠しファイルを検索対象に含める）・`git_ignore(true)`（`.gitignore` 対象を除外）を明示設定し、`.git` / `.bare` 配下および worktree 外 symlink をたどらないようにする。
   * 指定 worktree（または `"all"` で全 worktree 横断）に対し、`file`（ファイル名検索）と `grep`（コード全文検索：大文字小文字区別、正規表現、バイナリ・2MB 超スキップ、`max_results` 上限適用、`line_text` 最大 512 文字 UTF-8 境界切り詰め）を実装する。

3. **外部エディタ起動（`src-tauri/src/infra/editor_launcher.rs`）**:
   * `nod_core` の同期トレイト `EditorPort`（`Send + Sync`。`resolve_target` で `path_guard` + `dunce::canonicalize` による検証済み絶対パスを返し、`launch` で起動する）を実装する。
   * `ExternalEditor`（`Code` / `Cursor` / `Zed` の 3 種のみ）と `path_guard` 検証済みかつ `dunce::canonicalize` 済み（`\\?\` なし）の絶対パスのみを受け取り、シェルインジェクションの余地なく `std::process::Command::spawn()` でデタッチ起動（完了待機しない）する。
   * **Windows `.cmd` 安全起動（CVE-2024-24576 対策）**:
     * 実行バイナリ探索は `PATH` 上の許可リスト対応 `.exe` / `.cmd`（`code.exe` / `code.cmd` 等）のみに限定し、`.exe` を優先する。`cmd /C` を自前で組み立てない。
     * 渡すパスに `cmd.exe` のメタ文字（`%`, `^`, `&`, `|`, `"`, `<`, `>`, `!`, `\r`, `\n`）が含まれる場合は起動を拒否し、`AppError::InvalidInput` を返す。

4. **薄い DI 配線 / Composition Root（`src-tauri/src/app.rs`）**:
   * 起動時に確定・検証したリポジトリルートパスを保持し、`nod-core` の各サービス（`RepoService`, `DiffService`, `ViewedService`, `SearchService`, `EditorService`）へ Infra 実装（`GitRunner`, `ViewedRepo`, `WorktreeFs`, `Searcher`, `EditorLauncher`, `SystemClock`）を注入して束ねる `NodService` を実装する。
   * テスト用に `Clock`・`ViewedStore` ベースパス・`EditorPort` モックを差し替えられるコンストラクタを提供する（結合テストでは `ViewedStore` ベースパスに必ず一時ディレクトリを渡すこと）。
   * `get_repo_context()` は引数なしで起動リポジトリのみを返し、呼び出しごとに worktree 一覧・件数を再計算すること（WebView から任意パスを開けない）。
   * `worktree_id` を取る各メソッドは「`RepoService::resolve_worktree(id)?` → 解決済み `WorktreeInfo` を対象サービスへ渡す」委譲のみとする（`search` の `"all"` は `RepoService` の全 worktree 一覧を渡す。この 2 段の委譲以外の条件分岐・業務判断を `app.rs` に書かないこと）。

## テスト要件

* **セキュリティテスト追加（`src-tauri/tests/security_guard.rs`）**:
  * worktree 外を指す symlink を置いた状態で `searcher`（`file` / `grep`）および `list_worktree_tree` が symlink 先をたどらず無視すること
  * 未追跡で worktree 外の機密ダミーファイルを指す symlink が worktree 内にあっても、`list_worktree_diff` / `get_diff_file_detail` が成功して外部ファイルの中身が一切出ないこと（リンク先パス文字列のみ）、および同じ symlink を `read_worktree_file` で直接開くと `AppError::PathOutOfBounds` で拒否されること
  * テスト用 `EditorPort` モックを注入し、`ExternalEditor` 許可リスト（`Code` / `Cursor` / `Zed`）と検証済み絶対パスのみで起動要求が渡ること、未許可パスが `PathOutOfBounds` で拒否されること、および `cmd.exe` メタ文字（`%`, `&`, `|` 等）を含むパスが `AppError::InvalidInput` で拒否されること
* **結合テスト（`src-tauri/tests/integration_git.rs`）**:
  * テスト用 Git フィクスチャ作成ヘルパーでは、開発者のローカル git 設定の影響を遮断するため、`GIT_CONFIG_GLOBAL`（空ファイル）・`GIT_CONFIG_NOSYSTEM=1`・`GIT_AUTHOR_*` / `GIT_COMMITTER_*`・`git init --bare -b main`（通常は `git init -b main`）を必ず固定すること。
  * 一時ディレクトリに実 `git init --bare -b main` + 複数 `git worktree add` フィクスチャを構築し、以下を検証する：
    * `.bare`（`bare` エントリが `worktrees` 一覧から除外されること）および通常リポジトリの自動検出と worktree 一覧取得
    * HEAD 未作成（初期空リポジトリ）での `Uncommitted` diff（空ツリー比較＋Untracked）
    * `Uncommitted` diff（Staged / Unstaged / ネスト未追跡ディレクトリ配下の `untracked_dir/sub/file.txt` を含む Untracked / Rename `-z` / Unmerged `UU` 競合状態）、`Commit` diff（40 桁 SHA 正規化）、`Range` diff（`base_ref=from`, `target_ref=to` → `<from_sha>..<to_sha>` 正規化）の一覧・詳細取得
    * `viewed` 登録 → 永続化再読み込み維持 → `viewed=false` 削除 → ファイル再編集後のハッシュ変化による Stale Reset（`viewed` 保存先は一時ディレクトリを注入）
    * `set_file_viewed` の不正 `path`（`../x`, `.git/config`）が `AppError::PathOutOfBounds`、存在しない `worktree_id` が `AppError::NotFound` になること
    * `get_repo_context()` 呼び出し後に `git worktree add` した worktree が次回呼び出しで一覧に現れること（呼び出しごとの再計算）
    * 存在しない `worktree_id` 指定時に `AppError::NotFound` が返ること
    * ツリー閲覧・ファイル読み取り（バイナリ判定、2MB 切り詰め、`.git/config` 拒否、`.github/workflows/ci.yml` 等の隠しファイル表示）
    * worktree 指定検索および `"all"` 全 worktree 横断検索（`file` / `grep` / 正規表現 / 大文字小文字区別、隠しファイル `.github/workflows/ci.yml` がヒットし `.gitignore` 対象ファイルが除外されること）

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* 一時テストディレクトリは `tempfile` 等で自動清掃され、リポジトリ内に不要な成果物を残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test`）
3. **次フェーズ（Phase 3）への引き継ぎ事項**（`NodService` の主要メソッドシグネチャ・状態管理上の注意点）
