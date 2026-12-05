# 01_project_overview — nod
<!-- reifu:preset=minimal -->

> 記入ガイド: 常に最新の全体像を保つ正本（`prompts/phase0.md` で初回作成し、機能追加時は `prompts/add_feature.md` で更新する）。

## 1. プロジェクト概要と目的

* **目的**: AI コーディングエージェント（Claude Code / Codex CLI / Gemini CLI / Antigravity 等）が並列で実装した `.bare` Git リポジトリ（および通常リポジトリ）配下の複数 `worktree` 差分を、人間が高速に精査・承認（nod＝うなずく・検収する）するための軽量ネイティブコードレビュー専用デスクトップエディタを提供する。
* **想定ユーザー / 利用環境**: 複数 worktree を並列運用するソフトウェア開発者。対象 OS は **macOS / Windows 11 / Linux**。
* **解決する課題**:
  1. 複数 worktree にまたがる AI の並列変更を、重い IDE を複数ウィンドウ立ち上げずに単一ウィンドウで瞬時に切り替えてレビューしたい。
  2. 未コミット差分（Untracked 含む）とブランチ分岐点（`merge-base`）からのコミット履歴差分を行き来しながら、ファイル単位のレビュー済み状態（`viewed`）と再編集時の自動リセットを確実に管理したい。
  3. レビューしながら選択中 worktree に連動する本物の対話ターミナルでテスト実行・AI CLI 確認・コミットまで完結させたい。

## 2. 全体ワークフロー

1. ユーザーがターミナルから `nod [path...]`（未指定時はカレントディレクトリ、または保存済みプロジェクト）で起動する。
2. `nod` が `.bare` リポジトリまたは通常 Git リポジトリを自動検出し、登録済み複数プロジェクト配下の全 `worktree` のブランチ名・未コミット変更件数（`dirty_count`）・`viewed` 進捗を一覧表示する。UI の追加ボタン（OS ネイティブフォルダ選択）からプロジェクトを追加・取り外しできる。
3. ユーザーは左ペイン（または `Alt+1..9`）で対象プロジェクト・worktree を切り替え、スコープ（`Uncommitted` / 個別コミット / 範囲指定）を選択して差分（Unified / Side-by-Side）や任意ファイル全文を確認する。必要に応じて `Annotate`（`git blame`）のオン／オフ切替、Markdown の `Source`（構文色分け）/ `Preview` 切替、画像プレビュー（JPG/PNG 等）を利用でき、All Files ツリーでは `.gitignore` 対象が暗く表示される。
4. 確認し終えたファイルに `viewed` をチェックする。ファイルが後から再編集されて内容ハッシュが変わった場合は自動的に `viewed` がリセット（Stale Reset）される。
5. 必要に応じて worktree 指定・プロジェクト指定・全プロジェクト横断のファイル名検索・コード全文検索（`Ctrl/Cmd+P`, `Ctrl/Cmd+Shift+F`、拡張子フィルタ・テストファイル含める/除外対応）、許可リスト内の外部エディタ起動、または worktree 連動統合ターミナル（クリップボード対応）でテスト実行・コミットを行う。
6. 検索結果の一致箇所は明るい緑で表示する。開いたファイルや差分には履歴ボタンまたは変更可能なショートカットで戻れる。4 パネルの配置・初期表示、ドックの既定サイズ、プロジェクトパス表示バーは `settings.json` で設定する。外枠アイコンでの表示切替とドックのドラッグ調整は現在のウィンドウに適用する。設定の保存・再読込で初期レイアウトを適用し、既存のパネル DOM とターミナルセッションを保持する。

## 3. スコープ定義

| 区分 | 項目 | 内容・仕様 |
| :---- | :---- | :---- |
| **In-Scope** | 基盤・起動・複数プロジェクト | Rust（Cargo workspace）+ Tauri v2 デスクトップアプリ。`nod [path...]` CLI 起動、`.bare` / 通常リポジトリの自動検出と全 worktree 列挙、ネイティブフォルダ選択による複数プロジェクトの追加・取り外し・永続化。フロントエンド（`ui/`）は Node.js ビルド不要の Vanilla JS（ES2022）+ CSS + HTML。 |
| | 差分ビューア & コミット選択 & Annotate | `Uncommitted`（Staged / Unstaged / Untracked 統合）、`merge-base` からのコミット一覧、個別コミット／範囲指定 diff。Unified / Side-by-Side（Split）切替、キーワードハイライト、オンデマンド `git blame`（Annotate）オン／オフ表示、バイナリ安全スキップ、2MB 切り詰め。 |
| | `viewed` 進捗管理 | worktree・スコープ・パス・`content_hash` に紐づくローカル JSON アトミック永続化。再編集時の Stale Reset、7 日経過エントリの GC。 |
| | ファイル閲覧・Markdown・画像・高速検索 | 全ファイルツリー閲覧（`.gitignore` 対象の暗色表示）・全文プレビュー・Markdown `Source`（構文色分け）/ `Preview`（DOM 安全レンダリング）切替・画像プレビュー（JPG/PNG/GIF/WebP、5MB 上限）。`ignore` クレートによる並列ファイル名検索・コード全文検索（単一 worktree / プロジェクト / 全プロジェクト横断、大文字小文字区別、正規表現、拡張子フィルタ、テストファイル含める/除外）。 |
| | 統合ターミナル | `portable-pty` によるクロスプラットフォーム対話シェル（macOS Unix PTY / Windows Win32 ConPTY / Linux Unix PTY）。複数タブ、リサイズ同期、worktree 切替時の cwd 追従、クリップボード（Windows `Ctrl+C`/`Ctrl+V`・右クリック・外部貼り付けアプリ対応）。フロントエンドは同梱の xterm.js で端末を描画する。タブ名の既定は Worktrees 一覧と同じ `プロジェクト名: ブランチ名` に連番を付けたもの（例: `nod: main · 1`）で、変更もでき、各タブのタイトル・閉じるボタン・端末背景を同系色で表示する。 |
| | 本体設定・UI | `settings.json` による 4 つの独立パネル（プロジェクト/Worktree・Diff ファイル一覧・プロジェクトファイル一覧・統合ターミナル）とプロジェクトパス表示バーの上下左右配置・スロット並置（1 つ目/2 つ目、片方非表示時は自動詰め）・既定サイズ変更。外枠アクティビティバーのアイコンボタンで同じ側のパネルを中身維持のまま切替可能（上側のパネルのアイコンは専用の帯を作らず、左側のアイコン列の一番上に置く）。ヘッダーボタン（Terminal / Shortcuts / Settings）と Refresh（Worktrees・Changed Files）のアイコン化。 |
| | 外部エディタ起動 | 許可リスト制（`code` / `cursor` / `zed` の 3 種のみ）による検証済み絶対パスでの外部エディタ起動。 |
| | 将来拡張予約 | `LspLocation` / `LspServerConfig` / `LspManager` トレイトの型定義予約のみ（実プロセス起動なし）。 |
| | 対象環境 | macOS / Windows 11 / Linux（XDG 状態パス、`$SHELL` / `/bin/sh` フォールバック対応）。 |
| **Out-of-Scope** | やらないこと | LSP サーバーの実起動（定義ジャンプ・ホバー・補完・リファクタリング）、ステップ実行デバッガ、GitHub PR API とのリモート同期、独自プラグイン／マーケットプレイス、Node.js ビルドツールチェーン依存。 |

## 4. 非機能要件・受け入れ基準

* **性能**:
  * ウィンドウ起動から初期 worktree 一覧表示まで 300ms 以内を目標とする。
  * worktree 切替時の差分・検索応答は 100ms 以内を目標とする。
  * すべての読み取り系 Git サブプロセスに `GIT_OPTIONAL_LOCKS=0` と `-c core.quotepath=false` を付与し、裏で動作する AI エージェントの Git 操作と `index.lock` 競合を起こさない。
* **安全性・セキュリティ**:
  * Tauri v2 の Capabilities と CSP で不要なシステム API・外部ネットワーク通信を遮断する。
  * すべてのファイル・ディレクトリ操作で `path_guard` により対象 `worktree.path` 配下（シンボリックリンク解決後）であることを厳密検証し、パストラバーサルを拒否する。
  * 外部エディタ起動は許可リスト制とし、任意コマンド実行（コマンドインジェクション）を防止する。
  * 統合ターミナルは起動時の `cwd` を検証済み `worktree.path` に固定し、セッション終了時およびアプリ終了時（`RunEvent::Exit`）に全子プロセスを確実に終了・回収する。
* **配布・実行形態**:
  * Node.js / npm なしで `cargo build` によりビルド可能な Rust + Tauri v2 ネイティブバイナリ。
  * Windows x64 では `build-windows.cmd` で、UI を埋め込んだ単体の `nod.exe` と NSIS セットアップを生成する。実行環境では Git と WebView2 Runtime を使う。
  * Windows の引数なし起動では、カレントディレクトリからリポジトリを検出できず、利用可能な保存済みプロジェクトもない場合に、ネイティブのフォルダー選択を開く。
* **完了条件（受け入れ基準）**:
  - [ ] Cargo workspace 構成（`crates/nod-core` + `src-tauri`）で `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` がすべて通過する。
  - [ ] `crates/nod-core/clippy.toml` および `src-tauri/tests/architecture.rs` により 3 層アーキテクチャの依存方向が機械検査されている。
  - [ ] `.bare` リポジトリ + 複数 worktree 環境で、worktree 検出 → Uncommitted diff（Untracked 含む）→ `viewed` 永続化・Stale Reset → コミット履歴・範囲 diff → worktree 指定検索 → 外部エディタ検証（テスト用モック注入）→ PTY 対話実行の一連の動作が自動テストで検証されている。
  - [ ] パストラバーサル、シンボリックリンク脱出、未許可エディタ起動、バイナリ・巨大ファイル（2MB 超）が安全に拒否・保護される。
