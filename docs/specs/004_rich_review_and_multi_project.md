# 004: リッチ表示・本体設定・複数プロジェクト・検索強化

## 1. 背景・目的

`nod` の日常的なレビュー・開発体験をさらに高めるため、以下の 3 領域の機能を追加する。

1. **表示の強化**: `git blame`（Annotate）のオンデマンド表示、Markdown のプレビュー切替とソース構文ハイライト、画像ファイル（JPG/PNG 等）のプレビュー、`.gitignore` 対象ファイル・ディレクトリの暗色表示。
2. **本体設定・操作性・複数プロジェクト対応**: `settings.json` によるレイアウト（サイドバー・ターミナル・プロジェクトパス表示の上下左右位置と既定サイズ）カスタマイズ、複数プロジェクトの登録・取り外しと worktree 横断切替、ヘッダーボタン（Terminal / Shortcuts）のアイコン化、Windows を含む統合ターミナルでのクリップボード（通常の `Ctrl+C` / `Ctrl+V` および Hex 等のクリップボード貼り付け型アプリ）対応。
3. **検索の絞り込み・横断化**: 拡張子フィルタ、言語別のテストファイル含める/除外チェックボックス、登録済み複数プロジェクトおよび各 worktree を横断したファイル名・コード全文検索。

---

## 2. スコープ定義

### In-Scope
* **Git Annotate (`git blame`)**:
  * ファイルプレビュー（All Files）および Diff ビュー（Changed Files の Unified / Split）の双方でオン／オフ切替可能（初期状態 OFF）。
  * ON 時のみ `git blame --porcelain` をオンデマンド実行して行ごとの短縮 SHA・著者・日付・コミット要約（ツールチップ）を表示する。
* **Markdown 表示**:
  * `.md` / `.markdown` ファイルで `Source` / `Preview` ビューを切り替えられる。
  * `Source`（通常表示）でも Markdown の構文要素（見出し・太字［太字＋橙色］・斜体・取り消し線・インラインコード・コードブロック・引用・リスト・リンク）を色分け・装飾する。
  * `Preview` は XSS 防止のため `innerHTML` 等を使用せず DOM API のみで安全にレンダリングする。
* **画像表示**:
  * `jpg` / `jpeg` / `png`（加えて `gif` / `webp`）をサイズ上限（5 MiB）内で Data URI として安全に表示する。
* **`.gitignore` 暗色表示**:
  * All Files ツリーで `.gitignore` に該当するディレクトリ・ファイルを暗く（薄く）表示する。
* **`settings.json` によるドック・パネルレイアウト変更**:
  * **パネルの独立化**: プロジェクト/Worktree 一覧（`projects`）、Diff ファイル一覧（`diff_files`）、プロジェクトファイル一覧（`project_files`）、統合ターミナル（`terminal`）を独立したパネルとして扱い、さらにプロジェクトパス表示バー（`project_bar`）の位置・サイズも設定できる。
  * **上下左右ドック & 外枠アイコン切替**: 各パネルは `left` / `right` / `top` / `bottom` の任意の側に配置でき、各側の外枠にアイコンボタン列（アクティビティバー）を表示する。
  * **同スロット切替＆中身維持**: 同じ側・同じスロット（`slot: 1` 等）に配置されたパネルはデフォルトで切り替え式となり、外枠アイコンボタンで表示を切り替える（アクティブなアイコン再押下で非表示）。切替・非表示時も各パネルの中身（展開状態・スクロール位置・ターミナルセッション等）は破棄せず維持する。
  * **複数スロット並置＆自動詰め**: `settings.json` で同じ側の `slot: 1` と `slot: 2` に分けたパネル（例: 右 1 つ目に `diff_files`、右 2 つ目に `project_files`）は並べて同時表示する。片方が非表示の場合は表示中のパネルが 1 つ目として領域全体へ自動的に広がる。
  * UI から `settings.json` の編集・保存・再読み込みおよび許可リスト内外部エディタでのオープンが可能。
* **複数プロジェクト対応**:
  * OS ネイティブのフォルダ選択ダイアログ経由（または CLI 複数パス引数 `nod [path...]`）で複数の Git リポジトリ（`.bare` / 通常）を追加・取り外しでき、登録一覧を永続化する。
  * 1 つの画面内で複数プロジェクト配下の各 worktree を切り替え、差分レビュー・ファイル閲覧・履歴移動・横断検索ができる。
  * パフォーマンス確保のため、worktree 情報の更新は並列化および必要時取得とし、プロジェクト数が増えても応答性を保つ。
* **ヘッダーボタンのアイコン化**:
  * `Terminal` ボタン・`Shortcuts` ボタン（および `Settings` ボタン）をアクセシブルな SVG アイコン（`aria-label` / `title` 付き）にする。
* **ターミナルのクリップボード対応**:
  * Windows/Linux の `Ctrl+C`（選択ありでコピー、未選択で SIGINT）、`Ctrl+V`（ペースト）、`Ctrl+Shift+C` / `Ctrl+Shift+V`、macOS の `Cmd+C` / `Cmd+V`、右クリックでのコピー/ペーストに対応する。
  * ブラウザ標準の `paste` イベントをハンドルして PTY へ直接送信することで、Windows の通常ペーストおよび Hex 等のクリップボード貼り付け型外部アプリからの入力を確実に動作させる。
* **検索の絞り込み・複数プロジェクト横断**:
  * 拡張子フィルタ（例: `.go, .py, .md` のカンマ/空白区切り、先頭 `.` 有無・大文字小文字を許容）。
  * 「Include test files」チェックボックス（初期状態 ON。OFF 時に各言語の標準テストファイルパターンを除外）。
  * 検索対象スコープを「現在の Worktree / 現在のプロジェクト全 Worktree / 全プロジェクト全 Worktree」から選択可能。

### Out-of-Scope
* `nod` からのリポジトリ内ファイル（ソースコード・Markdown 等）の直接編集・保存機能（外部エディタに委譲する。本体設定 `settings.json` のレイアウト項目のみ設定ダイアログから変更・保存でき、JSON の直接編集は外部エディタに委譲する）。
* リモート画像（`http://` / `https://`）の読み込み（CSP の `img-src 'self' data:` を維持する）。
* WebView から任意ディスクパス文字列を直接受け取ってプロジェクトを追加する IPC（必ずネイティブダイアログまたは CLI 引数経由とする）。

---

## 3. 詳細仕様

### 3.1 複数プロジェクト管理（`features/repo` + `Workspace`）
* **プロジェクト識別子**: 正規化済み `root_dir` の SHA-256 先頭 16 桁 hex を `project_id` とする。
* **永続化ファイル**: `<app_data>/nod/projects.json`（`atomic_fs` によるアトミック書き込み、破損時は `.bak` 退避して空から復旧）。
  ```json
  {
    "version": 1,
    "projects": [
      { "root_dir": "C:/Users/me/projects/app-a" },
      { "root_dir": "C:/Users/me/projects/app-b" }
    ]
  }
  ```
* **起動時挙動**:
  * CLI 引数 `nod [path...]`（0 個以上）を受け付ける。引数指定がある場合は全パスを先にリポジトリ検出し（1 つでも不正なら `projects.json` を変更せず終了コード 1 で終了）、保存済みプロジェクト一覧に未登録なら先頭へ追加（既に登録済みなら重複登録しない）し、最初の引数プロジェクトを初期選択とする。
  * 引数なしでカレントディレクトリが Git リポジトリの場合は同様に登録・選択する。リポジトリでない場合、保存済みプロジェクトが 1 件以上あればそれを読み込み、0 件なら Windows では従来通りネイティブフォルダ選択ダイアログを開く（キャンセル時は終了コード 0、非 Windows は従来通りリポジトリ未検出エラーで終了コード 1）。
  * 起動時に保存済みプロジェクトのうちディスク上から消えたものは警告扱いとして起動を妨げずスキップ（またはエラー表示して取り外し可能に）する。
* **追加・取り外し**:
  * `add_project_via_dialog() -> Result<Option<ProjectContext>, AppError>`: ネイティブフォルダ選択ダイアログ（`rfd`。macOS ではメインスレッドで実行）を開き、選択されたディレクトリを Git リポジトリ検証した上で登録・永続化して返す（既登録なら重複登録せずアクティブ化して返却、キャンセル時は `Ok(None)`）。
  * `remove_project(project_id: String) -> Result<(), AppError>`: 登録一覧から該当プロジェクトを削除して永続化する（未存在 ID は `AppError::NotFound`。アクティブ削除時は残りの先頭へ切替、最後の 1 件も取り外し可能とし、0 件時は UI に「Add project」ガイドを表示する）。
* **Worktree 解決の一貫性**:
  * `worktree_id` は正規化済み絶対パスの SHA-256 16 桁であるため複数プロジェクト間でも一意。既存の worktree 単位 IPC（`list_worktree_diff` 等）は登録済み全プロジェクトから対象 worktree を解決する。
  * `WorktreeInfo` に `project_id: String` / `project_name: String` を含め、`WorkspaceContext { projects: Vec<ProjectContext>, active_project_id: Option<String> }` を返す `get_workspace_context()` IPC を新設する（既存の `get_repo_context()` はアクティブプロジェクトを返す互換 IPC として維持）。

### 3.2 `settings.json` によるレイアウト設定（`features/settings`）
* **保存先パス**:
  * macOS: `~/Library/Application Support/nod/settings.json`
  * Windows: `%LOCALAPPDATA%\nod\settings.json`
  * Linux: `$XDG_DATA_HOME/nod/settings.json`（未設定時は `~/.local/share/nod/settings.json`）
* **スキーマ（`AppSettings`）**:
  ```json
  {
    "version": 1,
    "layout": {
      "project_bar": {
        "position": "top",
        "size": 44
      },
      "docks": {
        "left":   { "size": 300 },
        "right":  { "size": 300 },
        "top":    { "size": 240 },
        "bottom": { "size": 260 }
      },
      "panels": {
        "projects":      { "position": "left",   "slot": 1, "visible": true },
        "diff_files":    { "position": "left",   "slot": 2, "visible": true },
        "project_files": { "position": "left",   "slot": 2, "visible": false },
        "terminal":      { "position": "bottom", "slot": 1, "visible": false }
      }
    }
  }
  ```
* **ドック・スロット配置ルール**:
  * 独立パネルは 4 種：`projects`（プロジェクト・Worktree 一覧）、`diff_files`（スコープ選択・Diff ファイル一覧）、`project_files`（All Files ツリー）、`terminal`（統合ターミナル）。
  * 各側（`left` / `right` / `top` / `bottom`）の外枠には、その側に配置されているパネルのアイコンボタンを並べる（配置パネルが 0 個の側には外枠バーを表示しない）。
  * **同一 `(position, slot)` 内の切り替え式（デフォルト）**: 同じ側・同じ `slot` に複数パネルがある場合は、外枠のアイコンボタンで表示パネルを切り替える（表示中のパネルのアイコンを再クリックすると非表示にできる）。切替・非表示時も DOM を破棄せず `hidden` で保持し、展開中のフォルダ・スクロール位置・選択状態・ターミナルセッションを維持する。
  * **異なる `slot`（`1` と `2`）の同時表示と自動詰め**: 同じ側で `slot: 1` と `slot: 2` に分かれている場合（例: `diff_files` を `right / slot: 1`、`project_files` を `right / slot: 2`）、両方表示中なら 1 つ目・2 つ目として並べて表示する（左右ドックは縦分割、上下ドックは横分割）。片方のスロットに表示中パネルが無い（すべて非表示の）場合は、もう片方の表示中パネルが 1 つ目としてその側の領域全体へ自動で広がる。
  * 同じ `(position, slot)` で複数パネルが `visible: true` で保存されていた場合は、先頭パネルのみを表示中として正規化する。
* **バリデーション・クランプ規則（Core 純粋関数）**:
  * `project_bar.position`: `"top"` | `"bottom"` | `"left"` | `"right"` | `"hidden"`（デフォルト `"top"`）。`project_bar.size`: `28..=320` px（デフォルト `44`）。
  * `docks.left.size` / `docks.right.size`: `180..=600` px（デフォルト `300`）。
  * `docks.top.size` / `docks.bottom.size`: `120..=700` px（デフォルト `260` / `top` は `240`）。
  * `panels.<name>.position`: `"left"` | `"right"` | `"top"` | `"bottom"`。`slot`: `1..=2` にクランプ（デフォルト `1`、ただし `diff_files` と `project_files` の初期値は `2`）。
  * 未知フィールドは無視し、欠損フィールドはデフォルト値で補完する。JSON 構文エラー時は `.bak` 退避のうえデフォルト設定で復旧する。
* **IPC**:
  * `get_app_settings() -> Result<AppSettings, AppError>`（未存在時はデフォルトの `settings.json` を自動生成して返す）
  * `save_app_settings(settings: AppSettings) -> Result<AppSettings, AppError>`（クランプ・同一スロットの排他表示正規化・保存後の値を返す）
  * `open_settings_in_editor(editor: ExternalEditor) -> Result<(), AppError>`（許可リスト内エディタで `settings.json` を開く）

### 3.3 Git Annotate (`git blame`)
* **データモデル**:
  ```rust
  pub struct BlameLine {
      pub line: usize,          // 1-based 行番号
      pub sha: String,          // 40 桁小文字 hex（未コミット行は 40 桁の '0'）
      pub short_sha: String,    // 先頭 7 桁（未コミット時は "uncomm."）
      pub author: String,       // 著者名（未コミット時は "Not Committed Yet"）
      pub authored_at: String,  // RFC3339 (UTC)
      pub summary: String,      // コミット 1 行目要約
  }
  ```
* **取得仕様**:
  * `get_file_blame(worktree_id: String, path: String, scope: DiffScopeType, target_ref: Option<String>) -> Result<Vec<BlameLine>, AppError>`
  * 相対パスは `validate_rel_path` で検証し、違反時は必ず `AppError::PathOutOfBounds` を返す。
  * `uncommitted`: `git blame --porcelain -- <path>`（作業ツリー対象）。未追跡ファイルや削除済みファイルなど blame 不能な場合は空配列 `[]` を返し、エラーで UI を壊さない。
  * `commit` / `range`: `commit` は `target_ref` を単一 ref 検証＋`rev-parse` で 40 桁 SHA に解決、`range` は単一 ref または `<from>..<to>`（`split_once("..")` で分割し `to` 側を単一 ref 検証＋`rev-parse` で解決）した上で `git blame --porcelain <sha> -- <path>` を実行する。
  * バイナリファイルまたは 2 MiB 超ファイルは blame 実行をスキップして空配列を返す（`uncommitted` は作業ツリー経由、`commit`/`range` は `git show <sha>:<path>` の blob で判定する）。
* **UI 表示**:
  * ファイルビューアおよび Diff ビューア（Unified / Split）のツールバーに `Annotate` トグルボタンを配置（既定 OFF）。
  * ON の場合のみ `get_file_blame` を呼び出し、各行の左端にガター列（`short_sha`・`author`・`YYYY-MM-DD`、ホバーで `summary` とフル SHA）を表示する。Diff ビューでは新側（`new` 行番号）に対応する blame 情報を表示する。

### 3.4 Markdown プレビュー & ソース構文ハイライト
* **対象判定**: `FileContentResponse.language == "markdown"`（`.md` / `.markdown`）。
* **ビュー切替**: ツールバーに `Source` / `Preview` セグメントボタンを表示（既定 `Source`）。
* **Source 構文ハイライト**:
  * 行単位・インライン単位の純粋 JS トークナイザ（DOM `<span>` 構築）で以下を装飾する：
    * 見出し（`#`〜`######`）：見出し色＋太字
    * 太字（`**text**` / `__text__`）：`font-weight: 700`＋橙色（`#f0a04b` 系）
    * 斜体（`*text*` / `_text_`）：斜体＋アクセント色
    * 取り消し線（`~~text~~`）：取り消し線＋暗色
    * インラインコード（`` `code` ``）：背景色付き等幅ハイライト
    * コードフェンス（` ``` `）：フェンス行とブロック背景を区別
    * 引用（`> ...`）、リストマーカー（`-`, `*`, `1.`）、リンク（`[label](url)`）をそれぞれ色分け
* **Preview レンダリング**:
  * `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` は一切使用せず、`document.createElement` と `textContent` のみで安全に DOM ツリーを構築する。
  * 対応構文：見出し（`h1`〜`h6`）、段落、太字、斜体、取り消し線、インラインコード、フェンス付きコードブロック、引用（`blockquote`）、順序なし/順序付きリスト、水平線（`hr`）、GFM 風テーブル、リンク（`http:`/`https:` 以外のスキーム `javascript:` 等は無効化しプレーンテキスト化）。

### 3.5 画像プレビュー
* **対象形式**: `.jpg` / `.jpeg` (`image/jpeg`), `.png` (`image/png`), `.gif` (`image/gif`), `.webp` (`image/webp`)。
* **上限・安全性**:
  * 最大サイズ `MAX_IMAGE_BYTES = 5 * 1024 * 1024`（5 MiB）。
  * `path_guard` で worktree 境界を検証した上で読み込み、拡張子と先頭マジックバイト（JPEG `FF D8 FF`, PNG `89 50 4E 47`, GIF `47 49 46 38`, WebP `RIFF....WEBP`）を照合して MIME タイプを確定する。
  * 一致かつ上限内なら `FileContentResponse.image_data_url = Some("data:<mime>;base64,...")` を返す（`is_binary = true`, `content = ""`）。上限超過時は `truncated = true`, `image_data_url = None`。
* **UI 表示**: `image_data_url` がある場合は `<img>` でプレビュー表示し、解像度（`naturalWidth × naturalHeight`）とファイルサイズをフッターに表示する。

### 3.6 `.gitignore` 対象の暗色表示
* `TreeEntry` に `pub is_ignored: bool`（`#[serde(default)]`）を追加する。
* `list_worktree_tree` 実行時に、対象ディレクトリ直下のエントリ一覧に対して `git check-ignore -z --stdin`（ディレクトリは末尾 `/` 付きまたはパスそのまま）を実行し、無視対象のエントリに `is_ignored = true` を設定する（Git 未初期化・エラー時は安全に `false` へフォールバック）。
* UI のファイルツリーで `is_ignored === true` の項目に `.is-ignored` クラスを付与し、文字色・透明度を下げて暗く表示する。

### 3.7 検索の絞り込み・複数プロジェクト横断
* **`SearchQuery` 拡張**（既存 JSON 互換のため新規フィールドは `#[serde(default)]`）：
  ```rust
  pub struct SearchQuery {
      pub worktree_id: String,           // worktree_id / "project:<project_id>" / "all"
      pub pattern: String,
      pub mode: SearchMode,
      pub case_sensitive: bool,
      pub regex: bool,
      pub max_results: usize,
      #[serde(default)]
      pub extensions: Vec<String>,       // 例: ["go", "py", "md"]（空なら全拡張子対象）
      #[serde(default = "default_true")]
      pub include_tests: bool,           // false のときテストファイルを除外
  }
  ```
* **`SearchMatch` 拡張**:
  * `project_id: String`, `project_name: String` を追加する。
* **拡張子正規化・フィルタ（Core）**:
  * 各要素をトリム・先頭 `.` 除去・ASCII 小文字化し、空要素を除去・重複排除する。1 件以上指定時は、ファイル拡張子（小文字）が一致するファイルのみを対象にする。
* **テストファイル判定（Core 純粋関数 `is_test_file(rel_path: &str) -> bool`）**:
  * パスを小文字化したファイル名・ディレクトリ要素に対して以下の標準パターンを判定する：
    * Go: `*_test.go`
    * Python: `test_*.py`, `*_test.py`
    * JS / TS: `*.test.{js,jsx,ts,tsx,mjs,cjs}`, `*.spec.{js,jsx,ts,tsx,mjs,cjs}`, ディレクトリ要素 `__tests__`
    * Rust: `*_test.rs`, ルートまたは配下の `tests/` ディレクトリ配下の `.rs`
    * Java / Kotlin: `*test.java`, `*tests.java`, `*test.kt`, `*tests.kt`
    * Ruby: `*_spec.rb`, `*_test.rb`
    * C# / PHP: `*test.cs`, `*tests.cs`, `*test.php`
* **UI**:
  * 検索ダイアログのスコープ選択に「現在の Worktree / 現在のプロジェクト（全 Worktree）/ 全プロジェクト（全 Worktree）」を表示。
  * 拡張子入力欄（例: `.go, .py, .md`）と「Include test files」チェックボックス（初期 ON）を追加。
  * 検索結果に `[project / worktree]` を表示し、クリックすると対象プロジェクト・worktree・ファイル・行へ即座に移動する。

### 3.8 ヘッダーアイコン化とターミナルクリップボード
* **ヘッダーアイコン化**:
  * `Terminal` ボタン、`Shortcuts` ボタン、`Settings` ボタンをインライン SVG アイコンボタン化し、`aria-label`・`title`・フォーカスリング・アクティブ状態表示を備える。
* **ターミナルクリップボード（`ui/app.js`）**:
  * xterm.js に `attachCustomKeyEventHandler` を設定する：
    * 選択テキストがあるときの `Ctrl+C`（Windows/Linux）、および `Ctrl+Shift+C` / `Cmd+C`（macOS）：選択文字列をクリップボードへコピー（`navigator.clipboard.writeText`、失敗時は一時 `<textarea>` + `document.execCommand('copy')` フォールバック）し、イベントを消費する。選択テキストがない `Ctrl+C` はそのまま PTY へ `\x03` を送る。
    * `Ctrl+V`（Windows/Linux）・`Cmd+V`（macOS）：xterm.js が制御文字 `\x16` を PTY へ送るのを抑止（`return false`、ただし `event.preventDefault()` は呼ばない）し、ブラウザ標準の `paste` イベントへ委ねる。`Ctrl+Shift+V` は `event.preventDefault()` のうえ `navigator.clipboard.readText()` で PTY へ送信する。
  * ターミナルコンテナに **capture フェーズ（`{ capture: true }`）** で `paste` イベントリスナーを登録し、`event.preventDefault()` および `event.stopPropagation()` を行って xterm.js 内部の `paste` ハンドラによる二重送信を防ぎつつ、`event.clipboardData?.getData('text/plain')` を取得して PTY へ UTF-8 送信する。これにより Windows の通常 `Ctrl+V` および **Hex 等のクリップボード貼り付け型アプリ**からの入力が重複なく確実に動作する。
  * ターミナル上の右クリック（`contextmenu`）で、選択中ならコピー＋選択解除、未選択ならクリップボードからペーストを行う。

---

## 4. セキュリティ制約

* 複数プロジェクトの追加はネイティブフォルダ選択ダイアログ（または CLI 引数）に限定し、WebView からの任意パス指定 IPC を作らない。
* `git blame` および `git check-ignore` も `git_runner.rs` 経由で `GIT_OPTIONAL_LOCKS=0`・`GIT_TERMINAL_PROMPT=0`・`--` セパレータ・`-` 始まり ref 拒否・タイムアウト監視を適用する。
* 画像読み込みは `path_guard` で worktree 配下を厳密検証し、5 MiB 上限とマジックバイト検証を必須とする。CSP（`img-src 'self' data:`）は緩和しない。
* Markdown プレビューおよびハイライトは `innerHTML` 等を一切使用せず DOM API で構築し、`architecture.rs` の生 HTML シンク禁止テストを引き続きパスさせる。
* `settings.json` を開く機能は既存の許可リスト制 `ExternalEditor`（`code` / `cursor` / `zed`）のみを許可する。

---

## 5. 受け入れ基準チェックリスト

### 複数プロジェクト管理
- [x] `[自動テスト]` 複数プロジェクトの登録・重複排除・永続化（`projects.json`）・取り外し（未存在 ID は `NotFound`）・起動時の欠損プロジェクト安全スキップ・破損時 `.bak` 復旧が Core / Infra テストで検証されている。
- [x] `[自動テスト]` 複数プロジェクト（2 つ以上の `.bare` / 通常リポジトリ）をまたいで `get_workspace_context`・各プロジェクトの worktree diff 取得・`viewed` 管理が競合なく動作する。
- [x] `[自動テスト]` CLI で複数パス（`nod path1 path2`）を受け付け、不正パス混在時は `projects.json` を汚さず終了コード 1 になることが単体テストで検証されている。
- [ ] `[手動確認]` UI のプロジェクト追加ボタンからネイティブフォルダ選択でプロジェクトを追加・切替・取り外しでき、再起動後も維持される。

### 検索の絞り込み・複数プロジェクト横断
- [x] `[自動テスト]` 拡張子フィルタ（`.go`, `py`, `MD` 等の正規化含む）が File 検索・Grep 検索の双方で正しく絞り込める。
- [x] `[自動テスト]` `include_tests = false` で Go (`*_test.go`)・Python (`test_*.py`, `*_test.py`)・JS/TS・Rust 等のテストファイルが除外され、`true` で含まれる。
- [x] `[自動テスト]` 単一 worktree / 単一プロジェクト全 worktree (`project:<id>`、未存在 ID は `NotFound`) / 全プロジェクト横断 (`all`、0 件時は空配列) の検索が結合テストで検証されている。

### Git Annotate・gitignore・画像・Markdown
- [x] `[自動テスト]` `git blame --porcelain` パーサー（通常コミット・未コミット行・複数行グループ）と `get_file_blame` の実リポジトリ結合テスト（`uncommitted` / `commit` / `range`・未追跡/バイナリ時の空配列返却・`-` 始まり ref 拒否・パストラバーサル拒否）が通る。
- [x] `[自動テスト]` `list_worktree_tree` で `.gitignore` 対象のファイル・ディレクトリに `is_ignored = true`、非対象に `false` が返る。
- [x] `[自動テスト]` 画像ファイル（PNG / JPEG）で `image_data_url` が返り、5 MiB 超過時は `truncated = true`・`image_data_url = None`、拡張子偽装（マジックバイト不一致）時は `image_data_url = None`、worktree 外 symlink 指定時は `PathOutOfBounds` となる。
- [ ] `[手動確認]` ファイルビューアおよび Diff ビューアで `Annotate` のオン／オフ切替ができ、ON 時のみ blame 情報が表示される。
- [ ] `[手動確認]` `.md` ファイルで `Source`（太字の橙色太字表示を含む構文色分け）と `Preview` を切り替えられる。
- [ ] `[手動確認]` All Files ツリーで `.gitignore` 対象のファイル・ディレクトリが暗く表示され、JPG/PNG 画像がプレビュー表示される。

### `settings.json` レイアウト・独立パネル・アイコン化・ターミナルクリップボード
- [x] `[自動テスト]` `AppSettings` のデフォルト値・欠損補完・範囲クランプ（上下左右ドックサイズ、4 パネル［`projects` / `diff_files` / `project_files` / `terminal`］の位置・スロット `1..=2`・同一スロット内排他表示正規化、プロジェクトパスバー）、`SettingsRepo` のアトミック保存・破損時 `.bak` 復旧、および `open_settings_in_editor` の許可リスト・パス検証（モック `EditorPort` 注入）が検証されている。
- [x] `[自動テスト]` `architecture.rs`（3 層依存・IPC コマンド登録整合・生 HTML シンク禁止・CSP 維持）および `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` がすべて通る。
- [ ] `[手動確認]` `diff_files` と `project_files` が独立パネルとして動作し、同じ側・同じスロットでは外枠アイコンボタンで中身（展開状態・スクロール位置等）を維持したまま切り替えられる。
- [ ] `[手動確認]` `settings.json` で同じ側の `slot: 1` と `slot: 2` に配置したパネル（例: 右 1 つ目・右 2 つ目）が同時表示され、片方を非表示にすると残りが 1 つ目として領域全体に広がる。
- [ ] `[手動確認]` ヘッダーの Terminal / Shortcuts / Settings ボタンおよび各側外枠のパネル切替ボタンがアイコン表示され、ツールチップと操作が正常に機能する。
- [ ] `[手動確認]` Windows 環境の統合ターミナルで `Ctrl+C`（選択コピー / 未選択 SIGINT）・`Ctrl+V`・右クリック貼り付け、および外部貼り付けアプリ（Hex 等）からの入力が正常に動作する。
