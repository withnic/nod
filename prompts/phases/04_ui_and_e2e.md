# Phase 4: WebView フロントエンド（`ui/`）& E2E ワークフロー検証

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

## 前フェーズからの引き継ぎ

* Phase 1〜3 で Rust バックエンド全体（`nod-core`, `infra/`, `app.rs`, `PtyManager`, Tauri v2 IPC コマンド・イベント、Capabilities/CSP、`nod [path]` CLI 起動）が完成・テスト通過済みである。
* 本フェーズでは Node.js ビルド不要の Vanilla JS フロントエンド（`ui/`）を完成させ、バックエンド全体を通した E2E ワークフローテストおよび MVP 受け入れチェックの最終確認を行う。

## 今回の実装タスク

1. **WebView フロントエンド（`ui/index.html`, `ui/style.css`, `ui/app.js`）**:
   * 外部 CDN・Node.js ビルドツールに一切依存しない Vanilla JS（ES2022）+ CSS + HTML で実装する。XSS 防止のため、ファイル内容・差分・コミットメッセージ・検索結果・ターミナル出力の DOM 描画には `textContent` / 安全なエスケープを使用し、生 HTML を `innerHTML` に流し込まないこと。
   * **3 ペイン構成**:
     * **左ペイン上（Worktree スイッチャー）**: 全 worktree のブランチ名・`dirty_count`・`viewed` 進捗バー・更新ボタンを表示し、クリックおよび `Alt+1..9` で即時切替。
     * **左ペイン中（スコープ＆コミットセレクタ）**: `Uncommitted` と `merge-base` 以降の個別コミット・範囲指定（`base..HEAD` 等）を切り替えるドロップダウン。
     * **左ペイン下（変更ファイル一覧 & 全ファイルツリー）**: タブで「Changed Files（`viewed` チェックボックス・一括 Viewed・Stale Reset 状態反映）」と「All Files（遅延展開ディレクトリツリー）」を切替。
     * **中央ペイン（差分＆ファイルビューア）**: Unified / Side-by-Side（Split）切替、行番号・追加/削除ハイライト、軽量キーワードシンタックス色分け、バイナリ・2MB 切り詰め警告バナー、許可リスト外部エディタ起動ボタン（VS Code / Cursor / Zed）。
     * **検索モーダル（`Ctrl/Cmd+P` ファイル検索、`Ctrl/Cmd+Shift+F` 全文検索）**: 対象 worktree セレクタ（現在 worktree / 全 worktree 横断）、大文字小文字区別・正規表現トグル、結果クリックでの対象 worktree 切替＋ファイル即時オープン。
     * **下部ペイン（worktree 連動統合ターミナル）**: 開閉トグル・ドラッグによる高さリサイズ・複数タブ対応。Vanilla JS 製の軽量ターミナル（基本 ANSI カラーコード変換・自動スクロール・キーボード入力送信・コンテナサイズに応じた `cols`/`rows` 計算と `pty_resize` 同期、worktree 切替時の新規タブ cwd 追従）。

2. **E2E 結合テスト（`src-tauri/tests/e2e_workflow.rs`）**:
   * 実 `.bare` リポジトリ + 複数 `worktree` フィクスチャ上で、以下のバックエンド一連のワークフローを一貫テストで検証する：
     1. リポジトリ検出・全 worktree 列挙
     2. `Uncommitted` diff（Untracked 含む）取得 → `viewed` 登録 → `viewed_count` 増加確認
     3. 対象ファイルを再編集 → 再取得時にハッシュ変化による Stale Reset（`viewed == false`）を検証
     4. コミット作成後、`merge-base` からのコミット履歴取得と個別コミット diff / 範囲 diff 検証
     5. worktree 指定検索および全 worktree 横断検索（`file` / `grep`）
     6. 対象 worktree の `cwd` での PTY 起動・コマンド実行・出力確認・終了回収

3. **ドキュメント最終同期と MVP チェックリスト確認**:
   * `README.md` にビルド・起動（`nod [path]`）・テスト・ショートカットキー一覧が最新構成で記載されていることを確認・更新する。
   * `docs/specs/001_initial_mvp.md` の全チェック項目が実装・テストされていることを突合確認し、完了した項目をチェック（`- [x]`）に更新する。

## テスト要件

* `src-tauri/tests/e2e_workflow.rs` を追加し、実時間を待たずに数秒以内で安定して通過させること。
* 既存の全テスト（`nod-core` 単体テスト、`architecture.rs`, `integration_git.rs`, `security_guard.rs`, `pty_manager` 単体テスト）がすべてグリーンであること。
* `ui/app.js` に構文エラーや未定義の IPC コマンド呼び出しがないことを精査すること（バックエンドの `#[tauri::command]` 名・引数キー名・イベント名と完全一致させること）。

## 完了条件（Exit Criteria）

* 以下のコマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
  * `cargo build --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* リポジトリ内に一時ファイルや不要な成果物を残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test` / `build`）
3. **MVP 受け入れ基準（`docs/specs/001_initial_mvp.md`）の達成状況サマリー**
4. **手動確認手順**（デスクトップウィンドウ起動・UI 操作・各 OS での実機確認項目）
