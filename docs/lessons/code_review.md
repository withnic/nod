# コードレビュー知見

## 起動時のリポジトリ検出

* `nod [path]` の起動パス → `GitRunner::detect_repo` が正規化後にディレクトリかを判定し、既存の通常ファイルは `InvalidInput`、未存在パスは `NotFound` を返す（CLI と `NodService` の直接利用で判定を揃え、Git の起動エラーと区別するため）。

## テスト・実行環境

* Git・検索・エディタの結合フィクスチャ → `tempfile::tempdir()` で開発用チェックアウトから隔離する（親の `.git` / `.gitignore` による経路の偏りと、WSL 上の Windows テストでの UNC パス混入を避けるため）。
* 検索時の `.gitignore` 処理 → 通常のルール、子ディレクトリの symlink ルール、親ディレクトリのルールを順に追加して各状態で検索する（親ルールによる早期分岐で symlink 検出時の切り替えが隠れるのを防ぐため）。

## WebView・端末入力

* PTY 入力欄の IME 確定 → 非変換中の `input` と `compositionend` の両方で同じ送信・クリア処理を呼ぶ（WebView によって確定後の `input` が発火せず、確定文字列が後続の Enter に先行できなくなるため）。

## プロジェクト管理・レビュー状態

* プロジェクト追加・取り外し IPC → `null` をキャンセルと解釈するのは追加ダイアログだけにする（取り外し成功の `Ok(())` も JSON では `null` になり、一覧の再取得が必要なため）。
* Changed Files の viewed 更新 → パネルの表示状態にかかわらず、現在の一覧に保存後の操作可否と Stale Reset 結果を反映する（非表示中も一覧と worktree の進捗を保持するため）。
* PR 選択時の範囲差分 → 選択先の `WorktreeInfo` の merge-base と HEAD を使う（GitHub 上の head は未取得の場合があり、手元の履歴とずれるため）。
* 選択先の worktree の merge-base または HEAD が空 → PR 選択時はスコープ種別を維持し、同じ worktree の再選択時だけ ref を保持する（別の worktree ではそのコミット一覧から ref を選ぶため）。
