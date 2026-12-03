# Phase 4a: WebView フロントエンド 前半（Worktree・差分・ツリー・`viewed`・検索 UI）& E2E ワークフローテスト

* **想定所要時間**: 約 15〜20 分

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

* Phase 1a〜3 で Rust バックエンド全体（`nod-core`, `infra/`, `app.rs`, `PtyManager`, Tauri v2 IPC コマンド・イベント、Capabilities/CSP、`nod [path]` CLI 起動）が完成・テスト通過済みである。
* `tauri.conf.json` に `app.withGlobalTauri: true` が設定されているため、Vanilla JS から `window.__TAURI__.core.invoke` / `window.__TAURI__.event.listen` を直接呼び出せる。

## 今回の実装タスク

1. **WebView フロントエンド前半（`ui/index.html`, `ui/style.css`, `ui/app.js`）**:
   * 外部 CDN・Node.js ビルドツールに一切依存しない Vanilla JS（ES2022）+ CSS + HTML で実装する。
   * **XSS 防止**: ファイル内容・差分・コミットメッセージ・検索結果の DOM 描画には `textContent` / 安全なエスケープを使用し、生 HTML を `innerHTML` に流し込まないこと。
   * **レイアウト骨格（3 ペイン構成）**: 下部ターミナルペインのコンテナ・開閉ボタン・リサイズハンドル枠まで配置しておく（ターミナルの中身の実装は Phase 4b）。
   * **左ペイン上（Worktree スイッチャー）**: `get_repo_context()` で全 worktree を取得し、ブランチ名・`dirty_count`・`viewed` 進捗バー・更新ボタンを表示。クリックおよび `Alt+1..9` で即時切替。
   * **左ペイン中（スコープ＆コミットセレクタ）**: `Uncommitted` と `merge-base` 以降の個別コミット・範囲指定（`base_ref` = `from`, `target_ref` = `to`）を切り替えるドロップダウン。
   * **左ペイン下（変更ファイル一覧 & 全ファイルツリー）**: タブで「Changed Files（`viewed` チェックボックス・一括 Viewed・Stale Reset 状態反映・ステータスバッジ `M/A/D/R/C/T/U/?`）」と「All Files（遅延展開ディレクトリツリー）」を切替。
   * **中央ペイン（差分＆ファイルビューア）**: Unified / Side-by-Side（Split）切替、行番号・追加/削除ハイライト、軽量キーワードシンタックス色分け、バイナリ・2MB/1MB 切り詰め警告バナー、許可リスト外部エディタ起動ボタン（VS Code / Cursor / Zed）。
   * **検索モーダル（`Ctrl/Cmd+P` ファイル検索、`Ctrl/Cmd+Shift+F` 全文検索）**: 対象 worktree セレクタ（現在 worktree / 全 worktree 横断 `"all"`）、大文字小文字区別・正規表現トグル、結果クリックでの対象 worktree 切替＋ファイル即時オープン。

2. **E2E 結合テスト（`src-tauri/tests/e2e_workflow.rs`）**:
   * テスト用 Git フィクスチャ作成ヘルパーで開発者環境の git 設定を遮断（`GIT_CONFIG_GLOBAL` 空ファイル、`GIT_CONFIG_NOSYSTEM=1`、`GIT_AUTHOR_*` / `GIT_COMMITTER_*`、`git init --bare -b main`）し、`viewed` 保存先に一時ディレクトリを注入した上で、実 `.bare` リポジトリ + 複数 `worktree` フィクスチャ上で以下のバックエンド一連のワークフローを一貫テストで検証する：
     1. リポジトリ検出・全 worktree 列挙（`bare` エントリ除外確認）
     2. `Uncommitted` diff（Untracked 含む）取得 → `viewed` 登録 → `viewed_count` 増加確認
     3. 対象ファイルを再編集 → 再取得時にハッシュ変化による Stale Reset（`viewed == false`）を検証
     4. コミット作成後、`merge-base` からのコミット履歴取得と個別コミット diff（40 桁 SHA 正規化）/ 範囲 diff（`base_ref=from`, `target_ref=to`）検証
     5. worktree 指定検索および全 worktree 横断検索（`file` / `grep`）
     6. 外部エディタ起動検証（テスト用 `EditorPort` モックを注入し、`Code` / `Cursor` / `Zed` と検証済み絶対パスが渡ることを確認）
     7. 対象 worktree の `cwd` での PTY 起動（テストでは Unix `/bin/sh`・Windows `powershell.exe` を注入し開発者の `$SHELL` に依存しないこと）・コマンド実行・出力確認・終了回収

## テスト要件

* `src-tauri/tests/e2e_workflow.rs` を追加し、実時間を待たずに数秒以内で安定して通過させること。
* 既存の全テスト（`nod-core` 単体テスト、`architecture.rs`, `integration_git.rs`, `security_guard.rs`, `pty_manager` 単体テスト）がすべてグリーンであること。
* `ui/app.js` に構文エラーや未定義の IPC コマンド呼び出しがないことを精査すること（バックエンドの `#[tauri::command]` 名・引数キー名と完全一致させること。Tauri v2 の `invoke` 引数キーは Rust の snake_case 引数名が camelCase に変換されるため、`worktreeId` / `targetRef` / `baseRef` / `contentHash` / `sessionId` のように camelCase で渡すこと。一方、構造体引数の中身（`search_worktrees` の `query` 内 `worktree_id` / `case_sensitive` / `max_results` 等）は serde 定義どおり snake_case のまま）。
* `src-tauri/tests/architecture.rs` に以下の機械検査を追加する（Node.js なしで検出するため）：
  * `ui/app.js` 内の `invoke("<name>"` / `invoke('<name>'` のコマンド名がすべて 13 個の登録コマンドに含まれること
  * `ui/*.js` に `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` が含まれないこと（XSS 経路の禁止）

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
3. **次フェーズ（Phase 4b）への引き継ぎ事項**（`ui/` の状態管理・イベント連携ポイント・ターミナルペインの DOM フック）
