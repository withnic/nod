# Spec & Design Review Lessons — nod

仕様・設計・フェーズ分割レビューから抽出した、今後も再現性のあるプロジェクト固有のルール。

## アーキテクチャ・3 層規約

* `src-tauri/src/app.rs` と `crates/nod-core` の責務分担 → 業務判断（`viewed_count` 集計・Stale Reset 突合・Range diff 組立・コミット 50 件フォールバック等）は Core の `features/*/service.rs` に置き、I/O は Core 定義の最小ポートトレイト経由で受け取り、`app.rs` は薄い DI 配線のみに留める（`src-tauri` 側は `nod-core/clippy.toml` の検査対象外であり、第 4 層化を防ぐため）。
* OS 依存の存在確認（`pwsh.exe` 有無）・環境変数（`$SHELL`）・OS 判定・現在時刻取得 → すべて Infra（`pty_manager.rs`, `infra/clock.rs` の `SystemClock`）で行い、Core へは純粋な値（`OsKind`・`shell_env: Option<String>`・`has_pwsh: bool`・`Clock` トレイト）のみを渡す。`clippy.toml` に `std::env::var` 等も禁止登録する（Core への I/O・環境依存混入を防ぎ全 OS 分岐を任意 OS で単体テストするため）。
* Core ポートの同期設計と機能間依存 → Core は `tokio` を依存に含めず全ポートを同期トレイト（`Send + Sync`）とし、`git_runner` は `std::process::Command` + 待機スレッドでタイムアウト実装、Tauri IPC コマンド層で `spawn_blocking` する。Core 内の機能間依存は `repo` → `diff` → `viewed` の一方向のみとし、先行フェーズで未実装機能に依存しないようタスクを配置する（`block_on` panic・トレイト作り直し・循環依存を防ぐため）。
* 機能間の共有物の置き場所 → Git ポートは機能別（`RepoGitPort` / `DiffGitPort`、Infra の `GitRunner` が両方実装）に分け、`blame`・`check-ignore` も `DiffGitPort` に置いて `WorktreeFs` は純粋な FS 操作のみに保つ。ref 検証は利用者の `diff` に、相対パス構文検証は `shared/rel_path.rs`（viewed・diff・Infra `path_guard` 共用）に置き、`worktree_id` 解決は `RepoService::resolve_worktree` に一本化して下流サービスへ解決済み `WorktreeInfo` を渡す（循環依存と Infra 間の不要な結合を防ぐため）。
* リポジトリ単位の Git ポートを使う新しいサービス → `GitRunner` は `Project` ごとに `git_dir` で作られるため、そのポートを持つ Core サービスも `Project` に持たせ（直列化の `Mutex` もそこに置く）、IPC は既存と同じくウィンドウのラベルと `resolve_project(label, project_id)` で対象を引く（全プロジェクト共有のサービスに単一ポートを渡す設計の破綻と、ほかのウィンドウのプロジェクトへの操作を防ぐため）。
* 並行 IPC と永続状態の更新 → `spawn_blocking` で並列実行される `set_file_viewed` の「読み込み → 変更 → GC → 保存」は Core の `ViewedService` が `std::sync::Mutex` で直列化し、`ViewedStore`（Infra）は load/save と `.bak` 退避のみにする（更新消失と GC という業務判断の Infra 漏れを防ぐため）。

## セキュリティ境界

* WebView からのリポジトリ取得・追加 IPC → 引数に任意ディスクパス文字列を取らず、CLI 起動引数または OS ネイティブフォルダ選択ダイアログ（`rfd`）経由に限定する（WebView 側から任意ディスクパスを開ける境界突破を防ぐため）。
* `path_guard`・検索・ツリー閲覧・差分の境界制御 → 相対パスは `Component::ParentDir`（要素単位の `..`、`foo..bar` は許可）・`\` 区切り・`.git` / `.bare` 要素（大小文字無視・Windows の `.git.` / `.git ` / `GIT~1` 別名含む）を拒否する。`searcher` とツリー表示は `follow_links(false)` を明示し、差分・ハッシュ算出では `symlink_metadata` + `read_link` でリンクをたどらずリンク先パス文字列を内容とする（worktree 外 symlink があっても `list_worktree_diff` 全体は失敗させず外部中身も読まない。`read_worktree_file` 直接指定時のみ `PathOutOfBounds` で個別拒否）。
* 外部エディタ起動 → 許可リストを `Code` / `Cursor` / `Zed` の 3 種に全設計書で統一し、検証済み絶対パス（`\\?\` なし）のみを渡す。`settings.json` のような worktree 外ファイルを開く場合も存在保証＋`dunce::canonicalize` のうえで必ず Core の `EditorService`（`build_launch`）を通し、Windows の `.cmd` 脆弱性（CVE-2024-24576）対策（`rust-version = "1.77.2"` 以上、`PATH` 上の `.exe` 優先/`.cmd` 限定、`cmd.exe` メタ文字拒否）と `EditorPort` モックテストを維持する（任意コマンド実行と検証迂回を防ぐため）。
* nod が Git に書き込む操作（`gh pr checkout --worktree` 等）の失敗時の片付け → 実行前にパスと `refs/heads/<ブランチ>` の有無を記録し、この呼び出しで作られたものだけを `git worktree remove --force` / `git branch -D` で消す。前からあったものは消さず、衝突は分類（`branch_exists` 等）して UI で対処を案内する。`gh` の子の `git` には `GIT_CONFIG_COUNT` で `core.hooksPath=<空の一時ディレクトリ>`・`core.fsmonitor=false` を渡し、一時ディレクトリは呼び出し後に消す（取り残したブランチで再試行が失敗し続けるのと、PR 側のフック実行を防ぐため）。
* Git サブプロセス実行時の設定遮断 → 共通で `GIT_OPTIONAL_LOCKS=0`・`GIT_TERMINAL_PROMPT=0`・`-c core.quotepath=false -c diff.noprefix=false -c core.fsmonitor=false` を付与し、`status` に `--untracked-files=all`（Untracked 上限 1000 件）、diff 系に `--no-ext-diff --no-textconv --no-color -M`、`log` に `--no-color` と NUL 区切り `--format` を明示する。`git check-ignore -z --stdin` は stdin へ書き込み後に即 close してからタイムアウト待機し終了コード 1（一致なし）を空配列扱いする（設定による出力破壊・パイプデッドロック・誤エラー化を防ぐため）。

## ドメイン仕様・出力契約

* 保存先の移行（`data_local_dir` → `config_dir` / `data_dir` 等） → 新しい場所の一時的な名前（`*.migrating`）へコピーし終えてから `rename` し、その後で古い方を消す。「新しい場所にあれば何もしない」規則と組み合わせるため、途中で失敗しても本来の名前のものを残さず、次の起動で残った一時ファイルを消してやり直す。移行のテストは権限に頼らず同名ファイルを置くなどで失敗を再現する（途中までのコピーが正本になって `viewed` やプロジェクト一覧が永久に欠けるのを防ぐため）。
* Core の応答と UI の状態 → 選択中の worktree の強調のような UI 側の状態は Core の応答に「ヒント」フィールドとして持たせず、UI が ID を比べて決める。新しい Core の関数は置き場所（純粋関数は `repo`、FS ポートと読み取り上限を持つものは `DiffService`）を仕様で 1 つに決める（「どちらでもよい」による実装ブレを防ぐため）。
* Git 出力の LF 正規化 → `\r\n` → `\n` の正規化はメタデータ出力（`porcelain`, `status`, `log`, `rev-parse` 等）に限定し、`git show`（blob）と `git diff`（差分本文）は生バイト列のまま扱う（CRLF 変更の消失や `content_hash` 不一致を防ぐため）。
* Diff スコープと `viewed` キーの正規化 → `Range` は `base_ref=from`, `target_ref=to` を個別検証した上で 40 桁 SHA に解決し、`Commit` は 40 桁 SHA、`Range` は `<from_sha>..<to_sha>` で正規化して保持・検証する（`..` 禁止ルールとの矛盾や相対 ref 移動時のキーずれを防ぐため）。
* `content_hash` の取得元 → `uncommitted` は作業ツリーのバイト列（symlink はリンク先文字列）、`commit` / `range` は `git show <to_sha>:<path>` の blob 生バイト列とスコープごとに固定し、`set_file_viewed` も `worktree_id` 実在・`path` 構文を検証する（作業ツリーとコミット内容の取り違えによる誤 Stale Reset と任意キー注入を防ぐため）。
* Git 状態コードとエッジケース → `FileStatus` は `M/A/D/R/C/T/U/Untracked` を網羅し、`-z` 形式の Rename/Copy 複数フィールド、HEAD 未作成時の空ツリー比較、`worktree list --porcelain` の `bare` エントリ除外を仕様・テストに含める（リベース競合中や空リポジトリでのパース失敗を防ぐため）。
* Windows パス正規化と `worktree_id` → Infra で `dunce::canonicalize`（`\\?\` 除去）＋`/` 統一＋ドライブ文字大文字統一を行い、Core の `worktree_id` 計算は正規化済み文字列のみを入力とする（`std::fs::canonicalize` と `git worktree list` の表記ゆれによる ID 不一致やエディタ起動失敗を防ぐため）。
* 境界条件・異常系の明文化 → GC 境界（`>= 604_800`、`updated_at_unix` は `viewed=true` 設定時のみ更新し参照時は延長しない）、`SearchMatch.line_text` 上限（512 文字 UTF-8 境界切り詰め）、`cols`/`rows` クランプ（`1..=1000`）、PTY 同時上限（16）・`pty_close` 冪等性・`pty-exit` 最大 1 回発火、破損 `viewed` JSON の `.bak` 退避復旧、`viewed=false` 時のエントリ削除を曖昧さなく 1 通りに定義する（実装ブレ・巨大 IPC 応答・競合バグを防ぐため）。
* コミット一覧・隠しファイル・`.gitignore`・`blame` の端ケース → コミット一覧は `origin/<branch>` 優先で `merge-base` を計算し `git log --reverse`（古い順）で返し、`merge-base == HEAD` または未解決時は直近 50 件 `--reverse` フォールバック、空リポジトリは `[]`。検索は `hidden(false)`（`.github/` 含む）・`git_ignore(true)`、ツリー表示は `.git`/`.bare`/symlink 以外の全エントリに統一する。`get_file_blame` のバイナリ・サイズ上限判定は `uncommitted` では作業ツリー、`commit`/`range` では `git show <sha>:<path>` の blob を使う（過去コミットにのみ存在する削除済みファイルで誤って空配列になるのを防ぐため）。

* Git の削除操作（worktree・ブランチの片付け） → 削除可否は IPC の引数を信じず Core が分類を取り直して決め、対象には一覧で見た識別（worktree のブランチ名など）を持たせて違えば `changed` で飛ばす。`git branch -d` は追跡先か実行場所の `HEAD`（bare なら `.bare` の `HEAD`）としか比べないので、分類（`origin/main` 基準）と食い違ったときは `-D` の条件を広げず、遅れているローカルのベースブランチ（`main` 等）を fast-forward で合わせる手段を用意し、`-D` は squash マージを PR で確かめて先頭を再確認したときだけにする（ユーザーが決めた安全策を保ったまま、マージ済みが消せない問題を解くため）。
* ブランチの新しさ・マージ済みの判定 → reflog の件数は使わない（`.bare` から `worktree add -b` で作ったブランチは作成が記録されず、`gc` で古い記録も消える）。自分のコミットがないことはコミットグラフ（既定ブランチの first-parent の履歴の上に先頭があるか）で判定する（bare 構成で誤判定するのを防ぐため）。
* PR の状態をローカルブランチの判断（既定のチェック・`unpushed` の免除・`-D`）に使う → PR の `headRefOid` がブランチの先頭と同じときだけにし、違えば表示だけにする（PR の後に足したコミットや、同じ名前を使い回した新しい作業を「マージ済み」として消す候補にしないため）。
* Core ポートの命名 → 同じ Infra 型（`GitRunner` 等）が実装する別のポートと同名で戻り値の違うメソッドを作らない（両方のトレイトを import した呼び出しが曖昧になりコンパイルできないため）。

## Tauri v2 ビルド・フェーズ計画・検証

* Tauri v2 + Vanilla JS 最小ビルド構成 → Phase 1 から `src-tauri/icons/`（PNG/ICO）、`identifier`、`app.withGlobalTauri: true`、Capabilities の最小権限（`core:window:default` が基本。`core:event:default` 等の包括権限は含めない）、`[[bin]] name = "nod"`、および Linux ビルド前提パッケージを明記する。`rfd` をクロスプラットフォーム化するときは Linux で `features = ["gtk3"]` を有効化し、macOS では AppKit 制約のため `run_on_main_thread` で呼び出す（Linux ビルド失敗や macOS 実行時 panic を防ぐため）。
* Rust から WebView への通知 → セッション単位の流れは起動時に渡す Tauri Channel を使い、イベントを使う場合（複数ウィンドウへの `nod:workspace-changed` 等）は `emit_to(<ラベル>)` で送って Capabilities に `core:event:allow-listen` / `allow-unlisten` だけを足し、emit 系は足さない。ウィンドウを増やすときは Capabilities の `windows` と `architecture.rs` の期待値も同時に直す（JS の `listen` が権限エラーで黙って失敗するのを防ぐため）。
* `tauri-plugin-single-instance` の終了コード → 2 つ目のプロセスは渡せたらプラグインが `0` で終了させ、1 つ目が見つからなければ自分が 1 つ目になるため、「渡せなかった」専用の終了コードを仕様に置かない（検出できない契約を作らないため）。
* xterm.js のクリップボード貼り付け処理 → ターミナルコンテナの `paste` リスナーは capture フェーズ（`{ capture: true }`）で `preventDefault()` + `stopPropagation()` して PTY へ直接送信し、`attachCustomKeyEventHandler` の `Ctrl+V`/`Cmd+V` は `preventDefault()` せず `return false` のみ返す（xterm.js 内部 `.xterm-helper-textarea` の `paste` ハンドラによる二重貼り付けを防ぐため）。
* Tauri v2 の見落としやすい必須設定 → PNG アイコンは 8bit RGBA（非 RGBA は `generate_context!` がコンパイルエラー）、CSP の `connect-src` に `ipc: http://ipc.localhost`、ウィンドウラベル `main` と Capability の `windows: ["main"]`、`[lib] name = "nod_lib"`・`crate-type = ["rlib"]`（bin 名衝突回避と `cdylib` ビルド時間削減）、JS の `invoke` 引数キーは camelCase（構造体内部は serde の snake_case）を設計書に明記する（ビルド失敗・IPC 劣化・引数不一致を防ぐため）。
* `clippy.toml` の禁止ルール記述 → `disallowed-methods` / `disallowed-types` はワイルドカードを解釈しないため `std::fs` の関数・型を個別列挙し、マクロは `std::println` 等の完全パスで書く（`std::fs::*` と書いて何も禁止されない形骸化を防ぐため）。
* フェーズ分割と完了条件 → 30 分上限に収まる粒度（初回 Tauri ビルドは `clippy` と `test` で実質 2 回コンパイルされるため Phase 1 も 1a/1b に分割し、大きい Infra や UI も a/b 分割）にして想定所要時間を明記し、完了条件は `fmt` / `clippy` / `test` の 3 コマンドに絞って `cargo check` / `cargo build` の二重実行を避ける（タイムアウトやキャッシュ二重消費を防ぐため）。
* テストの決定論性と確認区分 → Git 結合・E2E テストは `GIT_CONFIG_GLOBAL`（空ファイル）・`GIT_CONFIG_NOSYSTEM=1`・`GIT_AUTHOR_*` / `GIT_COMMITTER_*`・`git init -b main` で開発者設定を隔離し、Git タイムアウトは `Stdio::piped()` で stdin を開いたまま保持するコマンド（`git cat-file --batch`＋100ms 等）を注入して確実にブロック＋子プロセス回収を検証、PTY テストは Unix `/bin/sh`（Windows `powershell.exe`）を注入して `$SHELL` 依存を排除する。`architecture.rs` で `Cargo.toml`（`rust-version`, `[[bin]] name = "nod"`）・`clippy.toml` 必須ルール・`tauri.conf.json`・`capabilities/default.json`・`lib.rs` の `generate_handler!` 全登録コマンド、`ui/app.js` の `invoke` 名と `innerHTML` 等の不使用（Node.js なしの UI 機械検査）を機械検証し、`viewed`・`projects`・`settings` の保存先はテストで必ず一時ディレクトリを注入し、機械検証不能な項目（`app.rs` の薄さ、`RunEvent::Exit` 実動作）は `[手動確認]` に分離する（フレーキーテストや実ユーザーデータ汚染・検証不能 `[自動テスト]` の形骸化を防ぐため）。
