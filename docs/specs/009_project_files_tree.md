# 009: Project Files（プロジェクト全体のツリー）と Worktree Files への改名

## 1. 背景・目的

今の「All Files」パネルは、選択中の worktree の中身だけを表示する。`.bare` 構成のプロジェクトでは、一番上のフォルダ（`.bare` の親）に複数の worktree と、親フォルダ用の `AGENTS.md`・`CLAUDE.md`・`.claude/` などが並ぶが、nod からはこの全体を見渡せない。

本仕様では次の 2 つを行う。

1. 今の「All Files」を、何を表示しているかが分かる名前「**Worktree Files**」に改める（動きは変えない）。
2. プロジェクトの一番上から全体を 1 つのツリーで見渡せる新しいパネル「**Project Files**」を足す。ツリーの中の worktree のフォルダはそのまま開けて、中のファイルはその worktree のファイルとして（Annotate・`.gitignore` の暗い表示・外部エディタで開くを含めて）今と同じように扱える。

---

## 2. スコープ定義

### In-Scope
* **改名**: 「All Files」→「Worktree Files」（パネルの見出し・外枠のアイコンのツールチップ・Settings 画面の選択肢・README）。`settings.json`（仕様 008 以降は `settings.jsonc`）のパネルの名前も `project_files` → `worktree_files` に改め、古い名前を読み替える（§3.4）。
* **Project Files パネル**（`project_tree`）:
  * 選択中のプロジェクトの `root_dir`（`.bare` 構成は `.bare` の親、通常のリポジトリはリポジトリの一番上）を根にしたツリーを表示する。見出しはプロジェクト名。
  * 根の下を開いていく途中で、そのプロジェクトの worktree のフォルダに当たったら、worktree の印（ブランチ名・選択中なら強調）を付ける。worktree のフォルダの中は Worktree Files と同じ一覧（`list_worktree_tree`）で表示する。
  * worktree の中のファイルを選ぶと、その worktree のファイルとして開く（`read_worktree_file`）。Worktrees の選択・差分の対象・ターミナルは切り替えない。
  * worktree の外のファイル（親フォルダの `AGENTS.md` など）を選ぶと、読み取り専用で表示する（Markdown の Source / Preview・画像の表示は使える。Annotate・`.gitignore` の暗い表示・外部エディタで開くは使えない）。
  * Refresh アイコンで取り直す。プロジェクトを切り替えると、そのプロジェクトのツリーに替わる。開いているフォルダは、プロジェクトごとに覚えておく（nod の終了までの間）。
* **`settings.json` に `project_tree` パネルを足す**。既定は `(Left, 2, false)`（Changed Files・Worktree Files と同じ場所に置き、外枠のアイコンで切り替える）。

### Out-of-Scope
* `root_dir` の外にある worktree（仕様 005 の通常のリポジトリでの取り込み先 `<親>/<名前>.pr-<番号>` など）をツリーに出すこと（Worktrees の一覧には出る）。
* worktree の中に置いた別の worktree（通常のリポジトリの中の `.worktrees/<名前>` など）に印を付けること。外側の worktree の中は `list_worktree_tree` で見るので、普通のフォルダとして出る。
* worktree の外のファイルの Annotate・`.gitignore` の判定・外部エディタで開く・Send to terminal（仕様 007）。
* Project Files からのファイル検索（今の検索の範囲「現在の worktree / プロジェクト / 全プロジェクト」はそのまま）。
* ファイルの作成・名前の変更・削除。

---

## 3. 詳細仕様

### 3.1 Core（`features/repo` と `features/diff`）

* **ツリーの項目**: `ProjectTreeEntry { name, path, is_dir, size_bytes, worktree: Option<ProjectTreeWorktree> }`。`path` は `root_dir` からの相対パス（`/` 区切り）。`ProjectTreeWorktree { worktree_id, branch }` は、その項目が worktree のフォルダのときだけ付ける。選択中の worktree の強調は、UI が選択中の `worktree_id` と比べて決める（Core は選択状態を知らないので、応答に選択の情報は入れない）。
* **worktree の判定（純粋関数）**: `root_dir` と、そのプロジェクトの `WorktreeInfo.path` の一覧（どちらも正規化済み、`/` 区切り）から、各 worktree の `root_dir` からの相対パスを求める。`root_dir` の外の worktree は除く。通常のリポジトリでは `root_dir` そのものが worktree なので、相対パスは空（＝根そのもの）になる。
* **置き場所**: worktree の判定の純粋関数は `features/repo` に置く。`list_project_tree` / `read_project_file` は、`WorktreeFsPort` と読み取りの上限・マジックバイトの検証を持つ `DiffService` に置き、`NodService` がプロジェクトの `root_dir` と `RepoService` で取った `WorktreeInfo` の一覧を渡して呼ぶ（`list_worktree_tree` / `read_worktree_file` と同じ形。依存の向きは今と同じ `repo` → `diff`）。
* **`DiffService` の関数**:
  * `list_project_tree(project, dir: Option<&str>) -> Result<Vec<ProjectTreeEntry>, AppError>`
    * `dir` は `root_dir` からの相対パス。`shared/rel_path.rs` の検証にかける（`.git` / `.bare` を含むパスは `PathOutOfBounds`）。
    * `dir`（省略時は根）が worktree の中（worktree のフォルダそのものを除く）なら `InvalidInput`（worktree の中は `list_worktree_tree` で見る）。根が worktree そのもの（通常のリポジトリ）の場合、根を開いた一覧は、その worktree を 1 つの項目として返す（名前は `root_dir` の末尾名、`path` は空文字、`is_dir = true`、`worktree` 付き）。
    * それ以外は、そのフォルダ直下の項目を返し、worktree のフォルダには `worktree` を付ける。`.bare` と、`.git`（ファイル・フォルダとも）は常に除く。並びは Worktree Files と同じ（フォルダが先、名前順）。
  * `read_project_file(project, path: &str) -> Result<FileContentResponse, AppError>`
    * `path` を同じく検証し、worktree の中のパスなら `InvalidInput`（`read_worktree_file` を使う）。それ以外は `read_worktree_file` と同じ上限（テキスト 2 MiB・画像 5 MiB・マジックバイトの検証）で読む。`FileContentResponse.worktree_id` は空文字。
* **ポート**: ファイルシステムの操作は今の `WorktreeFsPort` と同じもの（一覧・読み取り）を、`root_dir` を基点にして使う。新しいポートは足さない。

### 3.2 Infra

* 一覧・読み取りは今の `worktree_fs.rs` と `path_guard` をそのまま使い、基点を `root_dir` にする（`follow_links(false)`・シンボリックリンクを除く・正規化後に `root_dir` の配下か確かめる・`.git` / `.bare` を拒否）。
* `root_dir` の直下が `.bare` の構成で、`.git` がファイル（`gitdir: ./.bare`）の場合も除く。

### 3.3 Presentation（IPC・UI）

* IPC を 2 つ足す: `list_project_tree(project_id: String, dir: Option<String>) -> Result<Vec<ProjectTreeEntry>, AppError>`、`read_project_file(project_id: String, path: String) -> Result<FileContentResponse, AppError>`。未登録の `project_id` は `NotFound`。`spawn_blocking` で実行する。仕様 006 を実装済みなら、呼んだウィンドウのプロジェクトだけを対象にする。
* **Project Files パネル**（`ui/`）:
  * 根の項目から始まるツリー。worktree のフォルダはブランチ名のラベルを付け、選択中の worktree は強調する。
  * worktree のフォルダを開くと、中は `list_worktree_tree(worktree_id, dir)` で取得し、Worktree Files と同じ表示（`.gitignore` の暗い表示を含む）にする。ファイルを選ぶと `read_worktree_file` で開き、ビューアはその worktree のファイルとして振る舞う（Annotate・外部エディタで開くが使える）。
  * worktree の外のファイルは `read_project_file` で開き、ビューアの見出しに「Project file (read-only)」と出して、Annotate・外部エディタで開く・Send to terminal のボタンを無効にする。
  * 戻る・進む（履歴）には、どちらのファイルも今と同じく積む。
* **Worktree Files への改名**: 見出し・アイコンのツールチップ・Settings 画面の名前を変える。動きは変えない。

### 3.4 `settings.json`（仕様 008 以降は `settings.jsonc`）

* `layout.panels` の `project_files` を `worktree_files` に改める。読み込み時、`worktree_files` がなく `project_files` があれば、その値を `worktree_files` として使う。保存時は `worktree_files` で書き、`project_files` が残っていれば消す（仕様 008 のコメントを残す保存でも、この 1 項目だけは消してよい）。
* `layout.panels.project_tree` を足す。既定 `(Left, 2, false)`、欠けていれば既定値で補う。
* 同じ `(position, slot)` で複数が `visible == true` のときの優先順は、`projects` → `diff_files` → `worktree_files` → `terminal` →（仕様 005 の `pull_requests`）→ `project_tree`。

---

## 4. セキュリティ・互換性

* 読めるのは、登録済みプロジェクトの `root_dir` の配下だけ（正規化・シンボリックリンク解決後に確かめる）。`.git` / `.bare` は一覧にも出さず、読み取りも拒否する。WebView から任意のパス文字列を受け取らない方針は変えない（`project_id` と相対パスだけを受け取る）。
* worktree の中のファイルは、今までどおり worktree の IPC（`path_guard` は worktree 基点）を通す。Project Files の IPC で worktree の中を読めないようにして、扱いを二重にしない。
* `settings.json` の古い `project_files` はそのまま読める（§3.4）。

---

## 5. 受け入れ基準チェックリスト

### Core・Infra
- [ ] `[自動テスト]` worktree の判定（`.bare` 構成で一番上に並ぶ worktree・`worktrees/` の下にある worktree・通常のリポジトリで根そのものが worktree・`root_dir` の外の worktree を除く）が単体テストで検証されている。
- [ ] `[自動テスト]` 実際の `.bare` 構成（`git init --bare` + 一番上に 2 つの worktree + 親フォルダの `AGENTS.md`）で、根の一覧に worktree の印が付き、`.bare` と `.git` ファイルが出ないこと、`read_project_file` で `AGENTS.md` が読めることが結合テストで検証されている。
- [ ] `[自動テスト]` `list_project_tree` / `read_project_file` が、worktree の中のパスを `InvalidInput`、`..`・絶対パス・`.git` / `.bare` を含むパス・`root_dir` の外へ出るシンボリックリンクを `PathOutOfBounds`、未登録の `project_id` を `NotFound` にすることが検証されている。
- [ ] `[自動テスト]` 通常のリポジトリで、根の一覧がその worktree 1 項目（`worktree` 付き）になることが検証されている。

### 設定
- [ ] `[自動テスト]` `project_files` から `worktree_files` への読み替え・保存時の古い名前の削除・`project_tree` の既定値・欠損補完・優先順の正規化が単体テストで検証されている。
- [ ] `[自動テスト]` `architecture.rs`（IPC の登録・`ui/app.js` の `invoke` 名・生 HTML シンク禁止）と `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` が通る。

### 手動確認
- [ ] `[手動確認]` 「All Files」が「Worktree Files」になり、今と同じように選択中の worktree の中身が出る。既存の `settings.json` のパネルの配置がそのまま効く。
- [ ] `[手動確認]` `.bare` 構成のプロジェクトで、Project Files に一番上のフォルダが出て、各 worktree のフォルダにブランチ名が付き、選択中の worktree が強調される。親フォルダの `AGENTS.md` を開くと読み取り専用で表示される。
- [ ] `[手動確認]` Project Files で別の worktree のフォルダを開いてファイルを選ぶと、その worktree のファイルとして開き（Annotate・`.gitignore` の暗い表示・外部エディタで開くが使える）、Worktrees の選択・ターミナルは変わらない。
- [ ] `[手動確認]` 通常のリポジトリでは、Project Files の根がそのリポジトリの worktree 1 つになる。
- [ ] `[手動確認]` Project Files・Changed Files・Worktree Files を外枠のアイコンで切り替えられ、開いているフォルダとスクロール位置が保たれる。
