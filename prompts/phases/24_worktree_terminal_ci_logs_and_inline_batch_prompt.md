# Phase 24: ワークツリー対応ターミナル送信・CI エラー抜粋＆失敗ジョブ Rerun・Diff インラインバッチプロンプト

* **レビュー**: full
* **テスト**: medium
* **想定所要時間**: 約 20 分

## 参照ドキュメント

* `CORE.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/specs/016_worktree_terminal_ci_logs_and_inline_batch_prompt.md`

## 完了条件（Exit Criteria）

* `node --check ui/app.js`、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --test architecture`、`cargo test -p nod-core`、`reifu scan .` がすべてエラー・警告なしで通過すること。
