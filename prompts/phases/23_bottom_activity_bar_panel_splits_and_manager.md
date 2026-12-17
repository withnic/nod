# Phase 23: 下部アクティビティバー・パネル縦横 Split・制限なし最大化・パネル管理（Panel Manager）

* **レビュー**: light
* **テスト**: medium
* **想定所要時間**: 約 15 分

## 実行前提・行動規範（厳守）

* `CORE.md` および `docs/design/`・`docs/specs/015_bottom_activity_bar_panel_splits_and_manager.md` に従って実装すること。
* ファイル操作は本リポジトリ配下に厳密に限定し、すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* `ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を使わないこと。CSP・Capabilities・IPC コマンド数（47 個）を変えないこと。

## 参照ドキュメント

* `CORE.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/specs/015_bottom_activity_bar_panel_splits_and_manager.md`

## 今回の実装タスク

1. **`crates/nod-core/src/features/settings/model.rs`**:
   * `PanelsSettings` に `panel_manager: PanelLayout`（既定: `DockPosition::Right`, `slot: 1`, `visible: false`）、`LayoutSettings` に `viewer_visible: bool`（既定 `true`）を追加する。
   * スロット上限を左右 4（`1..=4`）・上下 2（`1..=2`）とし、ドックサイズ上限を定数化（`MIN_HORIZONTAL_DOCK_SIZE = 120`, `MIN_VERTICAL_DOCK_SIZE = 80`, `MAX_DOCK_SIZE = 10_000`）して旧 600 / 700 上限を撤廃する。
   * `panel_manager` の既定値・カスタム配置・衝突解決、左右 4 スロット／上下 2 スロット上限、`viewer_visible`、およびドッククランプの単体テストを追加・更新する。
2. **`ui/index.html` / `ui/style.css`**:
   * 左右アクティビティバーを廃止し、下部 `#activity-dock`（左: `top` + `left`、中央: `bottom` + `#activity-viewer`、右: `right`）と小型アイコンボタン（24×24px）へ移行する。
   * `#dock-tree-{side}`・`.split-container`・`.split-resizer`・`#maximized-host`・`#panel-panel-manager`・操作アイコンテンプレート（`#pane-control-icons`）・ビューア最大化/非表示ボタン（`#viewer-maximize` / `#viewer-close`）と `.viewer-hidden` 時のドック自動拡張ルールを追加する。
   * ドックの CSS 幅・高さ制限（`38cqw` / `72cqw` / `36cqh` / `68cqh`）を撤廃する。
3. **`ui/app.js`**:
   * `setupTerminalPane()` を複数ターミナルペイン対応へ拡張し、ペイン生成・タブ退避・スナップショット取得・`nod:terminals-changed` 通知を実装する。
   * `setupLayout()` をドックごとの二分木 Split 管理へ移行し、左右 4 スロットの動的設定・均等初期分割・下部バー配置順（左下最左=`Top`、右下最右=`Right` Slot 1）、中央ビューアの非表示/再表示とファイル選択時の自動復帰、各パネルの横/縦 Split・ピッカー・境界ドラッグリサイズ、制限なし最大化（`#maximized-host` / `Escape` 復帰）、通常ドック自由リサイズ、および `Panel Manager` のグルーピングツリー表示とターミナル名・ビューア表示名の同期を実装する。
4. **ドキュメント**:
   * `docs/specs/015_bottom_activity_bar_panel_splits_and_manager.md` を追加し、`docs/design/02_data_modeling.md`・`docs/design/03_architecture.md` を最新化する。

## 完了条件（Exit Criteria）

* `node --check ui/app.js`、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --test architecture`、`cargo test -p nod-core`、`cargo test --lib settings_repo` がエラー・警告なしで通過すること。
