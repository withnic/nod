# Phase 08: 表示系 UI（Git Annotate・Markdown 切替＆色分け・画像表示・gitignore 暗色表示）

* **想定所要時間**: 約 12〜15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/004_rich_review_and_multi_project.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* **XSS 防止（厳守）**: `ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を絶対に使用しないこと（`architecture.rs` で機械検査される）。すべての DOM 要素は `document.createElement` と `textContent` のみで構築すること。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/01_project_overview.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/specs/004_rich_review_and_multi_project.md`

## 前フェーズからの引き継ぎ

* Phase 07 で `get_file_blame`、`TreeEntry.is_ignored`、`FileContentResponse.image_data_url` が実装済みである。

## 今回の実装タスク

1. **Git Annotate (Blame) UI（`ui/index.html`, `ui/app.js`, `ui/style.css`）**:
   * ビューアツールバー（`.viewer-bar .toolbar`）に `Annotate` トグルボタン（`id="toggle-blame"`, `aria-pressed="false"`）を追加する（初期状態 OFF）。
   * ファイルプレビュー（All Files）および Diff ビュー（Changed Files の Unified / Split）の双方で利用可能にする。
   * OFF の間は `get_file_blame` を一切呼ばない（オンデマンド取得）。ON にしたとき、または ON のまま別ファイル/別スコープを開いたときにのみ `invoke('get_file_blame', { worktreeId, path, scope, targetRef })` を呼び出す。
   * 取得した `BlameLine[]` を 1-based 行番号でマップし、各行の左ガターに短縮 SHA・著者名・日付（`YYYY-MM-DD`）をコンパクトに表示し、`title` 属性にフル SHA とコミット要約（`summary`）を設定する。Diff ビューでは新側行番号（追加行・コンテキスト行）に対応する blame を表示する。
   * 同一ファイルの再描画時は取得済み blame をキャッシュして不要な IPC 呼び出しを避ける。

2. **Markdown ビュー切替 & ソース構文ハイライト（`ui/index.html`, `ui/app.js`, `ui/style.css`）**:
   * ビューアツールバーに Markdown 用セグメント切替（`id="md-modes"`: `Source` / `Preview` ボタン、`hidden` 初期状態）を追加し、`language === "markdown"` のファイル閲覧時のみ表示する。
   * **Source 表示（通常表示の構文ハイライト）**:
     * 純粋 JS の行・インライン Markdown トークナイザを実装し、各要素を専用 CSS クラスの `<span>` で描画する：
       * 見出し（`#`〜`######`）：見出しカラー＋太字
       * 太字（`**...**` / `__...__`）：`font-weight: 700` ＋ 橙色（例: `#f0a04b`）
       * 斜体（`*...*` / `_..._`）：`font-style: italic` ＋ アクセント色
       * 取り消し線（`~~...~~`）：`text-decoration: line-through` ＋ 暗色
       * インラインコード（`` `...` ``）：背景色付き等幅ハイライト
       * コードフェンス（` ``` ` 行およびブロック内）：コードブロック用色分け
       * 引用（`> `）、リスト記号（`- `, `* `, `1. `）、リンク（`[text](url)`）をそれぞれ色分け
     * 検索結果からの遷移時のハイライト（明るい緑の一致強調）と競合しないようにする。
   * **Preview 表示（安全な DOM レンダリング）**:
     * `document.createElement` + `textContent` のみで Markdown AST/ブロックを DOM 構築する。
     * 対応要素：見出し（`h1`〜`h6`）、段落（`p`）、太字（`strong`）、斜体（`em`）、取り消し線（`del`）、インラインコード（`code`）、フェンス付きコードブロック（`pre > code`）、引用（`blockquote`）、順序なしリスト（`ul > li`）、順序付きリスト（`ol > li`）、水平線（`hr`）、GFM テーブル（`table`）、リンク（`http://` / `https://` のみ安全にリンク表示し、`javascript:` 等の危険スキームはプレーンテキストにする）。

3. **画像プレビュー表示（`ui/app.js`, `ui/style.css`）**:
   * `read_worktree_file` の結果に `image_data_url` が含まれる場合、バイナリ警告ではなく画像プレビューコンテナを描画する。
   * `<img src="..." alt="...">` を中央表示（チェッカー背景・`max-width: 100%`・クリックで原寸/フィット切替）し、読み込み後に解像度（`naturalWidth × naturalHeight`）とファイルサイズを表示する。
   * 画像拡張子で `truncated === true` かつ `image_data_url == null` の場合は「5 MiB 上限超過のためプレビューを省略」メッセージを表示する。

4. **`.gitignore` 対象の暗色表示（`ui/app.js`, `ui/style.css`）**:
   * All Files ツリー描画時に `entry.is_ignored` が `true` のディレクトリ・ファイル要素へ `.is-ignored` クラスを付与する。
   * CSS で `.is-ignored` の文字色・アイコンのコントラスト・不透明度を下げ、通常の追跡対象ファイルと一目で区別できるようにする（選択時やホバー時の視認性は確保する）。

## テスト要件

* `ui/app.js` の全 `invoke(...)` 呼び出しが登録済み IPC コマンドと一致し、`innerHTML` 等の生 HTML シンクが存在しないことを `architecture.rs` で検証する。
* 既存の全テストがグリーンであること。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
