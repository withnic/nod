# Phase 06: 検索フィルタ（拡張子・テスト除外）と複数プロジェクト横断検索

* **想定所要時間**: 約 12〜15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/004_rich_review_and_multi_project.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、UI では `innerHTML` 等の生 HTML シンクを使用しないこと。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/004_rich_review_and_multi_project.md`

## 前フェーズからの引き継ぎ

* Phase 05 で複数プロジェクト管理（`WorkspaceContext`, `ProjectContext`, `WorktreeInfo.project_id/project_name`）が実装済みである。

## 今回の実装タスク

1. **Core 検索モデル・フィルタロジック（`crates/nod-core/src/features/search/`）**:
   * `SearchQuery` に以下を追加する（既存 JSON 互換のため `serde(default)` を付与）：
     * `#[serde(default)] pub extensions: Vec<String>`
     * `#[serde(default = "default_true")] pub include_tests: bool`
   * `SearchMatch` に `#[serde(default)] pub project_id: String` と `#[serde(default)] pub project_name: String` を追加する。
   * `SearchTarget` に `pub project_id: String` と `pub project_name: String` を追加する。
   * 拡張子正規化（トリム・先頭 `.` 除去・ASCII 小文字化・空要素除去・重複排除）およびファイルパスに対する拡張子一致判定を Core の純粋関数として実装し、`SearchRequest` へ格納する。
   * 言語別テストファイル判定の純粋関数 `is_test_file(rel_path: &str) -> bool` を Core に実装する：
     * Go: `*_test.go`
     * Python: `test_*.py`, `*_test.py`
     * JS / TS: `*.test.{js,jsx,ts,tsx,mjs,cjs}`, `*.spec.{js,jsx,ts,tsx,mjs,cjs}`, パス要素 `__tests__`
     * Rust: `*_test.rs`, パス要素 `tests` 配下の `.rs`
     * Java / Kotlin: `*test.java`, `*tests.java`, `*test.kt`, `*tests.kt`
     * Ruby: `*_spec.rb`, `*_test.rb`
     * C# / PHP: `*test.cs`, `*tests.cs`, `*test.php`
   * `SearchRequest::matches_path_filters(&self, rel_path: &str) -> bool` を提供し、拡張子フィルタと `include_tests` を一貫して判定できるようにする。
   * プロジェクト指定スコープの定数 `PROJECT_SCOPE_PREFIX = "project:"` を定義する。

2. **Infra 検索実装と `app.rs` 連携（`src-tauri/src/infra/searcher.rs`, `src-tauri/src/app.rs`）**:
   * `searcher.rs`: ファイル名検索（`SearchMode::File`）・全文検索（`SearchMode::Grep`）の双方で `request.matches_path_filters(&rel_path)` を適用する。
   * `app.rs` の `search_worktrees`:
     * `query.worktree_id == "all"`: 登録済み全プロジェクトの全 worktree を対象とする（登録プロジェクト 0 件時は空配列 `Ok(vec![])`）。
     * `query.worktree_id` が `"project:<project_id>"`: 該当プロジェクトの全 worktree を対象とする（未存在プロジェクトは `AppError::NotFound`）。
     * それ以外: 登録済み全プロジェクトから該当 `worktree_id` を解決する。
     * 各 `SearchTarget` に `project_id` / `project_name` を詰めて `SearchService` へ渡す。

3. **UI 検索ダイアログの拡張（`ui/index.html`, `ui/app.js`, `ui/style.css`）**:
   * 検索ダイアログ（`#search`）のオプション欄に以下を追加する：
     * 拡張子フィルタ入力欄（例: `<input id="search-extensions" type="text" placeholder="Extensions (e.g. .go, .py, .md)">`）
     * テストファイルチェックボックス（`<label><input id="include-tests" type="checkbox" checked> Include test files</label>`）
   * 検索対象セレクト（`#search-worktree`）に、現在の Worktree・現在のプロジェクトの全 Worktree（`project:<id>`）・全プロジェクトの全 Worktree（`all`）を選択肢として表示する。
   * 入力された拡張子文字列をカンマまたは空白で分割して `query.extensions` に渡し、`#include-tests` の状態を `query.include_tests` に渡す。
   * 検索結果一覧に `project_name`（複数プロジェクト時）と `worktree_name` を表示し、クリック時に対象プロジェクト・worktree へ切り替えてファイル（および該当行）を開く。

## テスト要件

* **Core 単体テスト**:
  * 拡張子正規化（`".GO"`, `"py"`, `" .md "`, `""` 等）と一致判定。
  * `is_test_file`: Go (`foo_test.go` vs `foo.go`), Python (`test_foo.py`, `foo_test.py` vs `foo.py`), JS/TS (`a.test.ts`, `a.spec.jsx`, `src/__tests__/a.js`), Rust (`tests/it.rs`, `a_test.rs` vs `src/main.rs`), Java/Kotlin/Ruby/C#/PHP の正例・負例。
* **結合テスト（`src-tauri/tests/`）**:
  * 2 つの一時リポジトリそれぞれに `.go` / `_test.go` / `.py` / `test_*.py` / `.md` を配置し、拡張子絞り込み、`include_tests = false/true`、`worktree_id` 指定 / `project:<id>` 指定（未存在 ID は `AppError::NotFound`） / `"all"` 横断検索を File モード・Grep モードの双方で検証する。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
