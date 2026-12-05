# Phase 14: `settings.jsonc`・ショートカットの集約・データの置き場所と移行

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/008_settings_jsonc_and_data_location.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。**テストで実ユーザーの `%APPDATA%` / `%LOCALAPPDATA%` / `~/.config` 等に書き込まないこと**（置き場所は必ず一時ディレクトリを注入する）。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* 3 層アーキテクチャを厳守し、Core に I/O を持ち込まないこと。`ui/*.js` で `innerHTML` 等を使わないこと。

## 参照ドキュメント

* `AGENTS.md`
* `docs/design/02_data_modeling.md`（§2.3・§2.4）
* `docs/design/03_architecture.md`（データストア・OS 差異）
* `docs/specs/008_settings_jsonc_and_data_location.md`

## 今回の実装タスク

1. **Core（`features/settings`）**: `shortcuts: ShortcutSettings { back, forward, send_to_terminal }` を `AppSettings` に足し、既定値・欠損補完・書式の検証（`sanitized`）を実装する（仕様 §3.3）。
2. **置き場所（`src-tauri/src/infra/app_dirs.rs`）**: `config_dir()/nod` と `data_dir()/nod` を返す関数と、古い場所（`data_local_dir()/nod`）からの移行 `migrate_legacy(old_base, new_config, new_data)` を実装する（仕様 §3.5。ベースディレクトリは引数で受け取り、テストで注入する）。`viewed_repo`・`projects_repo`・`settings_repo` と `app.rs` の配線をここに寄せる。
3. **`settings.jsonc`（`settings_repo.rs`）**: `jsonc-parser` を足し、読み込み（コメント・末尾のカンマ）、構文エラー時の `settings.jsonc.bak-<時刻>` への退避、コメントを残す保存（変わった値だけを書き換え、ない項目は親の末尾に足し、未知の項目は残す）、ひな形（仕様 §3.4 の説明コメント付き）を実装する（仕様 §3.1・§3.2）。
4. **UI**:
   * Shortcuts 画面を `get_app_settings` / `save_app_settings` で読み書きするように変える。起動時に `localStorage` の `nod.historyShortcuts` に有効な値があれば `settings.jsonc` に移してキーを消す。`Mod` を Windows・Linux は `Ctrl`、macOS は `Meta` として扱う。
   * Settings 画面のボタンの表記を「Open settings.jsonc」「Reload settings.jsonc」にする。
5. **ドキュメント**:
   * `README.md` に設定ファイルの場所（OS ごと）・コメントが書けること・移行・アンインストールしても残ること・古いバージョンに戻すと既定値から始まることを書き、仕様 §5 の手動確認の手順を足す。
   * `docs/specs/008_settings_jsonc_and_data_location.md` の `[自動テスト]` で検証できた項目を `- [x]` にする。

## テスト要件

* 仕様 §5 の `[自動テスト]` の項目すべて（ショートカットの検証、JSONC の読み込み・退避・コメントを残す保存・ひな形、移行）。移行のテストでは古い場所に `nod.exe` の代わりのダミーファイルを置き、残ることを確かめる。移行の途中の失敗（一時的な名前 `*.migrating` へコピーしてから `rename` する手順で、失敗しても本来の名前のものが作られず、次の起動でやり直せること。仕様 §3.5）と、壊れた `settings.json` の変換も確かめる。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、仕様 §5 の手動確認の手順を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
