# 011: Repository Root（親ディレクトリ）への移動・統合ターミナル起動・PTY のグレースフル終了

## 1. 背景・目的

* `.bare` + 複数 worktree 構成では、特定の worktree（`main/` や `feat-xxx/`）をカレントディレクトリにして AI エージェントと設計相談をすると、その worktree に紐づく `reifu` の重い検証フックや全ファイル走査が走り、応答が重くなる。
* そこで、Worktrees 一覧の各プロジェクトの一番上に **Repository Root**（`RepoContext.root_dir`。`.bare` 構成は `.bare` の親、通常のリポジトリはリポジトリの一番上）を置き、クリックまたはショートカットで選べるようにする。選んでいる間に開いた統合ターミナルのタブは `root_dir` を cwd にして起動し、ここから `claude` / `codex` / `gemini` を軽く起動できるようにする。
* Repository Root を選んでいる間は、差分・コミット一覧・worktree のファイルツリーを取りに行かず、`root_dir` 直下の管理ファイル（`STATUS.md` / `HANDOFF.md` / `BASE.md` / `AGENTS.md`）だけを軽く表示する（軽量モード）。
* あわせて、ターミナルのタブを閉じるときと nod の終了時に、子プロセス（シェル・Claude Code・Codex CLI 等）をいきなり強制終了せず、終了要求を送ってから猶予時間（既定 800ms、上限 1000ms）だけ待ち、残っていれば強制終了する。AI エージェント側のセッション履歴の破損・消失を防ぐ。
* `STATUS.md` / `HANDOFF.md` の生成・更新は `reifu` の責務とし、nod は「移動・起動・閲覧・PTY の安全な終了」だけを担う。

---

## 2. スコープ定義

### In-Scope
* **Repository Root の項目**: Worktrees 一覧の各プロジェクトのグループの一番上に、worktree と見た目で区別した「`<プロジェクト名>: Repository Root`」を常に出す（`.bare` 構成・通常のリポジトリの両方）。`Alt+0` で、選択中のプロジェクトの Repository Root を選ぶ。
* **Repository Root を選んでいるときの動き（軽量モード）**:
  * Changed Files・コミットとスコープの選択は「Repository Root has no diff.」の案内だけを出し、`list_worktree_diff` / `list_worktree_commits` を呼ばない。
  * Worktree Files パネルは、見出しを「Repository Root」にし、`root_dir` 直下の許可された Markdown のうち存在するものだけを並べる（`list_worktree_tree` は呼ばない）。選ぶと読み取り専用のビューアで開く（Markdown の Source / Preview は使える。Annotate・Send to terminal は使えない）。
  * 同じパネルの上部に操作ボタンを出す: **Terminal here**（`root_dir` を cwd にした新しいタブを開く）、**Open in editor**（既存の許可リストのエディタで `root_dir` を開く）、**Open folder**（OS のファイラーで `root_dir` を開く）。
  * 統合ターミナルの「新しいタブ」も、Repository Root を選んでいる間は `root_dir` を cwd にして開く。タブ名は `<プロジェクト名>: Repository Root · <連番>`。
  * Project Files パネルは今のまま使える（根から 1 階層ずつ開くので重い走査にはならない）。
  * 検索の範囲「現在の worktree」は選べなくし、選ばれていれば「プロジェクト」に切り替える。
* **PTY のグレースフル終了**: `pty_close`、ウィンドウを閉じたとき、`RunEvent::Exit` のすべてで、終了要求 → 猶予時間の待機 → 残っていれば強制終了 → 回収、の順にする（§3.4）。

### Out-of-Scope
* `STATUS.md` / `HANDOFF.md` の生成・テンプレートの作成・編集（`reifu` の責務）。
* 許可リスト以外の `root_dir` 直下のファイルの表示（Project Files で見られる）、Repository Root での差分・`viewed`・Annotate・Send to terminal。
* 画面内のペインの自動分割や独自の AI チャット UI、LSP。
* Repository Root の選択をウィンドウの復元で戻すこと（復元時は今までどおり worktree を選ぶ）。
* Worktrees 一覧の `dirty_count` / `viewed_count` の取得（`get_workspace_context`）を止めること。これは一覧の表示のためのもので、選択に関係なく今のまま動く。

---

## 3. 詳細仕様

### 3.1 Core

* **置き場所**: 新しい機能 `features/root/`（`model.rs` / `port.rs` / `service.rs`）を足す。Core 内の依存は `root` → `diff`（`WorktreeFsPort`・`FileTreeRoot`・`FileContentResponse`・`DiffService` の読み取り）と `root` → `editor`（`ExternalEditor`）の一方向だけにし、`root` は `repo` に依存しない（`NodService` が `RepoContext` の `root_dir` と `is_bare` を渡す）。`diff` / `editor` は `root` を import しない。PTY の猶予時間とターミナルの対象は `features/terminal` に置く。
* **既存の読み取り経路を使う**: `root_dir` 直下の一覧と読み取りには、Project Files（仕様 009）がすでに使っている `WorktreeFsPort` の `FileTreeRoot::Project(root_dir)` を使う（Infra `path_guard::resolve_in_project` が、`root_dir` の変化・リンク・一覧と違う綴り（大文字小文字違い・8.3 短縮名など）を `PathOutOfBounds` で拒否する）。Repository Root のために新しい読み取りのポートや Infra のパス検証を作らない（境界の検証を 2 か所に持たないため）。
* **モデル**（`features/root/model.rs`）:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct RootWorkspaceSummary {
      pub root_dir: String,             // 正規化済みの root_dir（表示用。IPC の入力には使わない）
      pub is_bare_parent: bool,         // RepoContext.is_bare
      pub has_reifu_root: bool,         // BASE.md がある、または .reifu.jsonc の "mode" が "root"
      pub has_status_md: bool,
      pub has_handoff_md: bool,
      pub markdown_files: Vec<String>,  // 存在する許可ファイル名（ROOT_MARKDOWN_FILES の順）
  }

  /// root_dir 直下で読める Markdown。完全一致（大文字小文字を区別）。
  pub const ROOT_MARKDOWN_FILES: [&str; 4] = ["STATUS.md", "HANDOFF.md", "BASE.md", "AGENTS.md"];

  /// open_repository_root の開き先。serde の外部タグ付き: {"editor": "code"} / "file_manager"
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum RootOpenTarget { Editor(ExternalEditor), FileManager }
  ```
* **ポート**（`features/root/port.rs`）: `RootConfigPort: Send + Sync`
  * `read_reifu_mode(root_dir: &str) -> Result<Option<String>, AppError>`（`.reifu.jsonc` の最上位の `"mode"` の文字列。ファイルがない・リンク・読めない・構文エラー・64 KiB 超・`mode` が文字列でないときは `None`。JSONC の解析は Infra）
* **`RootService`**（`features/root/service.rs`。`Arc<dyn WorktreeFsPort>`（`DiffService` と同じインスタンス）と `Arc<dyn RootConfigPort>` を持つ）:
  * `validate_markdown_name(name: &str) -> Result<&'static str, AppError>`（関連関数）: `ROOT_MARKDOWN_FILES` と完全一致しなければ `InvalidInput`（`/`・`\`・`..`・絶対パス・大文字小文字違い・空文字を含むすべて）。ファイルシステムに触る前に判定する。
  * `summary(root_dir, is_bare) -> Result<RootWorkspaceSummary, AppError>`: `list_dir(FileTreeRoot::Project(root_dir), "")` の 1 回（`root_dir` 直下 1 階層。リンクは一覧に出ない）の結果から、フォルダでなく名前が `ROOT_MARKDOWN_FILES` と完全一致するものを選び、`read_reifu_mode` を 1 回呼ぶ。worktree の中や下位のフォルダは走査しない。一覧と読み取りが同じ綴りの規則を使うので、大文字小文字を区別しないファイルシステムで `status.md` しかない場合は一覧に出ず、読み取りも拒否される（「一覧にあるのに開けない」を作らない）。
  * `read_markdown(&self, diff: &DiffService, root_dir, name) -> Result<FileContentResponse, AppError>`: 名前を検証してから `DiffService::read_root_file(root_dir, name)` を呼ぶ。
* **`DiffService::read_root_file(root_dir, name)`**（`features/diff/service.rs` に足す。中身は既存の `read_tree_file("", FileTreeRoot::Project(root_dir), name)` の呼び出しだけ）: `read_worktree_file` / `read_project_file` と同じテキスト上限（2 MiB）・バイナリ判定・画像の扱いで読む。`read_project_file` と違い worktree の中かどうかを判定しない（通常のリポジトリでは `root_dir` が worktree そのもので、`AGENTS.md` 等が worktree の中にあるため）。名前の許可判定は呼び出し側の `RootService` の責務で、`DiffService` は `root` を知らない。`FileContentResponse.worktree_id` は空文字、`path` はファイル名。
* **ターミナルの対象**（`features/terminal/model.rs`）:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum TerminalTargetKind { Worktree, RepositoryRoot }
  ```
* **猶予時間**（`features/terminal`）: `DEFAULT_GRACEFUL_CLOSE_MS = 800`、`MAX_GRACEFUL_CLOSE_MS = 1000`。`clamp_close_timeout(Option<u64>) -> u64` は `None` を 800、`1000` を超える値を 1000 にする（`0` は「待たずに強制終了」）。

### 3.2 Infra

* **一覧と Markdown の読み取り**: 既存の `worktree_fs.rs`（`FileTreeRoot::Project`）をそのまま使い、変更しない。
* **`root_config.rs`**（`RootConfigPort` の実装）: `path_guard::resolve_in_project(root_dir, ".reifu.jsonc")` で解決できた通常ファイルだけを、64 KiB + 1 バイトまで読み（超えたら `None`）、`jsonc-parser` で解析して最上位の `mode` だけを取り出す。解決・読み取り・解析の失敗はすべて `Ok(None)`（`summary` 全体を失敗させない）。
* **ターミナルの cwd**: Repository Root では、worktree と同じ `path_guard::resolve_in_worktree(<正規化済みの root_dir>, "")` で、既存のフォルダであることを確かめてから使う。
* **ファイラーを開く**: `FolderOpenerPort`（Core の `features/editor/port.rs` に足す。`open_folder(abs_path: &str)`）を Infra `folder_opener.rs` で実装する。Core の `EditorService::open_folder` が絶対パスと `cmd.exe` のメタ文字の検証（`build_launch` と同じ規則。`"` を含むパスもここで拒否される）をしてから呼ぶ。Infra は直前にもう一度 `dunce::canonicalize` で既存のフォルダであることを確かめ、シェルを通さずに 1 引数で渡す。
  * **Windows**: `explorer.exe` は `/` 区切りのパスを開けず（既定のフォルダが開く）、`,` を区切りとして解釈するので、区切りを `\` に戻したうえで `std::os::windows::process::CommandExt::raw_arg` で `"` で囲んで渡す。成功しても終了コード 1 を返すことがあるので、起動できたかだけを見て終了コードは見ない。
  * **macOS** は `/usr/bin/open`、**Linux** は `xdg-open` に、そのままのパスを 1 引数で渡す。
* **エディタで開く**: 既存の `EditorService::open_resolved_path` に、正規化済みの `root_dir` を渡す（許可リスト `code` / `cursor` / `zed` はそのまま）。

### 3.3 Presentation（IPC）

すべて `spawn_blocking` で実行し、呼んだウィンドウのプロジェクトだけを対象にする（`NodService::resolve_project(label, project_id)`）。未登録の `project_id`・別ウィンドウのプロジェクトは `NotFound`。WebView からパス文字列は受け取らない。新しい 3 つの IPC は `src-tauri/src/commands/root_cmds.rs` に置く（`pty_spawn` / `pty_close` は `pty_cmds.rs` のまま）。

* `get_root_workspace_summary(project_id: String) -> Result<RootWorkspaceSummary, AppError>`
* `read_root_markdown_file(project_id: String, file_name: String) -> Result<FileContentResponse, AppError>`
* `open_repository_root(project_id: String, target: RootOpenTarget) -> Result<(), AppError>`（`RootOpenTarget` は `{"editor": "code" | "cursor" | "zed"}` または `"file_manager"`。serde の外部タグ付き enum）
* `pty_spawn(target_kind: TerminalTargetKind, target_id: String, cols: u16, rows: u16) -> Result<String, AppError>`（`worktree` では `target_id` は `worktree_id`、`repository_root` では `project_id`。今の `worktree_id` 引数を置き換える）
* `pty_close(session_id: String, timeout_ms: Option<u64>) -> Result<(), AppError>`（§3.4 のグレースフル終了。猶予時間は `clamp_close_timeout`。未存在・終了済みのセッションには今までどおり `Ok(())`）
* `lib.rs` の `generate_handler!` と `architecture.rs` の `all_ipc_commands_are_registered` の期待値に `root_cmds::get_root_workspace_summary` / `root_cmds::read_root_markdown_file` / `root_cmds::open_repository_root` を足す（26 → 29 個）。`ui/app.js` の検査（`frontend_invokes_only_registered_commands`）は「UI が呼ぶ名前がすべて登録済みであること」を見るので、UI から呼ぶ前のフェーズでも通る（同じテストにある登録数の確認 `commands.len()` だけは 26 → 29 に合わせる）。

### 3.4 PTY のグレースフル終了（Infra `pty_manager.rs`）

1. セッションを登録簿で「終了中」にし、以後の `pty_write` / `pty_resize` は `NotFound` にする。終了中のセッションは回収するまで登録簿に残し（上限 16 の数にも含める）、子プロセスの状態確認と回収は今までどおり登録簿のロックで直列化する。待機（スリープ）は登録簿のロックの外で行う（他のセッションの入出力を止めない）。
2. **終了要求**（1 セッションにつき 1 回だけ送る）:
   * **Unix（macOS / Linux）**: 前面のプロセスグループ（`MasterPty::process_group_leader()`）がシェルと違えばそのグループへ `SIGTERM`、続けてシェルへ `SIGHUP` を送る（`libc::kill`。`libc` を `cfg(unix)` の依存に足す）。
   * **Windows（ConPTY）**: 書き込み口と `MasterPty` を落として `ClosePseudoConsole` を呼ばせ、つながっているプロセスに `CTRL_CLOSE_EVENT` を届ける。シェルの入力に `exit` を書き込む方式は使わない（AI CLI の入力欄に文字が入るため）。Windows 11 24H2 より前の `ClosePseudoConsole` は、つながっているプロセスが終わるまで（最大で数秒）戻らないことがあるので、`MasterPty` の破棄は登録簿のロックの外の専用スレッドで行い、その戻りを待たずに猶予時間を数える。出力の読み取りスレッドは止めずに読み続ける（出力が詰まると `ClosePseudoConsole` が戻らないため）。
3. **待機**: 終了要求を送った時点から猶予時間まで `try_wait` で終了を待つ（自然に終わった子は今までどおり回収スレッドが回収してよい）。猶予時間の既定値は `PtyManager` のフィールドで持ち、テストでは既存の `limit` と同じく短い値に差し替える。
4. **強制終了と回収**: 猶予時間を過ぎても残っていれば今までどおり `kill` + `wait` する。終了通知は今までどおり 1 セッションにつき最大 1 回。Infra 内部の閉じる関数は、各セッションを強制終了したかどうか（`forced: bool`）を `pub(crate)` の結果で返し、テストで確かめられるようにする（IPC の戻り値は `()` のまま）。
5. **すでに終了中のセッション**: 2 回目以降の `pty_close` や、まとめて閉じる処理がすでに終了中のセッションに当たったときは、終了要求を送り直さず、自分の猶予時間まで待って残っていれば強制終了・回収する（どちらが回収しても終了通知は 1 回）。回収済み・未存在なら今までどおり `Ok(())`。
6. **まとめて閉じるとき**（ウィンドウを閉じたとき・`RunEvent::Exit`）: 対象の全セッションに先に終了要求を送り、同じ 1 つの猶予時間（800ms）を共有して待つ（セッション数に比例して終了が遅くならないようにする）。
   * **ウィンドウを閉じたとき**（`WindowEvent::Destroyed`）は、そのラベルの新規登録の停止（`closed_windows` への追加）までをイベントループの上で同期して行い、終了要求・待機・回収は別のスレッド（`std::thread::spawn`）で行う（最大 800ms の待機でほかのウィンドウの描画やイベントを止めないため）。
   * **`RunEvent::Exit`** は今までどおり同期して行い、プロセスが終わる前に全セッション（ウィンドウを閉じたスレッドや `pty_close` が終了中にしたものを含む）を回収する。

### 3.5 UI（`ui/`）

* **状態**: 選択を `{ kind: "worktree", id }` か `{ kind: "root", projectId }` で持つ。Repository Root を選んでいるとき `state.worktree` は `null`、`nod:worktree-changed` の `detail` は `{ worktree: null, root: { projectId } }`。
* **Worktrees 一覧**: 各プロジェクトのグループの一番上に Repository Root の行（フォルダのアイコン・斜体など、worktree と見分けられる表示。`title` は `root_dir`）。進捗バーは出さない。`Alt+1..9` の番号は今までどおり worktree だけに振る。
* **ショートカット**: `Alt+0` で選択中のプロジェクトの Repository Root を選ぶ。Shortcuts 画面の衝突判定に `Alt+0` を足す（`Digit[0-9]`）。
* **ビューア**: 許可ファイルを開いたときは見出しに「Repository Root (read-only)」を出し、Annotate・外部エディタで開く（ファイル単位）・Send to terminal を無効にする。戻る・進む（履歴）には今までどおり積み、履歴から開くときは Repository Root を選び直す（そのプロジェクトがウィンドウから外れていれば、その履歴の項目を飛ばす）。
* **ターミナル**: `openTab` は選択に応じて `pty_spawn` の `target_kind` / `target_id` を決める。タブを閉じるときは `pty_close` が返るまで「Closing shell…」を出す（今のまま）。

---

## 4. セキュリティ・互換性

* WebView から受け取るのは `project_id` と許可リストのファイル名・`RootOpenTarget` だけで、絶対パス・相対パスは受け取らない（元の要件の `root_dir: String` 引数は、この境界を守るため `project_id` に読み替える）。
* `read_root_markdown_file` は名前の完全一致を Core で先に判定し、Infra の既存の `resolve_in_project` で `root_dir` 直下の、一覧と同じ綴りの通常ファイルであることを確かめる（シンボリックリンク・ジャンクションでの脱出、大文字小文字違い・8.3 短縮名の別名を拒否）。通常のリポジトリでは `root_dir` が worktree そのものなので、`AGENTS.md` 等は worktree の中のファイルでもあるが、許可した 4 ファイルの読み取り専用表示に限って worktree の IPC を通さずに読む。
* ファイラー・エディタには、正規化済みの `root_dir` だけを 1 引数で渡す。
* `pty_spawn` の引数の形が変わる（`worktree_id` → `target_kind` + `target_id`）。UI と同時に変えるので互換の読み替えは置かない。
* 応答時間の目標: Repository Root の選択とルートのターミナルの起動の応答は 100ms 以内（手動確認）。

---

## 5. 受け入れ基準チェックリスト

### Core・Infra
- [x] `[自動テスト]` `validate_markdown_name` が許可 4 ファイルだけを通し、`../STATUS.md`・`sub/STATUS.md`・`STATUS.md\`・`status.md`・絶対パス・空文字を `InvalidInput` にする（ポートを呼ばない）ことが単体テストで検証されている。
- [x] `[自動テスト]` `summary` が許可ファイルの有無（フォルダの `STATUS.md`・許可外の名前・大文字小文字違いの `status.md` は出さない）・`has_reifu_root`（`BASE.md` のみ・`mode: "root"` のみ・どちらもない・`mode` が文字列でない）・`is_bare_parent` をモックのポートで正しく組み立て、`list_dir` を `root_dir` 直下に 1 回だけ、`read_reifu_mode` を 1 回だけ呼ぶことが検証されている。
- [x] `[自動テスト]` `read_markdown` が許可外の名前ではポートを呼ばずに `InvalidInput` を返し、許可名では `FileTreeRoot::Project(root_dir)` でファイル名をそのまま読み、`worktree_id` が空文字になることがモックのポートで検証されている。
- [x] `[自動テスト]` `clamp_close_timeout` が `None` → 800、`0` → 0、`1000` → 1000、`1001` → 1000 になることが検証されている。
- [x] `[自動テスト]` 一時ディレクトリでの結合テストで、`NodService` の Repository Root の読み取りが `STATUS.md` を読み、通常のリポジトリ（`root_dir` が worktree）でも `AGENTS.md` を読め、`root_dir` の外を指すシンボリックリンクの `STATUS.md`（シンボリックリンクを作れない Windows 環境ではこのケースだけを実行せず、通常ファイルとフォルダのケースは必ず実行する）とフォルダの `STATUS.md` を拒否し、2 MiB を超えるファイル・バイナリを既存の規則どおり扱うことが検証されている。`root_config` がコメント・末尾のカンマ付きの `.reifu.jsonc` から `mode` を取り出し、構文エラー・64 KiB 超・`mode` が文字列でないときに `None` を返すことが検証されている。
- [x] `[自動テスト]` `EditorService::open_folder` が相対パスと `cmd.exe` のメタ文字（`"` を含む）を含むパスを拒否し、検証済みの絶対パスだけをモックの `FolderOpenerPort` に渡すことが検証されている。Windows 用の引数の組み立て（`/` → `\`、`"` で囲む）は、プロセスを起動しない純粋な関数として単体テストされている（実際にファイラーを開くテストは作らない）。
- [x] `[自動テスト]` PTY: 終了要求で自分から終わるシェル（Unix は `/bin/sh`、Windows は `powershell.exe`）は猶予時間（1000ms）内に `forced == false` で回収され、終了要求を無視するシェル（Unix は `trap '' HUP TERM; echo <合図>` を書き込み、合図の出力を受け取ってから閉じる）は短い猶予時間（例 50ms）の後に `forced == true` で強制終了・回収されること、同じセッションへの 2 つの並行な `close` と終了通知が 1 回だけであること、まとめて閉じるときに猶予時間を共有すること（無視するシェル 3 つを猶予時間 300ms で閉じ、かかった時間が 900ms 未満）が検証されている（Windows で無視するシェルを作れない場合は Unix のみで検証し、手動確認に回す）。
- [ ] `[自動テスト]` Repository Root を対象にした PTY の cwd が `root_dir` になる（シェルで `pwd` / `(Get-Location).Path` を出して確かめる）ことが検証されている。

### IPC・全体
- [x] `[自動テスト]` 未登録の `project_id` で 3 つの新しい IPC と `pty_spawn(repository_root)` が `NotFound` になること、別ウィンドウのプロジェクトを対象にできないことが検証されている。
- [x] `[自動テスト]` `architecture.rs`（IPC の登録・`ui/app.js` の `invoke` 名・生 HTML シンク禁止）と `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` が通る。

### 手動確認
- [ ] `[手動確認]` `.bare` 構成で、Worktrees 一覧の各プロジェクトの一番上に Repository Root が worktree と見分けられる形で出る。クリックと `Alt+0` で選べる。
- [ ] `[手動確認]` Repository Root を選ぶと、Changed Files に案内が出て、Worktree Files に存在する `STATUS.md` 等だけが並び、開くと読み取り専用で表示される（Markdown Preview 可）。選んでいる間、差分・コミット一覧・worktree のツリーの IPC が呼ばれない（開発者ツールのネットワーク / ログで確認）。
- [ ] `[手動確認]` Terminal here と、Repository Root を選んだ状態の新しいタブが `root_dir` で開き、`claude` / `codex` を起動できる。タブ名が `<プロジェクト>: Repository Root · N` になる。
- [ ] `[手動確認]` Open in editor・Open folder で `root_dir` がエディタ・Explorer / Finder で開く。
- [ ] `[手動確認]` Claude Code を動かしているタブを閉じる・ウィンドウを閉じる・nod を終了すると、1 秒以内に閉じ、次に `claude --resume` で直前のセッションが続きから開ける（Windows・macOS で確認）。ウィンドウを 1 つ閉じている間も、ほかのウィンドウが固まらない。
- [ ] `[手動確認]` 通常のリポジトリでも Repository Root が出て、ターミナルがリポジトリの一番上で開く。
- [ ] `[手動確認]` Repository Root の選択とルートのターミナルの起動が体感で遅れない（100ms 以内が目標）。
