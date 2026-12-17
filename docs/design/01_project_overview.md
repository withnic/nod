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
  4. GitHub の PR のレビュー状態・CI の結果をブラウザを開かずに確かめ、手元に worktree のない PR も同じ画面でレビューしたい。

## 2. 全体ワークフロー

1. ユーザーがターミナルから `nod [path...]`（未指定時は保存したウィンドウの復元、なければカレントディレクトリ）で起動する。nod がすでに動いていれば、新しい nod は引数を渡して終わり、動いている nod がパスを開く。既定（`-e`）はそのパスを開いているウィンドウを前に出し、なければ新しいウィンドウで開く。`-a` は最後にフォーカスしたウィンドウに足し、`-r` はその中身を入れ替え、`-n` は常に新しいウィンドウで開く。`--version` / `--help` は Windows のリリースビルドでも呼び出したターミナルに表示する。
2. `nod` が `.bare` リポジトリまたは通常 Git リポジトリを自動検出し、登録済み複数プロジェクト配下の全 `worktree` のブランチ名・未コミット変更件数（`dirty_count`）・`viewed` 進捗を一覧表示する。UI の追加ボタン（OS ネイティブフォルダ選択）からプロジェクトを追加・取り外しできる。
3. ユーザーは左ペイン（または `Alt+1..9`）で対象プロジェクト・worktree を切り替え、スコープ（`Uncommitted` / 個別コミット / 範囲指定）を選択して差分（Unified / Side-by-Side）や任意ファイル全文を確認する。必要に応じて `Annotate`（`git blame`）のオン／オフ切替、Markdown の `Source`（構文色分け）/ `Preview` 切替、画像プレビュー（JPG/PNG 等）を利用でき、Worktree Files ツリー（選択中の worktree の中身）では `.gitignore` 対象が暗く表示される。Project Files ツリーでは、プロジェクトの一番上（`.bare` の親）から全部の worktree と親フォルダのファイル（`AGENTS.md` など）を見渡せ、worktree の中のファイルはその worktree のファイルとして開ける。
4. 確認し終えたファイルに `viewed` をチェックする。ファイルが後から再編集されて内容ハッシュが変わった場合は自動的に `viewed` がリセット（Stale Reset）される。
5. 必要に応じて worktree 指定・プロジェクト指定・全プロジェクト横断のファイル名検索・コード全文検索（`Ctrl/Cmd+P`, `Ctrl/Cmd+Shift+F`、拡張子フィルタ・テストファイル含める/除外対応）、許可リスト内の外部エディタ起動、または worktree 連動統合ターミナル（クリップボード対応）でテスト実行・コミットを行う。
6. ログイン済みの GitHub CLI（`gh`）があれば、Pull Requests パネルで選択中プロジェクトの開いている PR の一覧（レビュー状態・CI の結果）を見られ、Worktrees 一覧の対応する worktree にもバッジが付く。手元に worktree のない PR を選ぶと、既存の worktree の隣に `pr/<番号>` ブランチの worktree として取り込んで選択する。取り込んだ PR は Update で最新の head を fast-forward で取り直せる。CI が実行中（`pending`）の PR があるプロジェクトでは、プロジェクトごとに設定した間隔（既定 3 分、`0` で無効）で自動ポーリングし、実行中の PR がなくなるか 1 時間経過すると自動停止する。
7. Worktrees 一覧の各プロジェクトの一番上にある Repository Root（`root_dir`）をクリックまたは `Alt+0` で選ぶと、差分・コミット一覧・worktree のツリーを取りに行かない軽量モードになり、`root_dir` 直下の `STATUS.md` / `HANDOFF.md` / `BASE.md` / `AGENTS.md` だけを読み取り専用で見られる。選んでいる間に開いた統合ターミナルのタブは `root_dir` を cwd にして起動し、エディタ・OS のファイラーでも `root_dir` を開ける。
8. 検索結果の一致箇所は明るい緑で表示する。開いたファイルや差分には履歴ボタンまたは変更可能なショートカットで戻れる。6 パネルの配置・初期表示、ドックの既定サイズ、プロジェクトパス表示バーは `settings.jsonc` で設定する。外枠アイコンでの表示切替とドックのドラッグ調整は現在のウィンドウに適用する。設定の保存・再読込で初期レイアウトを適用し、既存のパネル DOM とターミナルセッションを保持する。

## 3. スコープ定義

| 区分 | 項目 | 内容・仕様 |
| :---- | :---- | :---- |
| **In-Scope** | 基盤・起動・複数プロジェクト | Rust（Cargo workspace）+ Tauri v2 デスクトップアプリ。`nod [-e|-a|-r|-n] [path...]` CLI 起動（シングルインスタンスで 1 つの nod に集め、開くウィンドウを選ぶ）、ウィンドウごとのプロジェクトの一覧と終了時のウィンドウの復元、`.bare` / 通常リポジトリの自動検出と全 worktree 列挙、ネイティブフォルダ選択による複数プロジェクトの追加・取り外し・永続化。フロントエンド（`ui/`）は Node.js ビルド不要の Vanilla JS（ES2022）+ CSS + HTML。 |
| | 差分ビューア & コミット選択 & Annotate | `Uncommitted`（Staged / Unstaged / Untracked 統合）、`merge-base` からのコミット一覧、個別コミット／範囲指定 diff。Unified / Side-by-Side（Split）切替、キーワードハイライト、オンデマンド `git blame`（Annotate）オン／オフ表示、バイナリ安全スキップ、2MB 切り詰め。 |
| | `viewed` 進捗管理 | worktree・スコープ・パス・`content_hash` に紐づくローカル JSON アトミック永続化。再編集時の Stale Reset、7 日経過エントリの GC。 |
| | ファイル閲覧・Markdown・画像・高速検索 | Worktree Files（選択中の worktree）と Project Files（プロジェクトの一番上から全 worktree と親フォルダを見渡すツリー。worktree の外のファイルは読み取り専用）。全ファイルツリー閲覧（`.gitignore` 対象の暗色表示）・全文プレビュー・Markdown `Source`（構文色分け）/ `Preview`（DOM 安全レンダリング）切替・画像プレビュー（JPG/PNG/GIF/WebP、5MB 上限）。`ignore` クレートによる並列ファイル名検索・コード全文検索（単一 worktree / プロジェクト / 全プロジェクト横断、大文字小文字区別、正規表現、拡張子フィルタ、テストファイル含める/除外）。 |
| | 統合ターミナル | `portable-pty` によるクロスプラットフォーム対話シェル（macOS Unix PTY / Windows Win32 ConPTY / Linux Unix PTY）。複数タブ、リサイズ同期、worktree 切替時の cwd 追従、クリップボード（Windows `Ctrl+C`/`Ctrl+V`・右クリック・外部貼り付けアプリ対応）。フロントエンドは同梱の xterm.js で端末を描画する。タブ名の既定は Worktrees 一覧と同じ `プロジェクト名: ブランチ名` に連番を付けたもの（例: `nod: main · 1`）で、変更もでき、各タブのタイトル・閉じるボタン・端末背景を同系色で表示する。 |
| | 本体設定・UI | `settings.jsonc` による 4 つの独立パネル（プロジェクト/Worktree・Diff ファイル一覧・プロジェクトファイル一覧・統合ターミナル）とプロジェクトパス表示バーの上下左右配置・スロット並置（1 つ目/2 つ目、片方非表示時は自動詰め）・既定サイズ変更。外枠アクティビティバーのアイコンボタンで同じ側のパネルを中身維持のまま切替可能（上側のパネルのアイコンは専用の帯を作らず、左側のアイコン列の一番上に置く）。ヘッダーボタン（Shortcuts / Settings）と Refresh（Worktrees・Changed Files）のアイコン化。 |
| | GitHub PR 連携 | ログイン済みの `gh` CLI を Rust 側から起動して、開いている PR（最大 100 件）の一覧・レビュー状態・CI の結果を取得し、Pull Requests パネルと Worktrees 一覧のバッジに表示する。手元に worktree のない PR は `gh pr checkout --worktree` で既存の worktree の隣に取り込み、取り込んだ PR は fast-forward で更新できる。nod はトークンを持たず、`gh` がない・未ログインのときは外枠のアイコンを薄くしてパネルに案内を出す。`settings.jsonc` の `github.enabled`（既定オン）でオフにすると `gh` を呼ばない。PR の取得は起動時・パネルや Worktrees の Refresh・プロジェクト切替時などに加え、CI が実行中（`pending`）のプロジェクトでは `github.poll_interval_minutes`（既定 3 分）および `project_poll_intervals` で設定したプロジェクト別間隔で自動ポーリングし、完了または 60 分経過で停止する。PR 番号・CI のアイコンから `https://github.com/` の PR・CI のページだけを既定のブラウザで開ける。 |
| | worktree・ローカルブランチの片付け | Worktrees パネルの Clean up で、ウィンドウの各プロジェクトの worktree・worktree のないローカルブランチ・フォルダが消えた worktree の記録を一覧にし、既定ブランチにマージ済み・PR がマージ／クローズ済み・リモートのブランチが消えた・フォルダが消えたものに最初からチェックを入れる。既定ブランチ・`main`・`master`・`develop`・`settings.jsonc` の `worktree_cleanup.protected_branches` は保護して灰色で出し（選べない）、未コミットの変更・push していないコミット・lock があるものは選べない。Delete で Core が分類を取り直してから `git worktree remove`（`--force` なし）・`git branch -d`（squash マージを PR で確かめたときだけ `-D`）・`git worktree prune` を行う。ローカルの `main`・`master`・`develop`（と既定ブランチ）が追跡先より遅れていれば一番上に出し、ユーザーが選んだものを fast-forward だけで追跡先に合わせられる（`-d` がローカルの `main` と比べるため）。`Fetch` ボタンで `git fetch --all --prune` できる（仕様 012）。 |
| | 選んだ行をターミナルへ送る | ファイル表示・差分表示で選んだ行の場所（`パス:行`、コミット・範囲では `(at <短い SHA>)` 付き）を、ボタンか `Ctrl/Cmd+Shift+L` で統合ターミナルの今のタブの入力欄へ貼り付ける（Enter は送らない）。別の worktree のタブには絶対パスで送る。形は `settings.jsonc` の `terminal.send_template` で変えられる。制御文字を含むパスは送らない。 |
| | Repository Root と PTY の安全な終了 | Worktrees 一覧の各プロジェクトの一番上の Repository Root（`.bare` 構成・通常のリポジトリとも `root_dir`）。選択中は差分・コミット・worktree のツリーを取らず、許可した 4 つの Markdown だけを読み取り専用で表示する。`root_dir` を cwd にした統合ターミナル、エディタ・ファイラーでの `root_dir` の表示。ターミナルのタブを閉じるとき・ウィンドウを閉じるとき・終了時は、終了要求を送って猶予時間（既定 800ms、上限 1000ms）待ってから強制終了する。`STATUS.md` 等の生成・編集は `reifu` の責務で nod は行わない。 |
| | 外部エディタ起動 | 許可リスト制（`code` / `cursor` / `zed` の 3 種のみ）による検証済み絶対パスでの外部エディタ起動。 |
| | 将来拡張予約 | `LspLocation` / `LspServerConfig` / `LspManager` トレイトの型定義予約のみ（実プロセス起動なし）。 |
| | 対象環境 | macOS / Windows 11 / Linux（XDG 状態パス、`$SHELL` / `/bin/sh` フォールバック対応）。 |
| **Out-of-Scope** | やらないこと | LSP サーバーの実起動（定義ジャンプ・ホバー・補完・リファクタリング）、ステップ実行デバッガ、GitHub・リモートへの書き込み（PR へのコメント・レビュー送信、PR の作成・マージ・クローズ、リモートのブランチの削除）、未コミットの変更や push していないコミットがある worktree・ブランチの強制削除、自動での片付け・`fetch`、デスクトップ通知、独自プラグイン／マーケットプレイス、Node.js ビルドツールチェーン依存。 |

## 4. 非機能要件・受け入れ基準

* **性能**:
  * ウィンドウ起動から初期 worktree 一覧表示まで 300ms 以内を目標とする。
  * worktree 切替時の差分・検索応答は 100ms 以内を目標とする。
  * すべての読み取り系 Git サブプロセスに `GIT_OPTIONAL_LOCKS=0` と `-c core.quotepath=false` を付与し、裏で動作する AI エージェントの Git 操作と `index.lock` 競合を起こさない。
* **安全性・セキュリティ**:
  * Tauri v2 の Capabilities と CSP で不要なシステム API・外部ネットワーク通信を遮断する。外部と通信するのは、GitHub PR 連携のために Rust 側から起動する `gh` CLI だけとする（WebView からは通信しない）。
  * nod が Git に書き込むのは、PR の取り込み（`pr/<番号>` ブランチの worktree 作成）、取り込んだ PR の fast-forward 更新、仕様 012 の片付け操作、仕様 017 の worktree 指定の安全な push（`--force` なし）に限る。Git の書き込み時はフックと fsmonitor を無効にする。
  * すべてのファイル・ディレクトリ操作で `path_guard` により対象 `worktree.path` 配下（シンボリックリンク解決後）であることを厳密検証し、パストラバーサルを拒否する。
  * 外部エディタ起動は許可リスト制とし、任意コマンド実行（コマンドインジェクション）を防止する。
  * 統合ターミナルは起動時の `cwd` を検証済み `worktree.path`（Repository Root では検証済みの `root_dir`）に固定し、セッション終了時およびアプリ終了時（`RunEvent::Exit`）に、終了要求と猶予時間の待機を経て全子プロセスを確実に終了・回収する。
* **配布・実行形態**:
  * Node.js / npm なしで `cargo build` によりビルド可能な Rust + Tauri v2 ネイティブバイナリ。
  * Windows x64 では `build-windows.cmd` で、UI を埋め込んだ単体の `nod.exe` と NSIS セットアップを生成する。実行環境では Git と WebView2 Runtime を使う。NSIS セットアップはインストール先をユーザー環境変数 `PATH` へ自動登録し（アンインストール時に解除）、PowerShell 等からそのまま `nod` を起動できるようにする。
  * 設定（`settings.jsonc`、コメント可）・プロジェクトの一覧・`viewed` の記録は、インストーラー版の本体とは別の場所（Windows は `%APPDATA%\nod`）に置き、アンインストールしても残す。
  * Windows の引数なし起動では、カレントディレクトリからリポジトリを検出できず、利用可能な保存済みプロジェクトもない場合に、ネイティブのフォルダー選択を開く。
* **完了条件（受け入れ基準）**:
  - [ ] Cargo workspace 構成（`crates/nod-core` + `src-tauri`）で `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` がすべて通過する。
  - [ ] `crates/nod-core/clippy.toml` および `src-tauri/tests/architecture.rs` により 3 層アーキテクチャの依存方向が機械検査されている。
  - [ ] `.bare` リポジトリ + 複数 worktree 環境で、worktree 検出 → Uncommitted diff（Untracked 含む）→ `viewed` 永続化・Stale Reset → コミット履歴・範囲 diff → worktree 指定検索 → 外部エディタ検証（テスト用モック注入）→ PTY 対話実行の一連の動作が自動テストで検証されている。
  - [ ] パストラバーサル、シンボリックリンク脱出、未許可エディタ起動、バイナリ・巨大ファイル（2MB 超）が安全に拒否・保護される。
