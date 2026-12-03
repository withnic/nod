# コードレビュー知見

## 起動時のリポジトリ検出

* `nod [path]` の起動パス → `GitRunner::detect_repo` が正規化後にディレクトリかを判定し、既存の通常ファイルは `InvalidInput`、未存在パスは `NotFound` を返す（CLI と `NodService` の直接利用で判定を揃え、Git の起動エラーと区別するため）。

## テスト・実行環境

* Git・検索・エディタの結合フィクスチャ → `tempfile::tempdir()` で開発用チェックアウトから隔離する（親の `.git` / `.gitignore` による経路の偏りと、WSL 上の Windows テストでの UNC パス混入を避けるため）。
* 検索時の `.gitignore` 処理 → 通常のルール、子ディレクトリの symlink ルール、親ディレクトリのルールを順に追加して各状態で検索する（親ルールによる早期分岐で symlink 検出時の切り替えが隠れるのを防ぐため）。

## WebView・端末入力

* PTY 入力欄の IME 確定 → 非変換中の `input` と `compositionend` の両方で同じ送信・クリア処理を呼ぶ（WebView によって確定後の `input` が発火せず、確定文字列が後続の Enter に先行できなくなるため）。
