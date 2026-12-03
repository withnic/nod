# Phase 2a: Infra 層 前半（セキュリティ・アトミック FS・Git・`viewed` 永続化・`SystemClock`）& セキュリティテスト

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

* Phase 1a・1b で Cargo workspace（`crates/nod-core`, `src-tauri`）、`crates/nod-core/clippy.toml`、`src-tauri/tests/architecture.rs`、および `nod-core` の全純粋ドメインモデル・ポートトレイト・ユースケースサービスが実装済みである。
* 業務判断は `nod-core` に置き、`src-tauri/src/infra/` は Core ポートトレイトを実装する受動的な I/O・OS 操作に徹すること。

## 今回の実装タスク

1. **システム時計（`src-tauri/src/infra/clock.rs`）**:
   * `std::time::SystemTime::now()` を用いて `nod_core::shared::clock::Clock` トレイトを実装する `SystemClock` を作成する。

2. **セキュリティ・ファイル基盤（`src-tauri/src/infra/`）**:
   * `path_guard.rs`:
     * パス正規化ヘルパーを実装する：`dunce::canonicalize` により Windows の `\\?\` プレフィックスを除去し、区切り文字を `/` に統一し、Windows ドライブ文字（`c:/...` 等）を大文字（`C:/...`）に揃え、ルート以外の末尾 `/` を除去する（`git worktree list --porcelain` 由来のパス・起動対象パス・`worktree_id` 算出入力もすべてこの正規化を経由すること）。
     * 対象 `worktree.path` と相対パスを受け取り、以下を `AppError::PathOutOfBounds` で即拒否する（構文検査は `nod_core::shared::rel_path` を再利用し重複実装しない。Infra 独自に加えるのはシンボリックリンク脱出の検査のみ）：
       * NUL 文字 `\0` を含むパス
       * 絶対パス・UNC パス・バックスラッシュ `\` 区切りを含むパス
       * パス要素単位（`Component::ParentDir`）での `..`（※ `foo..bar` 等の正当なファイル名は許可すること）
       * パス要素に `.git` または `.bare`（大文字小文字無視、および Windows の末尾ドット/空白トリム後の `.git.` / `.git ` / `.bare.` や 8.3 短縮名 `GIT~1` 等の別名を含む）を含むパス
       * `dunce::canonicalize`（未存在ファイル時は存在する最も近い親ディレクトリを解決して残余を結合）後に `worktree.path` の外へ出るシンボリックリンク脱出
   * `atomic_fs.rs`:
     * 親ディレクトリ自動作成 + 同一ディレクトリ内一時ファイル作成 + `sync_all()` + `rename()` によるアトミック書き込みを実装する（Windows 共有違反エラー時は短いバックオフで最大 3 回リトライ。リトライ間隔はテスト用に差し替えまたは極短値とする）。

3. **Git 実行エンジン（`src-tauri/src/infra/git_runner.rs`）**:
   * `nod_core` の同期トレイト `RepoGitPort` と `DiffGitPort`（いずれも `Send + Sync`）を 1 つの `GitRunner` で実装する。
   * `std::process::Command::new("git")` でシェルを介さず引数配列渡しで実行する（`git` 未インストール／起動不能時は `AppError::GitCommandFailed` 等の適切なエラーを返す）。
   * ユーザー・リポジトリ側の git 設定による出力破壊や任意フック実行を防ぐため、以下を常時付与する：
     * **共通環境変数**: `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`
     * **共通引数**: `-c core.quotepath=false -c diff.noprefix=false -c core.fsmonitor=false`
     * **`git status`**: 必ず `status --porcelain=v1 -z --untracked-files=all` を付与し、未追跡ディレクトリ配下のファイルも個別に展開する
     * **diff 系コマンド**: 必ず `--no-ext-diff --no-textconv --no-color -M` を付与する
     * **`git log` 系コマンド**: 必ず `--no-color` と NUL 区切りを明示した `--format` を付与する
   * `\r\n` → `\n` の LF 正規化は**メタデータ出力（`worktree list --porcelain`, `status`, `log`, `rev-parse`, `merge-base`, `for-each-ref`, `symbolic-ref`）に限定**し、`git show`（blob 本文）および `git diff`（差分本文）は生のバイト列のまま返すこと。
   * タイムアウト（デフォルト単発 5 秒・検索/ログ 10 秒、コンストラクタから任意の `Duration` を注入可能）を待機スレッド（`std::thread::spawn` + チャネル `recv_timeout` 等）で監視し、超過時は子プロセスを確実に `kill` + `wait` 回収して `AppError::Timeout` を返す。
   * リポジトリ検出（`.bare` / 通常 `.git`）、`worktree list --porcelain`、`status --porcelain=v1 -z --untracked-files=all`、`symbolic-ref` / ブランチ存在確認 / `for-each-ref`、`merge-base`、`rev-parse --verify <ref>^{commit}`、`log`（範囲・件数上限・`--reverse` を引数で受ける）、`diff`（比較元に空ツリーハッシュも渡せる）、`show` の**単純実行メソッドのみ**を提供する（デフォルトブランチのフォールバック順・50 件フォールバック・空ツリー比較への切替といった判定は Core の `RepoService` / `DiffService` が行い、Infra に書かない）。

4. **`viewed` 永続化リポジトリ（`src-tauri/src/infra/viewed_repo.rs`）**:
   * `nod_core` の `ViewedStore` トレイト（`load` / `save` のみ）を実装する。GC とロックによる更新の直列化は Core の `ViewedService` が担うため、Infra 側には GC・`RwLock` 等の状態キャッシュを持たない。
   * OS 標準データディレクトリ（macOS `~/Library/Application Support/nod/state/`、Windows `%LOCALAPPDATA%\nod\state\`、Linux `$XDG_DATA_HOME/nod/state/` または `~/.local/share/nod/state/`）を解決し、`<repo_root_sha256_16>.json` の読み書きを `atomic_fs` 経由で行う（テスト用に保存先ベースディレクトリを差し替え可能にすること）。
   * 読み込み時に JSON が破損しているか `version != 1` の場合は、破損ファイルを `<file>.bak` に退避（ベストエフォート）した上で空の状態から安全復旧すること。
   * ファイル未存在時は空ドキュメント（`version: 1`）を返す。

## テスト要件

* **セキュリティテスト（`src-tauri/tests/security_guard.rs`）**:
  * `..`（`Component::ParentDir`）、絶対パス、`\` 区切り、NUL 文字、`.git/config`、`.bare/config`、Windows 別名（`.git./config`, `.git /config`, `GIT~1/config`）、worktree 外を指すシンボリックリンク、未存在ファイル経由のシンボリックリンク脱出がすべて `AppError::PathOutOfBounds` で拒否されること
  * `foo..bar` のような `..` をファイル名に含む正当な相対パスが許可されること
  * `-` 始まりの Git ref 引数が `AppError::InvalidInput` で拒否されること
* **テスト用 Git 環境の隔離（共通ルール）**:
  * テストリポジトリを作成するヘルパーでは、開発者環境の git 設定（`commit.gpgsign`, `init.defaultBranch`, `user.name` 未設定, hooks 等）の影響を遮断するため、`GIT_CONFIG_GLOBAL` に一時空ファイルを指定し、`GIT_CONFIG_NOSYSTEM=1`、`GIT_AUTHOR_NAME` / `GIT_AUTHOR_EMAIL` / `GIT_COMMITTER_NAME` / `GIT_COMMITTER_EMAIL`（例示用の値: `"Test User"`, `"test@example.com"`）を設定し、`git init -b main`（bare 時は `git init --bare -b main`）を使用すること。
* **Infra 単体テスト（`git_runner`, `viewed_repo`, `atomic_fs`）**:
  * **git 設定耐性テスト**: テスト用リポジトリのローカル `.git/config` に `color.ui = always` および `diff.external`（ダミーコマンド等）を設定した状態でも、`git_runner` の diff / status / log パースおよび生バイト（`content_hash` / CRLF）が壊れないことを検証する。
  * **決定論的 Git タイムアウトテスト**: 不安定な 1ms タイムアウトではなく、**テスト用に stdin を `Stdio::piped()` で開いたまま保持するコマンド実行（例: `git cat-file --batch`）を注入**して確実にブロックさせ、100ms タイムアウトで `AppError::Timeout` が返り、子プロセスが `kill` + `wait` 回収されることを検証する（通常の `Stdio::null()` では即 EOF で終了してしまうため必ず `Stdio::piped()` を保持すること）。
  * `git` 実行バイナリが存在しない場合のエラー返却を検証する（テスト用プログラム名注入等で検証可能）。
  * `git show` / `git diff` で CRLF 本文が破壊されず生バイト保持されることを検証する。
  * `viewed_repo`（保存先は必ず `tempfile` の一時ディレクトリを注入し、実ユーザーデータディレクトリへ書き込まないこと）で破損 JSON / 非互換 `version` ファイルが `.bak` 退避されて空状態から復旧すること、`save` → `load` の往復で内容が一致すること、および `ViewedService` + `viewed_repo` + `FakeClock` を組み合わせた 7 日 GC の保存反映（**実時間を待たないこと**）を検証する。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、未解決時は `BLOCKED_REPORT.md` を出力して終了すること。テスト改ざん禁止。
* 一時テストディレクトリは `tempfile` 等で自動清掃され、リポジトリ内に不要な成果物を残さないこと。

## 完了時の出力

完了後、以下を簡潔に報告すること：
1. **変更・作成ファイル一覧**
2. **実行した検証コマンドと結果**（`fmt` / `clippy` / `test`）
3. **次フェーズ（Phase 2b）への引き継ぎ事項**（`path_guard`, `git_runner`, `viewed_repo`, `SystemClock` のコンストラクタ・注意点）
