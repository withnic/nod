# 008: `settings.jsonc`（コメント可）・ショートカットの集約・データの置き場所

## 1. 背景・目的

1. **コメントを書きたい**: 本体の設定は `settings.json` なのでコメントを書けない。今後、設定の項目が増えると説明を書きたくなる。ただし Settings 画面の Save はファイル全体を書き直すので、そのままコメント可にしても Save のたびにコメントが消える。
2. **ショートカットが別の場所にある**: Back / Forward のショートカットは WebView の `localStorage` に保存していて、`settings.json` から見えない・バックアップできない。仕様 007 の Send to terminal のショートカットも同じ仕組みに足す予定だった。
3. **Windows で本体とデータが同じフォルダ**: インストーラー版（NSIS・ユーザー単位）は本体を `%LOCALAPPDATA%\nod` に入れ、設定・プロジェクトの一覧・`viewed` の記録も同じ `%LOCALAPPDATA%\nod` に置いている。VS Code・Cursor・Zed は本体を `%LOCALAPPDATA%\Programs\<名前>`、設定を `%APPDATA%\<名前>` に分け、アンインストールしても設定を残す。nod も本体とデータを分ける。

本仕様では、設定ファイルを `settings.jsonc` にしてコメントと末尾のカンマを書けるようにし、Settings 画面で保存してもコメントと並びを残す。ショートカットを `settings.jsonc` に集め、データの置き場所を本体と分ける。

---

## 2. スコープ定義

### In-Scope
* **`settings.jsonc`**: `//` と `/* */` のコメント、末尾のカンマを書ける。初めて作るときは各項目の説明コメント付きで作る。
* **コメントを残す保存**: Settings 画面・Shortcuts 画面の保存は、変わった値だけをその場で書き換え、コメント・並び・書式を残す。ファイルにない項目を保存するときは、その場所に足す。
* **ショートカットの集約**: Back / Forward（と仕様 007 の Send to terminal）のショートカットを `settings.jsonc` の `shortcuts` に置く。`localStorage` に保存していた値は、初回に `settings.jsonc` へ移して `localStorage` から消す。
* **データの置き場所**:

  | ファイル | Windows | macOS | Linux |
  | :---- | :---- | :---- | :---- |
  | `settings.jsonc` | `%APPDATA%\nod\` | `~/Library/Application Support/nod/` | `$XDG_CONFIG_HOME/nod/`（未設定時 `~/.config/nod/`） |
  | `projects.json`・`state/` | `%APPDATA%\nod\` | `~/Library/Application Support/nod/` | `$XDG_DATA_HOME/nod/`（未設定時 `~/.local/share/nod/`） |

  （Rust の `dirs::config_dir()` / `dirs::data_dir()` に `nod` を付けたもの。macOS と Linux の `projects.json`・`state/` は今と同じ場所）
* **移行**: 起動時に、古い場所（`dirs::data_local_dir()/nod`）の `settings.json`・`projects.json`・`state/` を新しい場所へ移す。`settings.json` は `settings.jsonc` に変換する。
* **ボタンの表記**: Settings 画面の「Open settings.json」「Reload settings.json」を「Open settings.jsonc」「Reload settings.jsonc」にする。

### Out-of-Scope
* インストーラーの入れ先（`%LOCALAPPDATA%\nod`）の変更。Tauri の NSIS の既定のままにする。
* アンインストーラーでのデータの削除（他のエディターと同じく残す）。
* `projects.json`・`viewed` の記録の JSONC 化（nod が書くだけのファイルなので JSON のまま）。
* 設定の同期（クラウド等）・ワークスペースごとの設定。
* JSON Schema の配布。

---

## 3. 詳細仕様

### 3.1 読み込み（Infra `settings_repo.rs`）

* `jsonc-parser` クレート（コメント・末尾のカンマに対応し、コメントを残して値を書き換える CST の機能を持つもの）を足す。読み込みは JSONC を値に変換し、Core の `AppSettings` の既存のデシリアライズ（欠損の補完・範囲のクランプ）に渡す。
* UTF-8 の先頭 BOM は読み込みと編集時に読み飛ばす。保存時は BOM なしで書く。
* 構文エラーのときは、今の `settings.json` の破損時と同じく `.bak` に退避して既定値で作り直す。ただし手で書いたコメントが失われないよう、`.bak` は上書きせず `settings.jsonc.bak-<UTC の YYYYMMDDTHHMMSSZ>` に残し、Settings 画面に「settings.jsonc could not be read and was reset. The previous file was saved as …」と表示する。
* 復旧通知は nod の読み書きを挟んでも維持し、ユーザーが編集した正常な設定ファイルを読み込んだときに消す。外部編集は nod が最後に書いたバイト列との差で検出する。

### 3.2 保存（コメントを残す）

* 保存するときは、今のファイルを CST として読み、`AppSettings` の各項目（葉の値）をパスごとに比べて、違う値だけを書き換える。
* ファイルにないオブジェクト・項目は、親のオブジェクトの末尾に足す（インデントは周りに合わせる）。
* ファイルにあって `AppSettings` にない項目（ユーザーが書いた未知の項目）は消さない。
* 書き込みは今と同じく `atomic_fs`（一時ファイル + rename）。
* ファイルが存在しない・読めない場合は、§3.4 のひな形で作り直す。
* この書き換えは値の置き換えだけを行う機械的な処理で、業務判断（クランプ・正規化）は Core の `sanitized` が先に済ませる。

### 3.3 ショートカット（Core `features/settings`）

* `AppSettings` に `shortcuts: ShortcutSettings { back, forward, send_to_terminal }` を足す。既定値は `Alt+ArrowLeft`・`Alt+ArrowRight`・`Mod+Shift+KeyL`。
* 書式は今の Shortcuts 画面と同じ「修飾キー + `KeyboardEvent.code`」（例: `Alt+ArrowLeft`、`Ctrl+Shift+KeyL`）。修飾キーは `Ctrl`・`Alt`・`Shift`・`Meta`・`Mod`（Windows・Linux は `Ctrl`、macOS は `Cmd`(`Meta`) として UI が解釈する）。それぞれ 1 回まで、最後の要素がキーで 1 つだけ必須（修飾キーだけは不可）、キーは `KeyboardEvent.code` の形の ASCII 英数字だけ（`^[A-Za-z0-9]{1,32}$`。`KeyL`・`ArrowLeft`・`Digit1`・`Minus` は可、`/`・`;`・空白などの記号そのものは不可）、全体で 64 文字以下。違反は項目ごとに既定値に戻す（`sanitized`）。今の Shortcuts 画面で記録した値（`KeyboardEvent.code` をそのまま使う）はこの規則に収まる。
* UI は起動時に `localStorage` の `nod.historyShortcuts` を読み、有効な値があれば `save_app_settings` で `settings.jsonc` に移してから `localStorage` のキーを消す。以降は `settings.jsonc` だけを使う。
* Shortcuts 画面の変更・Reset は `save_app_settings` で保存する（§3.2 によりコメントは残る）。
* Shortcuts 画面で記録できるのは、英字・数字・矢印・F1〜F12 のいずれかと Ctrl・Alt・Meta の少なくとも一つを組み合わせたキー。Shift も併用できる。

### 3.4 ひな形

* 初めて作るときは、次のように各セクションと主な項目に英語の説明コメントを付けて書く（値は既定値。ここに挙げない項目も既定値で書く）。
  ```jsonc
  // nod settings. Comments and trailing commas are allowed.
  // Changes made in the Settings and Shortcuts dialogs keep your comments.
  {
    "version": 1,
    // Keyboard shortcuts: modifiers (Ctrl, Alt, Shift, Meta, Mod = Ctrl or Cmd) + KeyboardEvent.code.
    "shortcuts": {
      "back": "Alt+ArrowLeft",
      "forward": "Alt+ArrowRight",
    },
    // Panel placement: position is left, right, top or bottom; slot is 1 or 2.
    "layout": { /* ... */ },
  }
  ```
* 仕様 005（`github`）・007（`terminal`・`shortcuts.send_to_terminal`）の項目が入っている場合は、それらにも説明コメントを付ける。

### 3.5 データの置き場所と移行（Infra）

* 置き場所を決める関数を 1 つにまとめ（`infra/app_dirs.rs`）、`settings_repo`・`projects_repo`・`viewed_repo` はそこから受け取る。テストでは今と同じく一時ディレクトリを注入する。
* 起動時の移行（`app_dirs::migrate_legacy`）。古い場所は `dirs::data_local_dir()/nod`、新しい場所は §2 の表。
  1. `projects.json`・`state/`: 古い場所と新しい場所が違い、新しい場所にまだなく、古い場所にあるとき、新しい場所の一時的な名前（`projects.json.migrating`・`state.migrating/`）へコピーし、すべて書き終えてから本来の名前に `rename` し、その後で古い場所のそのファイル・フォルダだけを消す。コピーや `rename` に失敗したら、一時的な名前のものを消し、古い方を残して、古い場所を使わずに既定値で起動する（ログに理由を残す）。途中で止まった（電源断など）ときも本来の名前のものは作られないので、次の起動でやり直せる（起動時に残っている `*.migrating` は消してからやり直す）。
  2. `settings.json` → `settings.jsonc`: 新しい場所に `settings.jsonc` がなく、古い場所（または新しい場所）に `settings.json` があるとき、その値を読んで §3.4 のひな形に入れた `settings.jsonc` を作り、元の `settings.json` を `settings.json.bak` に名前を変える（古い場所の `settings.json` は、新しい場所の `settings.jsonc` を書き終えてから古い場所で名前を変える）。`settings.json` が JSON として読めないときは、既定値のひな形で `settings.jsonc` を作り、元のファイルは同じく `settings.json.bak` に残す。
  3. 新しい場所にすでにファイルがある場合は何もしない（古い方は残す）。
  4. 古い場所の `nod.exe`・`uninstall.exe` など、上に挙げた以外のファイルには触れない。古い場所のフォルダそのものも消さない。
* macOS・Linux では `projects.json`・`state/` の古い場所と新しい場所が同じなので、`settings.json` の変換（Linux は `~/.config/nod/` への移動を含む）だけが起きる。

---

## 4. セキュリティ・互換性

* 移行で消すのは、nod が作った `settings.json`・`projects.json`・`state/` を新しい場所へコピーし終えたあとの古いコピーだけ。インストールした本体には触れない。
* `settings.jsonc` の読み込みは値の変換だけで、コメントや未知の項目を解釈して何かを実行することはない。
* 古いバージョンの nod は新しい場所を知らないので、新しいバージョンから古いバージョンへ戻すと設定・一覧・記録は既定値から始まる（README に書く）。

---

## 5. 受け入れ基準チェックリスト

### 設定（Core）
- [x] `[自動テスト]` `shortcuts` の既定値・欠損補完・不正な書式（未知の修飾キー・修飾キーの重複・修飾キーだけ・`Ctrl+/` のような記号のキー・長すぎる）の項目ごとの既定値への戻しが単体テストで検証されている。

### 設定ファイル（Infra）
- [x] `[自動テスト]` コメント・末尾のカンマ付きの `settings.jsonc` を読める。UTF-8 BOM 付きのファイルも退避せずに読み書きできる。構文エラーで `.bak-<時刻>` に退避して既定値で作り直し、前の `.bak` を上書きしない。再読込・設定の更新・設定パスの取得でも復旧通知は残り、外部で編集された正常な設定ファイルを読み込むと消える。
- [x] `[自動テスト]` 値を 1 つ変えて保存すると、その値だけが変わり、コメント・並び・未知の項目が残る。ファイルにない項目は親の末尾に足される。
- [x] `[自動テスト]` ファイルがないときに §3.4 のひな形（コメント付き）で作られ、それを読むと既定値の `AppSettings` になる。

### 置き場所・移行（Infra）
- [x] `[自動テスト]` 一時ディレクトリで古い場所と新しい場所を作り、`projects.json`・`state/` が移り、古い方が消え、古い場所の他のファイル（`nod.exe` の代わりのダミー）が残る。新しい場所にすでにあるときは何もしない。
- [x] `[自動テスト]` コピーの途中で失敗した場合（例: `state.migrating` の場所に同名のファイルを置いてフォルダを作れなくする。権限に頼らず全 OS で再現できる方法で）に、新しい場所に本来の名前のファイル・フォルダが作られず、古い方が残り、次の起動で移行し直せる（残った `*.migrating` は消される）。
- [x] `[自動テスト]` UTF-8 BOM の有無にかかわらず、正常な `settings.json` が同じ値の `settings.jsonc` に変換され、元のバイト列が `settings.json.bak` に残る。壊れた `settings.json` は既定値の `settings.jsonc` になり、元のファイルが `settings.json.bak` に残る。
- [x] `[自動テスト]` `architecture.rs` と `cargo fmt --all --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo test --workspace` が通る。

### 手動確認
- [ ] `[手動確認]` Windows のインストーラー版で、更新後の初回起動で `%APPDATA%\nod\` に `settings.jsonc`・`projects.json`・`state\` ができ、パネルの配置・プロジェクトの一覧・viewed の記録が引き継がれる。`%LOCALAPPDATA%\nod\` には本体と `settings.json.bak` が残る。
- [ ] `[手動確認]` `settings.jsonc` にコメントを書いてから、Settings 画面と Shortcuts 画面で変更して保存しても、コメントが残る。
- [ ] `[手動確認]` 以前 Shortcuts で変えたショートカットが、更新後も同じで、`settings.jsonc` の `shortcuts` に入っている。
- [ ] `[手動確認]` nod をアンインストールしても `%APPDATA%\nod\` が残り、入れ直すと設定が引き継がれる。
- [ ] `[手動確認]` Settings 画面のボタンが「Open settings.jsonc」「Reload settings.jsonc」になり、エディタで開ける。
