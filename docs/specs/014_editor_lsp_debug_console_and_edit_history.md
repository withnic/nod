# 014: nod 内ファイル編集・未保存ドラフト復元・LSP 連携・Debug Console・`.nod/` 手直し履歴

## 1. 背景・目的

レビュー中に見つけた小さな修正や手直しを外部エディタへ切り替えずに `nod` の中で直接編集・保存したい。また、保存せずにアプリを閉じた場合も未保存内容を失わず次回起動時に復元でき、一般的なエディタのように未保存状態（`●` / `Unsaved`）が一目で分かるようにしたい。
さらに、LSP（Language Server Protocol）に対応して言語サーバーを `nod` からダウンロード／導入できるようにし、LSP の診断エラーと該当箇所周辺コードを折りたたみ可能な Debug Console パネルに表示する。加えて、人間が `nod` で手直しした差分とメモを worktree 直下の `.nod/` に自動保存し、AI コーディングエージェントのコンテキストとして活用できるようにする。

---

## 2. スコープ定義

### In-Scope
1. **nod 内エディタ & 保存コマンド（Win / Mac 共通）**
   * Worktree ファイル（非バイナリ・非画像・2MB 以内）をビューア上部の **Edit** ボタンで編集モードに切替可能（Diff 表示中から押すと全文を開いて編集モードへ遷移）。
   * 共通ショートカット `Mod+KeyS`（Windows/Linux: `Ctrl+S`、macOS: `Cmd+S`、`settings.jsonc` / Shortcuts ダイアログで変更可能）および **Save** ボタンでアトミック保存（`path_guard` で worktree 配下・非シンボリックリンクを厳密検証）。
   * 行番号ガター・構文ハイライト・LSP エラー/警告ハイライト・Tab インデント・カーソル位置表示・Hover・`F12` 定義ジャンプ。
2. **未保存ドラフト永続化と未保存インジケータ**
   * 編集内容を `<data_dir>/nod/drafts/<repo_hash>.json` へ自動保存（デバウンス + ファイル/worktree 切替時 + ウィンドウ終了時フラッシュ）。30 日で自動 GC。
   * 未保存ファイルにはビューアヘッダー（`● <path>` + `Unsaved` バッジ）、ウィンドウタイトル（`● nod`）、Changed Files / Worktree Files の各行（`●` ドット）に未保存インジケータを表示。
   * 保存せず閉じて次回開いた場合、ドラフトを自動復元し、該当ファイルを開くと編集状態で再開できる。**Discard** で破棄可能。
3. **LSP 連携 & サーバーのダウンロード／導入**
   * stdio JSON-RPC 2.0（`Content-Length` フレーミング）LSP クライアントを Rust Infra（`infra/lsp_client.rs`）に実装。`initialize` / `didOpen` / `didChange` / `didSave` / `publishDiagnostics` / `definition` / `hover` / `shutdown` に対応。アプリ終了時に全子プロセスを回収。
   * ヘッダーの **LSP** ダイアログから、主要 4 言語サーバー（`rust-analyzer`, `typescript-language-server`, `gopls`, `pyright`）の導入状態確認（管理領域 / `PATH` / カスタム）・ダウンロード/導入・更新・アンインストール・再起動が可能。管理インストール先は `<data_dir>/nod/lsp/<server_id>/`。
   * `settings.jsonc` の `lsp.enabled` および `lsp.servers` でカスタム LSP サーバーの追加も可能。
4. **Debug Console パネル（LSP エラー＋周辺コード＋折りたたみ）**
   * 新規ドックパネル `debug_console`（既定: `bottom` スロット 2・初期非表示、アクティビティバーにエラー/警告件数バッジ付き）。
   * **Problems タブ**: LSP 診断をファイル・重要度・行順に `<details>` 折りたたみカードで表示。展開すると該当箇所周辺コード（前後 3 行＋行番号＋対象行ハイライト＋列位置キャレット）を表示し、`Jump to code` と `Send to terminal` を実行可能。`All / Errors / Warnings` フィルタと `Collapse all / Expand all` を備える。
   * **Logs タブ**: LSP サーバーのログ・stderr・エラーを時系列表示（詳細付きは折りたたみ）。
   * **AI Edits (`.nod/`) タブ**: 現在の worktree に記録された手動修正履歴を折りたたみ差分カードで閲覧でき、`.nod/edits/LATEST.md` のパスをワンクリックで統合ターミナルへ送信できる。
5. **AI コーディング向け手直し履歴（`<worktree>/.nod/`）**
   * `edit_history.enabled`（既定 `true`）のとき、`nod` で保存した変更差分と任意メモを worktree 直下の `.nod/` に自動保存する。
   * `.nod/.gitignore`（`*`）を自動作成し、`git status` や Changed Files を汚さない。
   * `.nod/edits/LATEST.md`（AI エージェントがそのまま読んで開発者の修正意図・好みを把握できる最新 30 件のサマリー）、`.nod/edits/<timestamp>_<slug>.md`（個別差分）、`.nod/edits/history.jsonl`（機械可読ログ）を生成する。

---

## 3. タスクチェックリスト

- [x] Core: `features/edit/`（ドラフト・統一差分生成・`.nod/` 履歴フォーマット）と `features/lsp/`（JSON-RPC フレーミング・URI 変換・診断周辺コード抽出・ビルトイン LSP カタログ）
- [x] Core: `features/settings/` に `shortcuts.save`・`layout.panels.debug_console`・`lsp`・`edit_history` を追加
- [x] Infra: `draft_repo.rs`・`file_editor.rs`・`lsp_installer.rs`・`lsp_client.rs` を実装
- [x] Presentation: `edit_cmds.rs`・`lsp_cmds.rs` の 15 IPC コマンドを登録し、`AppState::shutdown` に LSP 終了処理を追加
- [x] UI: インアプリコードエディタ・`Ctrl/Cmd+S` 保存・未保存ドラフト復元＆`●`インジケータ・Debug Console（折りたたみ＋周辺コード）・LSP 管理ダイアログを実装
- [x] テスト: `architecture.rs` 更新・単体テスト・結合テスト（ドラフト復元・`.nod/` 記録・Git 無視・トラバーサル拒否）
