# Phase 13: シングルインスタンス・複数ウィンドウ・ウィンドウの復元（Infra・IPC・UI・README）

* **想定所要時間**: 約 20〜25 分（新しいプラグインのクレートを初めてビルドするため、`clippy` と `test` のコンパイルが他のフェーズより長い。IPC のウィンドウ対応は、各コマンドで `WebviewWindow` のラベルを `NodService` に渡す機械的な変更に留め、それ以外の作り直しはしない）

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/006_cli_windows_and_version.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守すること。`ui/*.js` で `innerHTML` 等を使わないこと。CSP を変えないこと。
* 動いている nod に渡された要求でできるのは「パスを開く」だけにすること（仕様 §3.3・§4）。WebView から呼べる IPC を増やさないこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/01_project_overview.md`〜`03_architecture.md`
* `docs/specs/006_cli_windows_and_version.md`（§3.3・§3.4・§3.6・§5）
* （仕様 005 を実装済みの場合）`docs/specs/005_github_pull_requests.md` の `list_pull_requests` 等も、呼んだウィンドウのプロジェクトだけを対象にする。

## 前フェーズからの引き継ぎ

* Phase 12 で CLI の解析・`plan_open`・`projects.json` v2・Windows のコンソール出力ができている。

## 今回の実装タスク

1. **シングルインスタンス**（仕様 §3.3・§3.5）: `tauri-plugin-single-instance`（Tauri v2 用）を足し、2 つ目の nod は自分で解析・リポジトリの検証をしてから（エラーなら表示して `1`）、引数と作業ディレクトリを渡して終わる（`0`。渡せなかったときはプラグインが自分を 1 つ目として起動させるので、専用の終了コードは作らない）。受け取った nod は同じ解析・検証をして `plan_open` で開く。プラグインが Windows・macOS・Linux のどれかに対応していないことが分かった場合は、その OS では今と同じく別の nod を起動する動きにして、`docs/design/03_architecture.md` の ADR に書く。
2. **複数ウィンドウ**（仕様 §3.4）: ウィンドウのラベル `main` / `win-<連番>`、`capabilities/default.json` の `windows: ["main", "win-*"]`、`NodService` のウィンドウごとの状態（ラベルをキー）、IPC コマンドで `tauri::WebviewWindow` からラベルを得る、`nod:workspace-changed` の通知、`WindowEvent::Focused(true)` での最後にフォーカスしたウィンドウの更新、ウィンドウを閉じたときのそのウィンドウのターミナルの終了・回収。
3. **ウィンドウの保存と復元**（仕様 §3.6）: 起動時に保存したウィンドウを開き直し、`path` 付きの起動では復元してから `plan_open` で開く。最後以外のウィンドウを閉じたら保存から外し、終了時は開いているウィンドウを保存する。
4. **UI**: `nod:workspace-changed` を受けてワークスペースを取り直し、指定のプロジェクトを選ぶ。それ以外の UI の動きは変えない。
5. **Capabilities と `architecture.rs`**: `capabilities/default.json` に `core:event:allow-listen` / `core:event:allow-unlisten` の 2 つだけを足す（`nod:workspace-changed` を JS で受けるため。`core:event:default`・emit 系は足さない。仕様 §3.4）。`architecture.rs` の期待値（`windows: ["main", "win-*"]`、権限は `core:window:default` と上の 2 つだけ、プラグインに必要な最小権限があればそれ）を更新する。CSP と IPC 登録の検査は維持する。
6. **ドキュメント**:
   * `README.md` の Run の節に、`-e`（既定）/ `-a` / `-r` / `-n` の説明と例、複数ウィンドウと復元、Windows で `--version` を確実に読む方法（仕様 §3.7）を書き、仕様 §5 の手動確認の手順を足す。
   * `docs/specs/006_cli_windows_and_version.md` の `[自動テスト]` で検証できた項目を `- [x]` にする（`[手動確認]` は `- [ ]` のまま）。

## テスト要件

* 2 つのウィンドウの状態で、`get_workspace_context`・`remove_project`・`project:<id>` の検索・`worktree_id` の解決が呼んだウィンドウだけを対象にすること（Tauri のウィンドウを作らずに、`NodService` にラベルを渡して確かめる）。
* ウィンドウを閉じたとき、そのウィンドウのターミナルのセッションだけが終了・回収されること。
* 保存と復元（最後以外を閉じたら外れる、終了時は残る、開けないウィンドウは復元しない）。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
