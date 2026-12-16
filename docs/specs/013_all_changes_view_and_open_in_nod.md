# 013: 変更ファイルの全件表示（All changes）と「nod で開く」

## 1. 背景・目的

今の中央の View は、Changed Files で選んだ 1 ファイルの diff だけを出す。PR のように変更全体を上から順に読むには、ファイルを 1 つずつ選び直す必要がある。また、View 上部の **Open file** は外部エディタ（VS Code・Cursor・Zed）でしか開けず、diff を見ている途中でそのファイルの全文を nod の中で読む手段がない。

本仕様では次を足す。

1. **All changes**: 今のスコープの変更ファイルの diff を、中央の View に上から順に並べて出す。ファイルごとに折りたためて、すべて折りたたむ・すべて展開することもできる。
2. **nod で開く**: View 上部のエディタの選択に `nod` を足して既定にする。`nod` を選んで **Open file** を押すと、そのファイルの全文（diff ではない）を中央の View で開く。

---

## 2. スコープ定義

### In-Scope
* Changed Files パネルの `changed-count` の行に **View all** ボタン（`aria-pressed`）を足す。押すと All changes モードに入り、もう一度押すと抜ける。変更ファイルがないときは無効。
* All changes モード:
  * 中央の View に、Changed Files の一覧と同じ順で、ファイルごとに見出し（状態の記号・パス・`+追加 −削除`）と diff を並べる。各ファイルは `<details>` で折りたためる（既定は展開）。
  * View 上部に **Collapse all** / **Expand all** を出す。Unified / Split は今と同じく効く。
  * Changed Files の一覧でファイルを選ぶ（クリック・上下キー）と、モードを抜けずにそのファイルの見出しへスクロールし、折りたたまれていれば展開する。
  * diff は `get_diff_file_detail` で読む（同時に読むのは `ALL_DIFFS_CONCURRENCY` 件まで）。読み込み中・エラー・バイナリ・上限で切り詰めた diff は、そのファイルの中に表示する。
  * スコープ・worktree の切り替えや再読み込みで一覧を読み直したときは、新しい一覧で表示し直す。折りたたみの状態は保たない。
  * Changed Files 以外（Worktree Files・Project Files・検索・履歴の戻る/進む・Open file の nod）からファイルを開くと、モードを抜けてそのファイルを出す。
* View 上部のエディタの選択（`#editor`）の先頭に `nod` を足し、既定にする。
  * `nod` で **Open file**: 選んでいるファイルを `read_worktree_file` で読んだ全文として中央の View で開く（Worktree Files から開いたのと同じ表示）。すでに全文を表示しているときと、All changes モードのときは無効。
  * `nod` で **Open dir** と Worktree Files の **Open in editor**（Repository Root）は無効にし、外部エディタを選ぶよう title で伝える。

### Out-of-Scope
* All changes モードでの Annotate・行の選択からの Send to terminal（1 ファイルを開いたときだけ使える）。
* All changes モードの見出しでの Viewed の切り替え（今と同じく Changed Files の一覧で行う）。
* 折りたたみ状態の保存・エディタの選択の保存。
* Settings ダイアログの `settings.jsonc` を開くエディタ（`#settings-editor`）への `nod` の追加。
* バックエンド（`ExternalEditor` の許可リスト）の変更。`nod` はフロントエンドだけで扱い、`open_in_external_editor` には渡さない。

---

## 3. 詳細仕様（`ui/`）

* 状態: `state.allDiffs`（モード中は `{ args, request }`、それ以外は `null`）。モード中の `state.selection` は `{ kind: "diff-all", path: null, args }`、`state.document` は `null`。
* `renderViewer()` は `kind === "diff-all"` のとき All changes を描く。見出しの `<details>` に `data-path` を持たせ、一覧からのスクロール先にする。
* 一覧を読み直す `loadFiles()` は、モード中なら一覧の描画のあとに All changes を描き直す。

---

## 4. タスク

- [x] View all ボタンと All changes モード（描画・折りたたみ・Collapse all / Expand all・一覧からのスクロール）
- [x] エディタの選択に `nod` を足して既定にし、Open file で全文を開く。Open dir / Open in editor は `nod` のとき無効
- [ ] 手動確認: 複数ファイルの変更がある worktree で View all → 折りたたみ・Collapse all / Expand all・一覧からのスクロール・Split・スコープ切り替え
- [ ] 手動確認: diff を開いて `nod` で Open file → 全文が出る。外部エディタを選ぶと今までどおり起動する
