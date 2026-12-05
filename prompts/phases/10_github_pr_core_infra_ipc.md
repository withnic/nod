# Phase 10: GitHub PR 連携（Core・Infra・IPC・`settings.json`）

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/005_github_pull_requests.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャ（Presentation → Core ← Infra）を厳守し、Core に I/O・OS 依存を持ち込まないこと。
* **テストで本物の `gh` やネットワークを使わないこと。** `gh` を使う箇所は偽の `GhPort` または注入したプログラムで確かめる。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/02_data_modeling.md`（§2.5 GitHub PR IPC、§2.6）
* `docs/design/03_architecture.md`（GitHub CLI 実行境界）
* `docs/design/04_architecture_rules.md`
* `docs/specs/005_github_pull_requests.md`（§3.1〜§3.3、§3.5）

## 今回の実装タスク

1. **Core（`crates/nod-core/src/features/github/`）**:
   * `model.rs`: `GithubStatus` / `ReviewDecision` / `CiState` / `PullRequestSummary` / `PullRequestListResponse` / `PullRequestCheckoutResult` と `GhOutcome<T>`（仕様 §3.1）。
   * 純粋関数: `gh pr list` / `gh pr view` の JSON 解析、CI の結果の集約、CI のページの選択（`ci_url`）、開く URL の検証、レビュー状態の変換、手元の worktree との突き合わせ、取り込み先のパスの決定、`pr/<番号>` ブランチ名の生成と解析。
   * `port.rs`: `GhPort`（`list_open_prs` / `view_pr` / `path_exists` / `checkout_into_worktree` / `update_worktree`）と `BrowserPort`（`open`）。いずれも同期・`Send + Sync`。
   * `service.rs`: `GithubService`（`list_pull_requests` / `checkout_pull_request` / `update_pull_request_worktree` / `open_github_url`）。`RepoService` から worktree 一覧を受け取る（依存は `github` → `repo` の一方向。`repo` から `github` を参照しない）。
   * `features/mod.rs` に登録する。
2. **Infra（`src-tauri/src/infra/gh_runner.rs`）**:
   * `GhRunner::new(program)` で実行するプログラムを注入できる `GhPort` 実装。既定は `PATH` 上の `gh`（Windows は `gh.exe` のみ）。
   * 環境変数の組み立てを純粋関数にする（プロンプト無効・更新通知無効・色なし・`GIT_TERMINAL_PROMPT=0`・`GIT_DIR` 等の除去・`GIT_CONFIG_COUNT` によるフック/fsmonitor 無効。フック用の空ディレクトリは呼び出しごとの一時ディレクトリ）。
   * 結果の分類（`GhNotFound` / 終了コード 4 の `NotAuthenticated` / `NotGithubRepo` / stderr を載せない `GitCommandFailed` と分類 `not_fast_forward` / `branch_exists` / `unknown_flag` / `other`）。
   * タイムアウト（`pr list` / `pr view` 20 秒、`pr checkout` 120 秒。値は注入可能にし、超過時は `kill` + `wait` して `Timeout`）。既存の `git_runner.rs` の待機スレッドの仕組みを流用してよい。
   * 取り込み失敗時、その呼び出しで新しく作られたパスだけを `git worktree remove --force` で、新しく作られた `pr/<番号>` ブランチだけを `git branch -D` で片付ける（実行前に有無を記録する。仕様 §3.2）。フック用の一時ディレクトリは呼び出しの後に消す。
   * `browser_opener.rs` の子プロセスは待たずに返し、別スレッドで `wait` して回収する。
3. **Infra（`src-tauri/src/infra/browser_opener.rs`）**: `BrowserPort` 実装。起動するプログラムを注入でき、既定は Windows `rundll32.exe url.dll,FileProtocolHandler <url>`・macOS `/usr/bin/open <url>`・Linux `xdg-open <url>`（シェルを通さず、待たない）。`https://github.com/` で始まらない URL は Infra でも拒否する。
4. **Composition Root・IPC**:
   * `src-tauri/src/app.rs` で `GithubService` に `GhRunner`・`BrowserOpener`・`RepoService` を注入する（配線のみ）。
   * `src-tauri/src/commands/` に `list_pull_requests` / `checkout_pull_request` / `update_pull_request_worktree` / `open_github_url` を足し（`spawn_blocking`、未登録 ID は `NotFound`）、`lib.rs` の `generate_handler!` に登録する（計 24 個）。
   * `src-tauri/tests/architecture.rs` の登録コマンド数・コマンド名の期待値を更新する。
5. **`settings.json`（`crates/nod-core/src/features/settings/`）**:
   * `panels.pull_requests` を足す（既定 `(Left, 1, false)`、欠損時は既定値で補う、同じ場所で複数 visible のときの優先順の最後）。
   * トップレベルに `github: GithubSettings { enabled: bool }` を足す（既定 `true`、欠損時は既定値で補う）。
6. **ドキュメント**: 実装中に判明した `gh` の挙動・制約があれば `docs/design/03_architecture.md` の ADR に簡潔に足す。

## テスト要件

* **Core 単体テスト**（仕様 §5 の Core の項目すべて）: JSON 解析・CI 集約・CI のページの選択・URL の検証・突き合わせ・取り込み先のパス、偽の `GhPort` での 3 つのサービス関数の正常系と拒否。
* **Infra テスト**:
  * 環境変数の組み立て。
  * 注入したプログラムでの分類とタイムアウト。偽の `gh` は OS ごとに用意しやすいものを使う（例: テスト内で作る小さなスクリプト、またはテスト用のバイナリ。Windows では `.cmd` を使わない方針なので、`cargo` のテスト用バイナリや既存のコマンドに引数を渡して特定の終了コードを返させる等で代替してよい）。存在しないプログラム名で `GhNotFound` を確かめる。
  * 取り込み失敗時の片付け（作られたパスと `pr/<番号>` ブランチは消える、前から存在したパス・ブランチは残る）。一時リポジトリは既存のテスト用 Git 環境の隔離（`GIT_CONFIG_GLOBAL`・`GIT_CONFIG_NOSYSTEM=1` 等）を使う。
  * ブラウザの起動引数（注入したプログラムに URL が 1 つの引数で渡ること）と、`https://github.com/` 以外の拒否。本物のブラウザは起動しない。
* **設定**: `pull_requests` の既定値・欠損補完・優先順の正規化、`github.enabled` の既定値・欠損補完（古い `settings.json` がそのまま読めること）。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* `docs/specs/005_github_pull_requests.md` の Core・Infra・設定の `[自動テスト]` 項目に対応するテストがある。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
