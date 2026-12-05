# Phase 15: 選んだ行の場所をターミナルへ送る（設定・UI・README）

* **想定所要時間**: 約 15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/007_send_selection_to_terminal.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* `ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を使わないこと。新しい IPC コマンドを足さないこと。CSP を変えないこと。

## 参照ドキュメント

* 前提: Phase 14（仕様 008 の `settings.jsonc` とショートカットの集約）が完了していること。

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（`AppSettings`）
* `docs/design/03_architecture.md`
* `docs/specs/007_send_selection_to_terminal.md`

## 今回の実装タスク

1. **`settings.json`**（Core の `features/settings`）: `terminal: TerminalSettings { send_template }` を足し、既定値・欠損補完・不正なテンプレートの既定値への戻しを `sanitized` で行う（仕様 §3.3）。
2. **行の選択**（`ui/app.js` / `ui/style.css`）: ファイル表示と差分表示（Unified / Split）の行番号に、変更後・変更前の行番号をデータ属性で持たせ、クリック・Shift+クリックで範囲を選べるようにする。テキストの選択からも範囲を求める。選んだ行は見た目で分かるようにする。
3. **送る文字の組み立て**: 仕様 §3.1 の表と §3.2 の規則を純粋な関数にまとめる（テンプレートの置き換え・相対/絶対パス・`(at <短い SHA>)`・制御文字の拒否）。
4. **送る操作**: ツールバーの「Send to terminal」ボタン（アイコン・`aria-label`・`title`）と、Shortcuts 画面の `send_to_terminal`（仕様 008 で `settings.jsonc` の `shortcuts` に用意済み。既定 `Mod+Shift+KeyL`）。今のタブへ `term.paste(text)` で入れ、Enter は送らない。タブがない・シェルが動いていないときは案内を出す。ターミナルが隠れていれば表示してフォーカスを移す。別の worktree のタブなら絶対パスにして短く表示する。
5. **ドキュメント**:
   * `README.md` に使い方（選び方・ショートカット・送られる形・テンプレートの変え方の例 `@{path}#L{start}-{end} `）と、別のプロジェクトのファイルを頼むときにエージェントが許可を求めることがある点（例: Claude Code の `/add-dir`）、仕様 §5 の手動確認の手順を書く。
   * `docs/specs/007_send_selection_to_terminal.md` の `[自動テスト]` で検証できた項目を `- [x]` にする。

## テスト要件

* `terminal.send_template` の既定値・欠損補完・不正な値の戻し（Core の単体テスト）。
* `architecture.rs` が通ること（IPC の数が変わらない・`invoke` 名・生 HTML シンク禁止）。
* UI の操作は README の手動確認に書く。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
