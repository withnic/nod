# Phase 18b: PTY のグレースフル終了

* **想定所要時間**: 約 20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/011_repository_root.md` に従って自律的に実装を完了させること。
* 実装を始める前に、仕様が前提とする今のコード（`src-tauri/src/infra/pty_manager.rs`・`src-tauri/src/lib.rs` の `RunEvent::Exit` とウィンドウ破棄・`crates/nod-core/src/features/terminal`）を読み、仕様と食い違う箇所は既存の構造・命名に合わせて実装し、`docs/design/` に反映すること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書き、外部ネットワーク通信を行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。並行処理を変えるフェーズなので、登録簿のロックの中で待機しないこと（他のセッションの入出力を止めない）。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（Repository Root IPC・PTY ターミナル IPC・PTY セッション状態遷移）
* `docs/design/03_architecture.md`（ファイル操作境界・PTY 終了・ADR `2026-12-09`）
* `docs/specs/011_repository_root.md`

## 今回の実装タスク

1. **Core `features/terminal`**: `DEFAULT_GRACEFUL_CLOSE_MS = 800`・`MAX_GRACEFUL_CLOSE_MS = 1000`・`clamp_close_timeout(Option<u64>) -> u64`（仕様 §3.1）。
2. **Infra `pty_manager.rs`**（仕様 §3.4）:
   * セッションを「終了中」にして `pty_write` / `pty_resize` を `NotFound` にする → 終了要求 → 猶予時間まで `try_wait` → 残れば `kill` + `wait` → 終了通知は最大 1 回。
   * Unix: `MasterPty::process_group_leader()` の前面グループがシェルと違えば `SIGTERM`、シェルへ `SIGHUP`（`libc` を `cfg(unix)` の依存に足す）。Windows: 書き込み口と `MasterPty` を落として `ClosePseudoConsole` を呼ばせる。`portable-pty` が別の参照を持っていて `ClosePseudoConsole` が呼ばれない場合は、その原因と採った対処を `docs/design/03_architecture.md` の ADR に書く。シェルへ `exit` を書き込む方式は使わない。
   * `close(owner, id, timeout_ms)`、`close_window`・`close_all` は全セッションに先に終了要求を送り、1 つの猶予時間を共有して待つ。待ち方（時計・スリープ間隔）は差し替えられるようにする。
3. **呼び出し側**: 既存の `pty_close` コマンドは引数 `timeout_ms: Option<u64>` を足して `clamp_close_timeout` を通す（UI からは省略で既定値）。`RunEvent::Exit` とウィンドウ破棄は既定の猶予時間で閉じる。

## テスト要件

* 仕様 §5 の `clamp_close_timeout` と PTY のグレースフル終了の `[自動テスト]`。終了要求を無視するシェル（Unix: `trap '' HUP TERM; while :; do sleep 1; done` 相当を `/bin/sh` で）は猶予時間を 50ms 程度にして強制終了まで確かめ、実時間で 1 秒以上待つテストを作らない。
* 既存の PTY のテスト（冪等な `pty_close`、終了通知 1 回、上限 16）がそのまま通ること。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 並行処理を変えるため、仕上げに `cargo test --workspace` で PTY のテストを 2 回続けて回し、不安定でないことを確かめる。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
