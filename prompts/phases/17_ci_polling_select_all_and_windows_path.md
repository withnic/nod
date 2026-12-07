# Phase 17: GitHub CI 自動ポーリング・ビューア内 Ctrl+A・Windows PATH 登録

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/010_ci_polling_select_all_and_windows_path.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。`ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を使わないこと。CSP・Capabilities・IPC コマンド数（26 個）を変えないこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/01_project_overview.md`〜`03_architecture.md`
* `docs/specs/010_ci_polling_select_all_and_windows_path.md`

## 今回の実装タスク

1. **Core（`crates/nod-core/src/features/settings/model.rs`）**:
   * `GithubSettings` に `poll_interval_minutes: u32`（既定 `3`）と `project_poll_intervals: BTreeMap<String, u32>`（既定空マップ）を追加し、`effective_poll_interval_minutes(&self, root_dir: &str) -> u32` を実装する。
   * `GithubChanges`（`enabled: Option<bool>`, `poll_interval_minutes: Option<u32>`, `project_poll_intervals: Option<BTreeMap<String, Option<u32>>>`）を導入して `SettingsChanges.github` を部分更新対応にする（`None` でプロジェクト別上書きを削除）。
   * 寛容デシリアライズ（既存の `enabled` のみの JSON を補完し、負数・上限超は `0..=60` クランプ、非整数は既定値フォールバックまたはエントリスキップとして `settings.jsonc` を初期化させない）と `AppSettings::sanitized()` でのクランプ（`0..=60`）・マップキー正規化（`root_dir` と同規則の `\\?\` 除去・`\` → `/`・Windows ドライブ文字大文字化・ルート以外の末尾 `/` 除去、空・1024 バイト超・制御文字を含むキーの除外、`settings` → `repo` 依存は追加しない）を実装する。
2. **Infra（`src-tauri/src/infra/settings_repo.rs`）**:
   * `render_template` に `poll_interval_minutes` と `project_poll_intervals` の説明コメントを追加する。
   * `edit_object`（または `github.project_poll_intervals` 編集処理）で、削除されたプロジェクトキー（重複キーを含む）を既存のコメント・未知キーを壊さずに JSONC CST から削除できるようにする。
3. **UI（`ui/app.js`, `ui/index.html`, `ui/style.css`）**:
   * **GitHub CI 自動ポーリング**:
     * プロジェクトごとに `pending` な PR がある間だけ、実効間隔（分）で `list_pull_requests` を自動呼び出しし、全 PR が非 `pending`・`status != "ok"`・連携オフ・間隔 `0`・プロジェクト削除・開始から 60 分経過のいずれかで停止する。手動 Refresh 時は 60 分タイマーをリセットし、一時エラー時は同じ間隔で再試行（60 分まで）する。
     * Settings ダイアログに既定間隔入力（`0..=60`）を追加し、Pull Requests パネル上部に選択中プロジェクトの間隔入力・既定へ戻す操作・状態表示を追加する（DOM API のみ使用）。
   * **ビューア内 `Ctrl+A` / `Cmd+A` 全選択**:
     * モーダル・`<input>` / `<textarea>` / `<select>` / `[contenteditable]`・統合ターミナル以外で、かつ `#viewer-content` 内にテキストファイルまたは差分の本文コンテナ（`.code-grid` または `.markdown-preview`）を表示中のとき、`Ctrl+A`（macOS は `Cmd+A`）で本文コンテナ内のみを Range 選択する（初期表示・バイナリ・画像プレビュー時は対象外）。
     * `ui/style.css` で `#viewer-content` 内の `.line-number`・`.blame-gutter`・`.split-heading` に `user-select: none` を確実に設定する。
4. **Windows NSIS インストーラー（`src-tauri/tauri.conf.json`, `src-tauri/nsis/hooks.nsh`, `src-tauri/tests/architecture.rs`）**:
   * `src-tauri/tauri.conf.json` に `bundle.windows.nsis.installerHooks: "nsis/hooks.nsh"` を追加する。
   * `src-tauri/nsis/hooks.nsh` に `NSIS_HOOK_POSTINSTALL`（ユーザー `Path` への重複なし追加＋`WM_SETTINGCHANGE`）と `NSIS_HOOK_POSTUNINSTALL`（ユーザー `Path` からの削除＋`WM_SETTINGCHANGE`）を実装する。1024 文字切り詰め・PATH 乗っ取り・コマンドインジェクション・`REG_EXPAND_SZ` 破壊を防ぐため、`$INSTDIR` を環境変数で渡してフルパス `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"` を `nsExec::ExecToStack` 経由で起動し、`RegistryValueOptions::DoNotExpandEnvironmentNames` と `RegistryValueKind::ExpandString` で `HKCU\Environment\Path` を更新して `WM_SETTINGCHANGE` を送信する。
   * `src-tauri/tests/architecture.rs` に上記 NSIS フック設定・PowerShell フルパス・`DoNotExpandEnvironmentNames`・`ReadRegStr` / `$INSTDIR` 直接展開不使用の検証テストを追加する。
5. **ドキュメント**:
   * `README.md` に CI 自動ポーリング設定・`Ctrl+A` 選択・Windows インストーラーの自動 `PATH` 登録について簡潔に反映する。
   * `docs/specs/010_ci_polling_select_all_and_windows_path.md` §5 の `[自動テスト]` の項目で検証できたものを `- [x]` にする。

## テスト要件

* 仕様 §5 の `[自動テスト]` の項目すべてを `cargo test --workspace`（Core 単体テスト・`SettingsRepo` 結合テスト・`architecture.rs`）で検証する。実時間待機や実行時タイマー・`Ctrl+A` 選択・Windows インストーラー実環境動作が必要な確認は `[手動確認]` として扱う。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
