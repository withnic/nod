# Phase 4b: 統合ターミナル UI・ドキュメント同期・MVP 受け入れ最終確認

* **想定所要時間**: 約 10〜15 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/` の設計書に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/01_project_overview.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/design/04_architecture_rules.md`
* `docs/specs/001_initial_mvp.md`
* `docs/lessons/spec_review.md`

## 前フェーズからの引き継ぎ

* Phase 4a で Worktree スイッチャー・スコープ/コミットセレクタ・変更ファイル/全ファイルツリー・Unified/Split 差分ビューア・検索モーダル・外部エディタ起動ボタン・および `e2e_workflow.rs` が完成済みである。
* 本フェーズでは下部ペインの軽量統合ターミナル UI を完成させ、`README.md` と `docs/specs/001_initial_mvp.md` の最終突合を行う。

## 今回の実装タスク

1. **統合ターミナル UI（`ui/app.js`, `ui/style.css`, `ui/index.html`）**:
   * 外部依存なしの Vanilla JS で下部ペインの worktree 連動統合ターミナルを実装する（XSS 防止のため `textContent` / 安全な DOM ノード構築を使用し、生 HTML を `innerHTML` に流し込まないこと）。
   * **機能要件**:
     * 開閉トグル・ドラッグによる高さリサイズ・複数タブ（新規タブ作成・タブ切替・タブ閉じるで `pty_close` 呼び出し）。
     * `pty_spawn(worktree_id, cols, rows)` 呼び出し、および `window.__TAURI__.event.listen` で `pty-output://{session_id}` と `pty-exit://{session_id}` を購読（タブ終了時に確実に `unlisten` すること）。
     * `pty-output` チャンクはマルチバイト文字やエスケープシーケンスの途中で分割され得るため、セッションごとに `TextDecoder('utf-8')` を `decode(bytes, { stream: true })` で使い、末尾の未完了 ESC シーケンスは次チャンクまで保留してから解釈する。
     * 基本 ANSI SGR カラーコード（標準 8 色・太字・リセット）の安全な `<span>` 変換（`document.createElement` + `textContent`）、未対応の CSI / OSC シーケンスの読み捨て、自動スクロール、キーボード入力（通常文字・Enter・Backspace・Ctrl+C/D・矢印キー）の UTF-8 バイト配列変換と `pty_write` 送信。
     * コンテナサイズ変化に応じた `cols`/`rows` 計算と `pty_resize` 同期。
     * worktree 切替時の新規タブ `cwd` 追従（現在選択中 worktree で新規タブを開く）。

2. **ドキュメント最終同期（`README.md`）**:
   * `README.md` に以下が最新構成で記載されていることを確認・更新する：
     * Linux / macOS / Windows 11 のビルド前提（Linux の `libwebkit2gtk-4.1-dev` 等を含む）
     * ビルド・起動（`nod [path]`）・テスト実行手順
     * キーボードショートカット一覧（`Alt+1..9`, `Ctrl/Cmd+P`, `Ctrl/Cmd+Shift+F` 等）
     * **手動確認手順セクション**: 自動テスト対象外項目（UI 実機操作、`app.rs` の DI 配線薄さ確認、`RunEvent::Exit` での実プロセス終了確認、Windows リリースビルド（GUI サブシステム）時の `--help` / stderr 挙動の注意点）の確認手順。

3. **MVP チェックリスト最終突合（`docs/specs/001_initial_mvp.md`）**:
   * `docs/specs/001_initial_mvp.md` の全チェック項目を確認し、`[自動テスト]` で検証完了した項目をチェック（`- [x]`）に更新する（`[手動確認]` 項目は未実施のまま `- [ ]` とし、完了報告の手動確認手順へ明記する。なお `docs/lessons/spec_review.md` は参照のみで編集しない）。

## テスト要件

* `ui/app.js` に構文エラーや未定義の IPC コマンド・イベント名がないことを精査する（`pty_spawn`, `pty_write`, `pty_resize`, `pty_close`, `pty-output://{id}`, `pty-exit://{id}` の完全一致確認、引数キーは `sessionId` / `worktreeId` 等の camelCase）。Phase 4a で追加した `architecture.rs` の `invoke` 名検査・`innerHTML` 等禁止検査がターミナル UI 追加後も通ること。
* 既存の全テスト（`nod-core` 単体テスト、`architecture.rs`, `integration_git.rs`, `security_guard.rs`, `pty_manager` 単体テスト、`e2e_workflow.rs`）がすべてグリーンであること。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし、二重検査の `cargo build` / `cargo check` は回さない）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* リポジトリ内に一時ファイルや不要な成果物を残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test`）
3. **MVP 受け入れ基準（`docs/specs/001_initial_mvp.md`）の達成状況サマリー**
4. **手動確認手順**（デスクトップウィンドウ起動・UI 操作・`RunEvent::Exit` PTY 回収・Windows GUI サブシステム挙動確認）
