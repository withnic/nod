# Phase 19: worktree の片付け — Worktrees パネルの Clean up モード

* **想定所要時間**: 約 15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/011_worktree_cleanup.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* `ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を使わないこと。CSP・Capabilities・IPC コマンド数（29 個）を変えないこと。Rust 側は変えない（UI から呼べない不具合が見つかったときだけ、最小の修正をする）。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/01_project_overview.md`〜`03_architecture.md`
* `docs/specs/011_worktree_cleanup.md`（§3.7・§3.8・§5 の手動確認）

## 今回の実装タスク

1. **`ui/index.html`**: Worktrees パネルのヘッダーの Refresh の隣に Clean up のアイコンボタン（ほうき、`aria-label` / `title` 付き）と、片付けモードの操作帯（`Fetch`・`Select default`・`Clear`・`Delete (N)`・`Cancel`）と確認ダイアログを足す。
2. **`ui/app.js`**: 仕様 §3.7 の片付けモードを実装する。
   * ウィンドウの各プロジェクトに `list_cleanup_candidates` を呼んで一覧を作り、`Selectable` はチェックボックス（初期値は `selected_by_default`）、`Blocked` は無効のチェックボックスと理由、`Protected` は鍵の印で出す。基準のタグと `PR #N open` の印、先頭が PR と違う merged / closed の PR の印（仕様 §3.7）を出す。
   * 各プロジェクトの一番上に、遅れているローカルのベースブランチ（`base_branches`）をチェックボックス付きで出し（`Updatable` は初期値 `selected_by_default`、`Diverged` / `Dirty` は無効と理由）、`Update` でチェックしたものを `update_base_branches` に渡して（一覧で見た `tip` / `upstream_tip` 付き）、結果を出してから一覧を出し直す。
   * `Fetch` は `fetch: true` で呼び直し、同じ候補のチェックを残す。`fetch` の失敗・`github` が使えないことを一言出す。
   * `Delete (N)` は確認ダイアログ（消すものの一覧・「nod のターミナルのタブは閉じます」・「リモートのブランチは消しません」・`Updatable` のベースブランチが残っていれば先に Update する案内）→ 消す worktree のターミナルのタブを `pty_close` → プロジェクトごとに `delete_cleanup_items`（`Worktree` の対象には一覧で見たブランチ名を `branch` に入れる。200 件を超えたら `StaleWorktrees` を含む最初の呼び出しから 200 件ずつ）→ 結果を行に出す（`detail` は仕様 §3.7 のとおり短い説明に置き換える）→ `get_workspace_context` で更新し、選択中の worktree を消したときは別の worktree を選ぶ。
   * 削除中はボタンを無効にする。`Cancel` か Clean up ボタンで通常の表示に戻る。片付けモードの間は、既存の一覧の更新（フォーカス・`nod:workspace-changed`・CI ポーリング）で片付けの一覧とチェックを上書きしない。
3. **`ui/style.css`**: 片付けモードの行・タグ・鍵の印・無効の行の見た目を、既存の Worktrees 一覧と同じ系統で足す。
4. **ドキュメント**: `README.md` に Clean up の使い方（既定のチェックの基準・保護ブランチ・`worktree_cleanup.protected_branches`・リモートは消さないこと）を簡潔に足す。

## テスト要件

* `cargo test --workspace` の `architecture.rs`（`invoke` 名の登録確認・`innerHTML` などの不使用）が通ること。
* UI の操作は仕様 §5 の `[手動確認]` で確かめる。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
