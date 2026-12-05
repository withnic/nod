# Phase 12: 起動オプションの解析・ウィンドウの選び方・`projects.json` v2・Windows のコンソール出力

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/006_cli_windows_and_version.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャ（Presentation → Core ← Infra）を厳守し、Core に I/O・OS 依存を持ち込まないこと。
* このフェーズではまだウィンドウを複数にしない（Phase 13 で行う）。今の 1 ウィンドウの動きを壊さないこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（§2.4、§5.2）
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/006_cli_windows_and_version.md`（§3.1・§3.2・§3.5・§3.6・§3.7）

## 今回の実装タスク

1. **CLI の解析**（仕様 §3.1）: `OpenMode`（`Existing` / `Add` / `Reuse` / `New`）と `Action::Open { mode, mode_given, paths }` を足し、`-e/--existing`・`-a/--add`・`-r/--reuse`・`-n/--new`・`--` を解析する。解析は純粋関数のまま（`clap` 等は足さない）。`USAGE` を仕様 §2 の表に更新する。今の段階では、どのモードでも今と同じく 1 つのウィンドウで開く（モードの反映は Phase 13）。
2. **ウィンドウの選び方**（仕様 §3.2）: Core に純粋関数 `plan_open(mode, roots, windows, last_focused) -> OpenPlan` を足す（置き場所は `features/repo` の中のウィンドウの規則として。`04_architecture_rules.md` に従う）。
3. **`projects.json` v2**（仕様 §3.6）: Core の `ProjectsState` に `windows: Vec<WindowEntry { projects: Vec<String>, active: Option<String> }>` を足して `version: 2` にし、`version: 1` からの読み替え（`projects` 全体を 1 つのウィンドウ）を純粋関数で行う。`projects_repo.rs` は読み書きと `.bak` のままで、業務判断を持たない。今の 1 ウィンドウの起動では、保存した最初のウィンドウのプロジェクトで開き、終了時にそのウィンドウを保存する。
4. **Windows のコンソール出力**（仕様 §3.7）: `src-tauri/src/infra/console.rs` に `attach_parent_console()` を足す（Windows のみ `kernel32` の `AttachConsole(ATTACH_PARENT_PROCESS)` を `extern "system"` で宣言して呼ぶ。他の OS は何もしない。クレートは足さない）。`main.rs` は `--help` / `--version`・引数エラー・リポジトリのエラーを出す直前にこれを呼ぶだけにする。`architecture.rs` の Presentation の直接 I/O 禁止に触れないようにする。
5. **終了コード**（仕様 §3.5）: 今の `0` / `1` / `2` を維持し、新しい引数エラー（重複・未知・連結）が `1` になること。

## テスト要件

* CLI の解析・`plan_open`・`projects.json` v2 と v1 からの読み替え・`.bak`（仕様 §5 の該当項目）。
* `attach_parent_console` は呼んでも落ちないこと（コンソールのないテスト環境でもエラーにならない）だけを確かめる。表示は手動確認に回す。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
