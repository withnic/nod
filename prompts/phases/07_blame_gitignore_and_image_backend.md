# Phase 07: Git Annotate・gitignore 状態・画像表示・`settings.json`（Core・Infra・IPC）

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/004_rich_review_and_multi_project.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャ（Presentation → Core ← Infra）を厳守し、Core に I/O・OS 依存を持ち込まないこと。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/004_rich_review_and_multi_project.md`

## 今回の実装タスク

1. **Git Annotate (`git blame --porcelain`) の Core / Infra / IPC**:
   * Core（`crates/nod-core/src/features/diff/`）:
     * `BlameLine { line, sha, short_sha, author, authored_at, summary }` を定義する。
     * `git blame --porcelain` 出力パーサーを純粋関数で実装する（同一コミットが複数行に出現する場合のヘッダ省略［初回出現時の `author`, `author-time`, `summary` をキャッシュして再利用］、未コミット行 `0000000000000000000000000000000000000000` の `short_sha = "uncomm."` 処理、`shared::clock::unix_to_rfc3339` による日付整形）。
     * `DiffGitPort::blame(&self, worktree_path: &str, rel_path: &str, target_rev: Option<&str>) -> Result<Option<String>, AppError>` を追加する（対象ファイルが未追跡・未存在などで blame 不能な場合は `Ok(None)`）。
     * `DiffService::get_file_blame(&self, worktree_path, path, scope, target_ref) -> Result<Vec<BlameLine>, AppError>` を実装する（相対パス検証で違反時は `PathOutOfBounds` をそのまま返す。`commit` は単一 ref 検証＋`rev_parse_commit`、`range` は単一 ref または `split_once("..")` の `to` 側を単一 ref 検証＋`rev_parse_commit` で 40 桁 SHA 解決。バイナリ・2 MiB 超ファイルは `uncommitted` では作業ツリー経由、`commit`/`range` では `git show <sha>:<path>` の blob で判定して空配列を返す。未追跡・削除等で blame 不能時は空配列を返す）。
   * Infra（`src-tauri/src/infra/git_runner.rs`）:
     * `git blame --porcelain -- <path>` / `git blame --porcelain <sha> -- <path>` を実装する（`GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`, `-c core.quotepath=false`, ref `-` 始まり拒否, タイムアウト監視付き。未追跡・対象リビジョン不在の非ゼロ終了は `Ok(None)`、タイムアウトや不正 ref はエラーを返す）。
   * IPC: `get_file_blame(worktree_id, path, scope, target_ref)` を追加する。

2. **`.gitignore` 状態の付与（`TreeEntry.is_ignored`）**:
   * Core:
     * `TreeEntry` に `#[serde(default)] pub is_ignored: bool` を追加する。
     * `DiffGitPort::check_ignore(&self, worktree_path: &str, paths: &[String]) -> Result<Vec<String>, AppError>` を追加し、`DiffService::list_worktree_tree` 内で `self.fs.list_dir(...)` の結果に対して直下エントリの相対パス一覧（ディレクトリは末尾 `/` 付き）を `check_ignore` へ渡し、一致したエントリに `is_ignored = true` を付与する（エラー時は空集合にフォールバックし `WorktreeFs` へ Git 依存を持ち込まない）。
   * Infra（`src-tauri/src/infra/git_runner.rs`）:
     * `git check-ignore -z --stdin` を実装する（NUL 区切りでパスを stdin へ書き込んで即 close してからタイムアウト付き待機しパイプデッドロックを防止。終了コード 1［一致なし］は `Ok(vec![])` として扱う）。

3. **画像プレビュー対応（`FileContentResponse.image_data_url`）**:
   * Core（`crates/nod-core/src/features/diff/model.rs`, `service.rs`）:
     * `MAX_IMAGE_BYTES = 5 * 1024 * 1024`（5 MiB）を定義する。
     * `FileContentResponse` に `#[serde(default, skip_serializing_if = "Option::is_none")] pub image_data_url: Option<String>` を追加する。
     * 依存ゼロの純粋 Rust Base64 エンコーダと、拡張子（`jpg`/`jpeg`/`png`/`gif`/`webp`）＋マジックバイト検証（JPEG `FF D8 FF`, PNG `89 50 4E 47`, GIF `47 49 46 38`, WebP `RIFF....WEBP`）を実装する。
     * `DiffService::read_worktree_file`: 対象拡張子が画像の場合、最大 `MAX_IMAGE_BYTES` まで読み込み、サイズ超過なら `is_binary = true, truncated = true, image_data_url = None`、サイズ内かつマジックバイト一致なら `is_binary = true, truncated = false, image_data_url = Some("data:<mime>;base64,...")` を返す。

4. **`settings.json` 永続化・管理（`crates/nod-core/src/features/settings/`, `src-tauri/src/infra/settings_repo.rs`）**:
   * Core（`crates/nod-core/src/features/settings/`）:
     * `AppSettings`, `LayoutSettings`, `DocksSettings`, `DockSize`, `PanelsSettings`, `PanelLayout`, `DockPosition (Left | Right | Top | Bottom)`, `ProjectBarPosition (Top | Bottom | Left | Right | Hidden)`, `ProjectBarLayout` を定義する。
     * 4 つの独立パネル（`projects`, `diff_files`, `project_files`, `terminal`）それぞれに `position: DockPosition`, `slot: u8`（`1..=2`）, `visible: bool` を持たせる。既定値は `projects: (Left, 1, true)`, `diff_files: (Left, 2, true)`, `project_files: (Left, 2, false)`, `terminal: (Bottom, 1, false)`。
     * デフォルト値と正規化・範囲クランプ純粋関数 `AppSettings::sanitized(self) -> Self` を実装する：
       * `docks.left.size` / `right.size`: `180..=600`（既定 `300`）、`top.size` / `bottom.size`: `120..=700`（既定 `240` / `260`）、`project_bar.size`: `28..=320`（既定 `44`）。
       * 各パネルの `slot` を `1..=2` にクランプし、同じ `(position, slot)` に `visible == true` のパネルが複数ある場合は先頭（`projects` → `diff_files` → `project_files` → `terminal` の優先順）のみ `true`、残りを `false` に正規化する。
     * `SettingsStore` ポートトレイト（`load`, `save`, `settings_path`）と `SettingsService` を実装する。
   * Infra（`src-tauri/src/infra/settings_repo.rs`）:
     * `<app_data>/nod/settings.json` の読み込み（未存在時はデフォルト生成して保存）、`atomic_fs` によるアトミック書き込み、破損時 `.bak` 退避復旧を実装する（テスト用にベースディレクトリ注入可能）。`settings_path()` は `dunce::canonicalize` 等で `\\?\` プレフィックスを除去した正規化絶対パスを返すこと。
   * `EditorService::open_resolved_path(&self, abs_path: &str, editor: ExternalEditor) -> Result<(), AppError>` を Core に追加し、`build_launch`（許可リスト・`\\?\` 禁止・`cmd.exe` メタ文字拒否）を通してから `EditorPort::launch` を呼ぶ。`open_settings_in_editor` は `SettingsService` で `settings.json` の存在を保証したパスを取得し `EditorService::open_resolved_path` 経由で起動する。
   * IPC: `get_app_settings`, `save_app_settings`, `open_settings_in_editor(editor: ExternalEditor)` を追加する。
   * `src-tauri/src/lib.rs` および `src-tauri/tests/architecture.rs`: 新規 4 コマンド（累計 20 コマンド）に合わせて `all_ipc_commands_are_registered` と `frontend_invokes_only_registered_commands` の期待値を更新する。

## テスト要件

* **Core 単体テスト**:
  * `parse_blame_porcelain`: 複数コミット・ヘッダ省略行・未コミット行（40 桁 0）。
  * Base64 エンコーダ・画像マジックバイト検証（PNG/JPEG/GIF/WebP 正常、偽装拡張子拒否、5 MiB 超過時 `truncated = true`）。
  * `AppSettings` のデフォルト生成・欠損フィールド補完・範囲外数値クランプ・同一 `(position, slot)` 内での複数 `visible: true` 正規化。
* **Infra / 結合テスト**:
  * 実 Git リポジトリで `get_file_blame`（`uncommitted` / `commit` / `range`・未追跡/バイナリ時の空配列返却・`-` 始まり ref 拒否・`..` パストラバーサル拒否）。
  * `.gitignore` にパターンを書き、`list_worktree_tree` で無視対象ファイル・ディレクトリが `is_ignored = true`、非対象が `false` になること。
  * 一時 PNG / JPEG ファイルを `read_worktree_file` で読み込み、`data:image/png;base64,...` / `data:image/jpeg;base64,...` が返ること（および worktree 外 symlink 指定時は `PathOutOfBounds`）。
  * `SettingsRepo` の自動生成・保存・再読込・破損時 `.bak` 退避復旧（`tempfile` 使用）、および `open_settings_in_editor` のモック `EditorPort` 検証。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
