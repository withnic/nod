# Phase 20: Repository Root の UI（Worktrees 一覧・軽量モード・ルートのターミナル）

* **想定所要時間**: 約 20〜25 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/011_repository_root.md` に従って自律的に実装を完了させること。
* 実装を始める前に、仕様が前提とする今のコード（`ui/app.js` の `renderWorktrees` / `selectWorktree` / `refreshRepository` / `loadFiles` / `loadWorktreeFiles` / `openFile` / ターミナルの `openTab` / `startTab` / Shortcuts 画面の衝突判定・`ui/index.html`・`ui/style.css`）を読み、仕様と食い違う箇所は既存の構造・命名に合わせて実装し、`docs/design/` に反映すること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書き、外部ネットワーク通信を行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。`ui/*.js` で `innerHTML` 等を使わないこと。CSP を変えないこと。Node.js のビルドを持ち込まないこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（Repository Root IPC・PTY ターミナル IPC・PTY セッション状態遷移）
* `docs/design/03_architecture.md`（ファイル操作境界・PTY 終了・ADR `2026-12-09`）
* `docs/specs/011_repository_root.md`

## 今回の実装タスク

1. **選択の状態**（仕様 §3.5）: `{ kind: "worktree", id }` / `{ kind: "root", projectId }`。Repository Root を選んでいるとき `state.worktree = null`、`nod:worktree-changed` の `detail` に `root` を足す。`refreshRepository` で Repository Root の選択を保つ（プロジェクトが消えたら先頭の worktree を選ぶ）。
2. **Worktrees 一覧**: 各プロジェクトのグループの一番上に Repository Root の行（worktree と見分けられる表示、`title` は `root_dir`、進捗バーなし）。`Alt+0` で選択中のプロジェクトの Repository Root を選ぶ。Shortcuts 画面の衝突判定を `Digit[0-9]` にする。
3. **軽量モード**: Repository Root を選んでいる間は `list_worktree_diff` / `list_worktree_commits` / `list_worktree_tree` を呼ばない。Changed Files に「Repository Root has no diff.」、Worktree Files の見出しを「Repository Root」にして `get_root_workspace_summary` の `markdown_files` だけを並べ、上部に Terminal here / Open in editor / Open folder のボタン。ファイルは `read_root_markdown_file` で開き、ビューアの見出しに「Repository Root (read-only)」、Annotate・外部エディタで開く・Send to terminal を無効にする。履歴には積み、履歴から開くときは Repository Root を選び直す（そのプロジェクトがウィンドウから外れていればその項目を飛ばす）。検索の範囲「現在の worktree」は選べなくし、選ばれていれば「プロジェクト」にする。
4. **ターミナル**: `openTab` は選択に応じて `targetKind` / `targetId` を決める。Repository Root のタブ名は `<プロジェクト名>: Repository Root · <連番>`、`title` は `root_dir`。
5. **ドキュメント**: `README.md` に Repository Root・`Alt+0`・グレースフル終了の説明と手動確認の手順を足す。`docs/specs/011_repository_root.md` の `[自動テスト]` で検証できた項目を `- [x]` にする。

## テスト要件

* `architecture.rs` の `ui/app.js` の `invoke` 名と生 HTML シンク禁止の検査が通ること。
* UI の動きは仕様 §5 の `[手動確認]` の手順で確かめる。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
