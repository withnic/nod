# Phase 09: 本体 UI（複数プロジェクト・`settings.json` レイアウト・アイコン化・ターミナルクリップボード・最終確認）

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/004_rich_review_and_multi_project.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* **XSS 防止（厳守）**: `ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を絶対に使用しないこと。SVG アイコンは `ui/index.html` に記述するか、`document.createElementNS('http://www.w3.org/2000/svg', ...)` で安全に構築すること。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/01_project_overview.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/specs/004_rich_review_and_multi_project.md`

## 前フェーズからの引き継ぎ

* Phase 05〜08 で複数プロジェクト Backend/IPC、検索フィルタ＆横断検索、`git blame` / `.gitignore` / 画像 / `settings.json` Backend/IPC、および表示系 UI が完成済みである。

## 今回の実装タスク

1. **複数プロジェクト切替・追加・取り外し UI（`ui/index.html`, `ui/app.js`, `ui/style.css`）**:
   * 起動時・Refresh 時に `get_workspace_context` を呼び出し、登録済み複数プロジェクトをサイドバーにグループ表示する（各プロジェクト見出しにプロジェクト名・取り外し `×` ボタン、配下にそのプロジェクトの worktree 一覧・`dirty_count`・`viewed` 進捗）。
   * サイドバーの Worktrees ヘッダーにプロジェクト追加ボタン（`id="add-project"`, `+` / Add）を配置し、`invoke('add_project_via_dialog')` でネイティブフォルダ選択ダイアログからプロジェクトを追加する。
   * プロジェクトの取り外しボタンで `invoke('remove_project', { projectId })` を呼び出し、一覧を再描画する（0 件時は「Add project」案内を表示）。
   * 選択中プロジェクトのパスをプロジェクトパス表示バーに表示し、別プロジェクトの worktree を選んだときに即座にプロジェクト表示・スコープ・差分・履歴が連動するようにする。

2. **独立 4 パネル化・外枠アクティビティバー切替・`settings.json` レイアウト適用（`ui/index.html`, `ui/app.js`, `ui/style.css`）**:
   * **パネルの独立化**: 従来の単一サイドバーとタブ（Changed Files / All Files）を分離し、以下の 4 つの独立パネル DOM コンテナとして構築する（中身を DOM ごと維持するため、切替や非表示時も要素を破棄せず `hidden` で制御する）：
     * `panel-projects`: プロジェクト・Worktree 一覧（追加 `+` / 取り外し `×` / Refresh）
     * `panel-diff-files`: Diff スコープ・コミット選択・Changed Files 一覧・`Mark all viewed`
     * `panel-project-files`: プロジェクトファイル一覧（All Files ツリー、`.gitignore` 暗色表示・展開状態・スクロール位置を維持）
     * `panel-terminal`: 統合ターミナル（複数タブ・PTY セッションを維持）
   * **4 辺ドック（`left` / `right` / `top` / `bottom`）と外枠アクティビティバー**:
     * ワークスペースの 4 辺それぞれに「外枠アイコンバー（アクティビティバー）」と「ドック領域（スロット 1・スロット 2 の 2 領域）」を配置する。
     * 各辺の外枠アイコンバーには、`settings.json` でその辺に割り当てられているパネルの SVG アイコンボタン（`aria-label`, `aria-pressed`, `title` 付き）だけを並べる（割り当て 0 件の辺は非表示）。
     * **同一 `(position, slot)` の切り替え式（デフォルト）**: 同じ辺・同じスロットに属するパネルのアイコンをクリックすると、そのスロット内の表示パネルが切り替わる（すでに表示中のパネルのアイコンを再クリックすると非表示になる）。切替・非表示にしてもパネルの DOM・展開状態・スクロール位置・ターミナルセッションは維持される。
     * **複数スロット並置（1 つ目 / 2 つ目）と片方非表示時の自動詰め**: 同じ辺の `slot: 1` と `slot: 2` にそれぞれ表示中パネルがある場合（例: 右 1 つ目に `diff_files`、右 2 つ目に `project_files`）、左右ドックは縦並び、上下ドックは横並びで同時表示する。片方のスロットに表示中パネルが無い場合は、そのスロット要素を `hidden` にし、残るもう片方が 1 つ目としてドック全体（100%）に自動で広がる。
     * 全スロット非表示の辺はドック領域自体を畳み、外枠アイコンバーのみを残す（アイコン押下で即復元）。
     * 各ドックにリサイズハンドルを備え、左右ドックは幅（`ew-resize`）・上下ドックは高さ（`ns-resize`）をドラッグ調整し、ターミナル表示中は FitAddon へリサイズ同期する。
   * **プロジェクトパス表示バー（`project_bar`）**: `top` / `bottom` / `left` / `right` / `hidden` の位置とサイズを `settings.json` から反映する。
   * **設定ダイアログ（`id="settings-dialog"`）**:
     * 4 パネル（`projects`, `diff_files`, `project_files`, `terminal`）それぞれの配置側（`left`/`right`/`top`/`bottom`）・スロット（`1`/`2`）・初期表示、各ドックの既定サイズ、プロジェクトパス表示バーの位置とサイズを編集・保存（`save_app_settings`）できる。
     * `Open settings.json` ボタン（許可リスト内外部エディタで `invoke('open_settings_in_editor', { editor })`）および `Reload settings.json` ボタン（外部編集を即再読込・反映）を備える。

3. **ヘッダーボタンのアイコン化（`ui/index.html`, `ui/style.css`）**:
   * `Terminal` ボタン（`#terminal-toggle`）、`Shortcuts` ボタン（`#open-shortcuts`）、新規 `Settings` ボタン（`#open-settings`）をインライン SVG アイコンボタン化する。
   * 各ボタンに `aria-label` と `title`（ツールチップ）を設定し、キーボードフォーカスとアクティブ状態（`aria-expanded="true"` 等）が視覚的に分かるスタイルを整える。

4. **統合ターミナルのクリップボード対応（`ui/app.js`）**:
   * Windows の通常のコピー/ペースト（`Ctrl+C` / `Ctrl+V`）および **Hex 等のクリップボード貼り付け型外部入力アプリ** が確実に動作するよう、xterm.js のイベント処理を改善する：
     * クリップボード書き込みヘルパー：`navigator.clipboard.writeText(text)` を試行し、失敗時は隠し `<textarea>` + `document.execCommand('copy')` にフォールバックする。
     * テキスト送信ヘルパー：ペースト文字列を UTF-8 バイト配列へ変換してセッションの書き込みキュー経由で `pty_write` する（直前の二重送信を防ぐため短時間デデュープまたはイベント由来判定を行う）。
     * `term.attachCustomKeyEventHandler`:
       * `keydown` で選択テキストありの `Ctrl+C`（Windows/Linux）または `Ctrl+Shift+C` / `Cmd+C`（macOS）：選択テキストをコピーして `return false`。選択テキストなしの `Ctrl+C` は `return true` で通常の `\x03`（SIGINT）を PTY へ送る。
       * `Ctrl+V`（Windows/Linux）・`Cmd+V`（macOS）：xterm.js が `\x16` を PTY へ送らないよう `return false` を返す（`event.preventDefault()` は呼ばないことでブラウザ標準の `paste` イベントを発火させる）。`Ctrl+Shift+V` は `event.preventDefault()` して `navigator.clipboard.readText()` で取得した文字列を PTY へ送信し `return false`。
     * ターミナルコンテナの `paste` イベントリスナーを **capture フェーズ（`{ capture: true }`）** で登録し、`event.preventDefault()` と `event.stopPropagation()` で xterm.js 内部の `paste` ハンドラによる二重送信を抑止した上で、`event.clipboardData?.getData('text/plain')` を取得して PTY へ直接送信する（これにより `Ctrl+V` だけでなく Hex 等の外部アプリからのペースト入力も重複なく確実に届く）。
     * ターミナル要素の `contextmenu`（右クリック）で `event.preventDefault()` し、選択テキストがあればコピーして選択解除、未選択であれば `navigator.clipboard.readText()` で取得した文字列を PTY へ送信する。

5. **ドキュメント・仕様チェックリスト最終突合**:
   * `docs/specs/004_rich_review_and_multi_project.md` の受け入れ基準チェックリストを確認し、`[自動テスト]` で検証完了した項目を `- [x]` に更新する（`[手動確認]` 項目は `- [ ]` のまま残し、完了報告に手動確認手順を明記する）。
   * `README.md` に新機能（複数プロジェクト・`settings.json`・Annotate・Markdown 切替・検索フィルタ・ターミナルクリップボード）の簡潔な説明と手動確認手順を追記する。

## テスト要件

* `src-tauri/tests/architecture.rs` の全検査（IPC コマンド 20 個の登録一致、`ui/app.js` の全 `invoke` 一致、生 HTML シンク禁止、CSP 維持、3 層依存）がすべて通ること。
* ワークスペース全体の単体・結合・セキュリティ・E2E テストがすべてグリーンであること。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
* リポジトリ内に一時ファイルや不要な成果物を残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test`）
3. **仕様書（`docs/specs/004_rich_review_and_multi_project.md`）の達成状況サマリー**
4. **手動確認手順**（複数プロジェクト追加/取り外し、`diff_files` と `project_files` の独立パネル表示・外枠アイコンボタンによる中身維持切替、`settings.json` での右 1 つ目/右 2 つ目並置および片方非表示時の自動詰め、上下左右レイアウト変更、Annotate 切替、Markdown Source/Preview 切替、画像表示、gitignore 暗色表示、アイコンボタン、Windows ターミナルの `Ctrl+C`/`Ctrl+V`/右クリック/Hex 入力）
