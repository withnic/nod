# 010: GitHub CI 自動ポーリング・ビューア内全選択（Ctrl+A）・Windows インストーラーの PATH 登録

## 1. 背景・目的

1. **GitHub PR / CI の自動ポーリング**: 仕様 005（`docs/specs/005_github_pull_requests.md`）では GitHub PR と CI の状態を起動時や Refresh 操作時に取得できるが、CI が実行中（`pending`）のまま完了を待つときは人間が手動で Refresh を押す必要がある。仕様 005 の既存の手動トリガーはそのまま維持しつつ、CI が実行中である間はプロジェクトごとに設定した間隔（X 分ごと）で自動取得し、成功・失敗等で実行中の PR がなくなるか 1 時間経過したら自動停止できるようにする。
2. **ファイル閲覧中の `Ctrl+A` 全選択**: ファイル表示または差分表示を開いて `Ctrl+A`（macOS は `Cmd+A`）を押すと、WebView 全体（サイドバー・ヘッダー・ターミナルなど）が選択されてしまう。開いているファイル／差分の本文のみを選択できるようにする。
3. **Windows での PowerShell からの `nod` 起動**: 仕様 006 で `nod [options] [path...]` の CLI 起動とコンソール出力は実装したが、Windows の NSIS インストーラー（`%LOCALAPPDATA%\nod` へ配置）がユーザーの `PATH` 環境変数にインストール先を登録していないため、インストール直後の PowerShell から `nod` コマンドが見つからない。インストール時にユーザー `PATH` へ自動登録し、アンインストール時に解除するようにする。

---

## 2. スコープ定義

### In-Scope
* **GitHub PR / CI の自動ポーリング**:
  * `settings.jsonc` の `github` 配下に全体の既定間隔 `poll_interval_minutes`（既定 `3` 分、範囲 `0..=60`、`0` は無効）と、プロジェクトごとの上書きマップ `project_poll_intervals`（キーは正規化済み `root_dir`、値は `0..=60`）を追加する。
  * Settings ダイアログで全体の既定間隔を設定でき、Pull Requests パネルで選択中プロジェクトのポーリング間隔（X 分、または既定へ戻す）を設定・確認できるようにする。
  * `github.enabled == true` かつそのプロジェクトの実効間隔が `1..=60` 分であり、`list_pull_requests` の結果が `status == "ok"` かつ `ci_state == "pending"` の PR が 1 件以上ある場合に限り、プロジェクトごとに X 分間隔で `list_pull_requests` を自動呼び出しする。
  * すべての PR で `ci_state != "pending"`（成功・失敗・チェックなし）になった場合、`status != "ok"` になった場合、`github.enabled` が `false` になった場合、実効間隔が `0` に変わった場合、プロジェクトがウィンドウから取り外された場合、または **ポーリング開始から 60 分（1 時間）** が経過した場合は自動停止する。手動 Refresh で 60 分の上限はリセットする。
  * ポーリング中の一時的な IPC エラー時は、即停止せず同じ間隔で再試行し、60 分上限に達したら停止する。
  * 既存の `list_pull_requests` IPC をそのまま使い、新しい IPC コマンドや WebView からの直接通信は追加しない。起動時・パネルを開いたとき・パネルや Worktrees の Refresh・プロジェクト切替時・取り込み/更新の後・連携をオンにしたときという仕様 005 の取得タイミングはそのまま維持し、CI が `pending` の間だけ自動ポーリングを足す。
* **ビューア本文のみの `Ctrl+A` / `Cmd+A` 全選択**:
  * `#viewer-content` にテキストファイル（Source / Markdown Preview）または差分（Unified / Split）を開いている状態で `Ctrl+A`（Windows / Linux）または `Cmd+A`（macOS）を押したとき、ブラウザ既定の全選択を抑止し、`#viewer-content` 内の本文のみを全選択する（サイドバー・ヘッダー・統合ターミナル・行番号等の選択対象外要素を除く）。
  * モーダルダイアログが開いているとき、`<input>` / `<textarea>` / `[contenteditable]` や統合ターミナル（`#panel-terminal`）にフォーカスがあるとき、またはテキスト／差分が開いていないとき（初期表示・画像プレビュー等）は横取りしない。
* **Windows NSIS インストーラーのユーザー `PATH` 自動登録・解除**:
  * `src-tauri/tauri.conf.json` の `bundle.windows.nsis.installerHooks` に `"nsis/hooks.nsh"` を指定し、`src-tauri/nsis/hooks.nsh` を作成する。
  * インストール完了フック（`NSIS_HOOK_POSTINSTALL`）で `$INSTDIR` をユーザー環境変数 `Path`（`HKCU\Environment\Path`）へ重複なく追記し、`WM_SETTINGCHANGE` を送信する。
  * アンインストール完了フック（`NSIS_HOOK_POSTUNINSTALL`）で `$INSTDIR` をユーザー環境変数 `Path` から削除し、`WM_SETTINGCHANGE` を送信する。
  * 長い `PATH`（1024 文字超）を切り詰めない方式で更新する。

### Out-of-Scope
* 検索ショートカット（`Ctrl+P` / `Ctrl+Shift+F`）の変更（ブラウザ／ターミナルとの競合を避けるため現状維持）。
* CI 完了時のデスクトップ通知（OS トースト通知・音声通知）。
* 管理者権限を要するシステム環境変数（`HKLM`）の `PATH` 変更。
* 新しい Tauri IPC コマンドの追加、および CSP・Capabilities の変更。

---

## 3. 詳細仕様

### 3.1 Core（`crates/nod-core/src/features/settings/model.rs`）

* **`GithubSettings` の拡張**:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct GithubSettings {
      pub enabled: bool,
      pub poll_interval_minutes: u32,
      pub project_poll_intervals: BTreeMap<String, u32>,
  }
  ```
  * 既定値（`Default`）: `enabled: true`、`poll_interval_minutes: 3`、`project_poll_intervals: BTreeMap::new()`。
  * `GithubSettings::effective_poll_interval_minutes(&self, root_dir: &str) -> u32`: `project_poll_intervals` のキーと同じ規則で `root_dir` を正規化して引き、一致するキーがあればその値、なければ `poll_interval_minutes` を返す。
* **`GithubChanges` による部分更新**:
  ```rust
  #[derive(Debug, Deserialize)]
  pub struct GithubChanges {
      pub enabled: Option<bool>,
      pub poll_interval_minutes: Option<u32>,
      pub project_poll_intervals: Option<BTreeMap<String, Option<u32>>>,
  }
  ```
  * `SettingsChanges.github` の型を `Option<GithubChanges>` とし、Settings ダイアログ（`enabled`・`poll_interval_minutes` の変更）と Pull Requests パネル（特定プロジェクトの上書き追加・更新・`null` による削除）が互いの設定を上書きしないようにする。
  * `project_poll_intervals` の各エントリは、キーを正規化したうえで `Some(v)` で追加・上書き、`None` でキー削除を行う（不正なキーは無視する）。
* **後方互換・寛容デシリアライズとサニタイズ（`AppSettings::sanitized`）**:
  * `AppSettings::deserialize` では `shortcuts` / `terminal` と同様に `github` も寛容に読み込む（`GithubSettings` の `#[derive(Deserialize)]` で `u32` を厳格に要求しない）。既存の `settings.jsonc` に `github.poll_interval_minutes` や `github.project_poll_intervals` が欠けている場合は既定値（`3` / `{}`）で補完し、`poll_interval_minutes` に負数や大きな整数が入っていた場合は `i64` として読んで `0..=60` へクランプ、整数以外の不正値が入っていた場合は既定値 `3` へフォールバックする。同様に `project_poll_intervals` の個別エントリが負数・上限超なら `0..=60` へクランプし、整数以外の不正値はそのエントリだけスキップする（`SettingsRepo::reset()` を発火させてユーザーの `settings.jsonc` を丸ごと初期化・退避させないため）。
  * `poll_interval_minutes` および `project_poll_intervals` の各値は `0..=60` にクランプする（`0` は自動ポーリング無効）。
  * `project_poll_intervals` のキーおよび `effective_poll_interval_minutes` の引数は、`root_dir` と同じ正規化規則（`\\?\` プレフィックス除去・`\` → `/`・Windows ドライブ文字 `c:/` → `C:/` 大文字化・ルート `/` や `C:/` を除く末尾 `/` 除去）で正規化する。なお `settings` → `repo` の機能間依存を増やさないよう、純粋な文字列正規化ヘルパーを `shared/` に置くか `settings/model.rs` 内に自己完結で持つ。空文字・1024 バイト超・制御文字を含む不正なキーは破棄する。重複時は正規化後の有効値（`0..=60` クランプ済み）を保持する。

### 3.2 Infra（`src-tauri/src/infra/settings_repo.rs`）

* **`render_template` のコメント追加**: 新規生成・再生成時の `settings.jsonc` テンプレートに、`poll_interval_minutes`（既定 3 分、0 で無効、最大 60 分）および `project_poll_intervals`（プロジェクト別の間隔上書き）の説明コメントを含める。
* **JSONC CST 編集でのキー削除対応**: `edit_object` が `old` に存在して `new` に存在しないキーを扱う際、`github.project_poll_intervals` オブジェクト内で削除されたプロジェクトキー（重複キーを含む、`decoded_value()` が `new` に含まれない CST プロパティすべて）を CST から実際に削除する。`layout`・`shortcuts`・`github.project_poll_intervals` 以外の未知のユーザー定義キーやコメント・並び順はこれまでどおり保持する。

### 3.3 UI（`ui/app.js`, `ui/index.html`, `ui/style.css`）

* **GitHub CI ポーリング管理**:
  * 定数 `CI_POLL_MAX_DURATION_MS = 3_600_000`（60 分）を定義する。
  * プロジェクトごとのキャッシュ（`pullRequestState(projectId)`）に、ポーリング用タイマー ID・開始時刻 `pollStartedAt`・60 分到達フラグ `pollExpired` を保持する。
  * `list_pull_requests` 応答（`status == "ok"` かつ `items.some(pr => pr.ci_state === "pending")`）を受信し、`github.enabled === true` かつ当該プロジェクトの実効間隔 `intervalMinutes > 0` の場合：
    * 初回開始時は `pollStartedAt = now()` を記録する。
    * `now() - pollStartedAt >= CI_POLL_MAX_DURATION_MS` に達していればタイマーを張り直さず `pollExpired = true` とし、自動停止する。
    * 未到達なら残り時間と `intervalMinutes * 60_000` の範囲で次回ポーリングを `setTimeout` で予約する（タイマー発火時にも 60 分到達を再確認する）。
  * すべての PR で `ci_state !== "pending"` になった場合、`status !== "ok"` の場合、`github.enabled` が `false` の場合、実効間隔が `0` の場合は即座にタイマーを解除し `pollStartedAt = null`、`pollExpired = false` に戻す。
  * 手動の Refresh ボタン（Pull Requests パネルの Refresh / Worktrees の Refresh / プロジェクト切替・取り込み・更新）時は `pollExpired = false` と `pollStartedAt = null` をリセットし、応答で `pending` があれば新たに 60 分計測を開始する。
  * ポーリング中の IPC エラー時は `pollStartedAt` を維持したまま同じ間隔で次回を再予約する（60 分を超えたら停止）。
  * ウィンドウからプロジェクトが削除されたとき・設定再読込/保存時・`window` の `beforeunload` 時に不要なタイマーを必ず `clearTimeout` で掃除する。
* **Settings 画面と Pull Requests パネルの UI**:
  * Settings ダイアログに「CI polling interval (min, 0 = off)」数値入力（`0..=60`）を追加し、`changes: { github: { enabled, poll_interval_minutes } }` で保存する。
  * Pull Requests パネル上部に、選択中プロジェクトのポーリング間隔設定（数値入力 `0..=60`、未上書き時はプレースホルダ等で既定値を表示、「Default」リセットボタン）とポーリング状態表示（例: `Polling every 3m` / `Polling stopped (1h limit)`）を配置する。変更時は `save_app_settings` に `changes: { github: { project_poll_intervals: { [rootDir]: valueOrNull } } }` を渡して保存し、即座にスケジュールを再評価する。
  * DOM API のみで構築し、`innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` は使用しない。
* **ビューア内全選択（`Ctrl+A` / `Cmd+A`）**:
  * グローバルの `keydown` ハンドラ（`ui/app.js`）で、モーダルダイアログが開いていない・フォーカスが `input` / `textarea` / `select` / `[contenteditable]` 内および `#panel-terminal` 内でない・修飾キーが `((!mac && event.ctrlKey && !event.metaKey) || (mac && event.metaKey && !event.ctrlKey)) && !event.altKey && !event.shiftKey && event.code === "KeyA"` を満たすときに判定する。
  * `#viewer-content` 内にテキストファイル（Source / Markdown Preview）または差分（Unified / Split）の本文コンテナ（`.code-grid` または `.markdown-preview`）が表示されている場合（初期表示・バイナリプレースホルダ・画像プレビュー時は対象外）に、`event.preventDefault()` の上で `document.createRange()` / `range.selectNodeContents(target)` / `window.getSelection()` により本文コンテナ内のみを全選択する。
  * `#viewer-content` 内の行番号（`.line-number`）・blame 列（`.blame-gutter`）・Split の左右見出し（`.split-heading`、本仕様で `user-select: none` を追加）に `user-select: none`（`ui/style.css`）を適用し、全選択・コピー時に行番号や見出し・他ペインが混入しないようにする。

### 3.4 Windows NSIS インストーラー（`src-tauri/tauri.conf.json`, `src-tauri/nsis/hooks.nsh`, `src-tauri/tests/architecture.rs`）

* `src-tauri/tauri.conf.json` の `bundle` 配下に以下を追加する（既存の `identifier` / `frontendDist` / `withGlobalTauri` / `csp` / `icon` は変更しない）：
  ```json
  "windows": {
    "nsis": {
      "installerHooks": "nsis/hooks.nsh"
    }
  }
  ```
* `src-tauri/nsis/hooks.nsh` に `NSIS_HOOK_POSTINSTALL` と `NSIS_HOOK_POSTUNINSTALL` マクロを定義する：
  * **1024 文字切り詰め・PATH 乗っ取り・`REG_EXPAND_SZ` 破壊の回避**:
    * NSIS 組み込みの `ReadRegStr` は既定で 1024 バイト上限があり長いユーザー `PATH` を破壊し得るため使用しない。
    * `PATH` 乗っ取りを防ぐため、PowerShell は裸の `powershell.exe` ではなくフルパス `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"` で起動する（`-NoProfile -NonInteractive -WindowStyle Hidden`）。
    * `$INSTDIR` に空白・引用符・`&`・`$` 等が含まれてもコマンドインジェクションを起こさないよう、コマンド文字列へ直接パスを展開せず `System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", w "$INSTDIR")'`（同等の環境変数設定）で渡し、`nsExec::ExecToStack`（コンソールウィンドウを出さず非対話実行）で実行する。
    * PowerShell スクリプト内では `[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)` を開き、`GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)` で `%USERPROFILE%` 等の環境変数を展開せずに取得したうえで、`SetValue('Path', $updated, [Microsoft.Win32.RegistryValueKind]::ExpandString)` で型を保って書き戻す（元の `Path` が空や未定義のときは先頭に余分な `;` を付けない）。
  * **正規化と重複排除**: 各エントリは前後の空白と末尾 `\`（ドライブルート `C:\` は除く）を取り除いたうえで大小文字を区別せずに比較し、インストール時は未登録なら末尾へ追加、アンインストール時は一致するエントリだけを削除して元の並びと他エントリを保つ。
  * **変更通知**: レジストリ更新後、NSIS 側（または PowerShell 内）で `SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000` を送り、新しく開いた PowerShell / cmd 等で即座に `nod` が解決されるようにする。
  * PowerShell が何らかの理由で失敗してもインストーラー／アンインストーラー自体は異常終了させない（`Pop` でスタック整合を保ち続行）。
* `src-tauri/tests/architecture.rs` に、`tauri.conf.json` の `bundle.windows.nsis.installerHooks` が設定され、参照先ファイルが存在し、`NSIS_HOOK_POSTINSTALL` と `NSIS_HOOK_POSTUNINSTALL` が含まれること、`"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"` と `DoNotExpandEnvironmentNames` を使用していること（および `Path` への `ReadRegStr` やコマンド文字列内への `$INSTDIR` 直接展開を行っていないこと）を検証するテストを追加する。

---

## 4. セキュリティ・互換性

* **CSP / Capabilities / IPC**: WebView の CSP・Capabilities・Tauri IPC コマンド数（26 個）は一切変更しない。外部通信は引き続き Rust 側から起動する `gh` CLI のみに限定する。
* **`settings.jsonc` 後方互換**: 既存の `settings.jsonc`（`github: { enabled: true }` のみ）をそのまま読み込め、未知フィールドやコメントを保持する。
* **インジェクション防止**: NSIS フックでは `$INSTDIR` をコマンド引数文字列へ直接展開せず環境変数経由で受け渡すため、パスに空白・引用符・`&`・`$` 等が含まれてもコマンドインジェクションを起こさない。
* **入力検証**: `poll_interval_minutes` と `project_poll_intervals` の値は Core で `0..=60` にクランプし、マップキーはサイズ・制御文字・区切り文字を正規化・検証する。

---

## 5. 受け入れ基準チェックリスト

### Core・Infra・設定
- [x] `[自動テスト]` `GithubSettings` の既定値（`enabled: true`, `poll_interval_minutes: 3`, `project_poll_intervals: {}`）、旧形式 JSON（`enabled` のみ）からの欠損補完、寛容デシリアライズ（負数や非整数の `poll_interval_minutes` / `project_poll_intervals` エントリでもパース失敗で `settings.jsonc` を初期化せず安全にクランプ／フォールバックすること）、`0..=60` クランプ、不正キー破棄・キー正規化（Windows の小文字ドライブ文字 `c:\work\nod\` が `C:/work/nod` に一致し、`\\?\` プレフィックス除去を含む）、`effective_poll_interval_minutes` の解決が単体テストで検証されている。
- [x] `[自動テスト]` `SettingsChanges` による `github` の部分更新（`enabled` のみ・`poll_interval_minutes` のみ・特定プロジェクトの上書きと `None` による削除）が他のプロジェクト設定を壊さないことが単体テストで検証されている。
- [x] `[自動テスト]` `SettingsRepo`（`settings.jsonc`）で、新規テンプレートに新設定のコメントが出力されること、および `github.project_poll_intervals` のプロジェクトキー削除時にコメント・未知キーを保ったまま対象キー（重複キー含む）だけが JSONC ファイルから消えることが検証されている。

### Presentation・アーキテクチャ・NSIS
- [x] `[自動テスト]` `architecture.rs` で `tauri.conf.json` の `bundle.windows.nsis.installerHooks` 指定と `src-tauri/nsis/hooks.nsh` の存在・`NSIS_HOOK_POSTINSTALL` / `NSIS_HOOK_POSTUNINSTALL` 定義・`"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"`・`DoNotExpandEnvironmentNames` 使用・`ReadRegStr` や `$INSTDIR` 直接展開の不使用、生 HTML シンク禁止、IPC 一致が検証されている。
- [x] `[自動テスト]` `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` がすべてエラー・警告なしで通過する。

### 手動確認
- [ ] `[手動確認]` GitHub PR で CI が Running（`pending`）のとき、Pull Requests パネルで設定した X 分ごとに自動更新され、成功または失敗になると自動ポーリングが止まる。60 分経過時も自動停止し、Refresh で再開できる。間隔を `0` にするか `github.enabled` をオフにすると自動ポーリングが止まる。
- [ ] `[手動確認]` Pull Requests パネルでプロジェクト別に設定したポーリング間隔が、他プロジェクトの設定や全体の既定値とは独立して動作し、`settings.jsonc` の既存コメントを壊さずに保存・復元される。
- [ ] `[手動確認]` ファイル（Source / Markdown Preview）や差分（Unified / Split）を開いて `Ctrl+A`（macOS は `Cmd+A`）を押すと本文のみが選択され（行番号・サイドバー・ターミナルを含まない）、そのまま `Ctrl+C`（`Cmd+C`）で本文だけをコピーできる。検索欄や統合ターミナル内ではそれぞれの `Ctrl+A` 動作が維持される。
- [ ] `[手動確認]` Windows で NSIS インストーラー（`*-setup.exe`）を実行したあと、新しく開いた PowerShell で `nod --version` およびリポジトリ配下での `nod .` が動作し、アンインストール後はユーザー `PATH` からインストール先が削除される。
