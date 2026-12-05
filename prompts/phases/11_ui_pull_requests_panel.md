# Phase 11: Pull Requests パネル・Worktrees のバッジ（UI・README・最終確認）

* **想定所要時間**: 約 15〜20 分

## 実行前提・行動規範（厳守）

* 本タスクは自律型コーディングエージェントにより非対話で実行される。ユーザーへの質問・確認は行わず、`AGENTS.md` および `docs/design/`・`docs/specs/005_github_pull_requests.md` に従って自律的に実装を完了させること。
* ファイル操作は本リポジトリ配下に厳密に限定し、`git push` / `git reset --hard` / `rm -rf` などの破壊的操作や `.env` 類の読み書きを絶対に行わないこと。
* すべての生成・編集ファイルは UTF-8（BOM なし）・LF（`\n`）で保存すること。
* **XSS 防止（厳守）**: `ui/*.js` で `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write` を絶対に使用しないこと。PR のタイトル・作成者などの GitHub から来た文字列は必ず `textContent` で入れること。SVG アイコンは `ui/index.html` に記述するか、`document.createElementNS('http://www.w3.org/2000/svg', ...)` で構築すること。
* CSP・`capabilities/default.json` を変えないこと。

## 参照ドキュメント

実装前に必ず以下を読み込むこと：
* `AGENTS.md`
* `docs/design/01_project_overview.md`
* `docs/design/02_data_modeling.md`
* `docs/design/03_architecture.md`
* `docs/specs/005_github_pull_requests.md`（§3.4・§3.5・§5）

## 前フェーズからの引き継ぎ

* Phase 10 で `features/github`・`gh_runner.rs`・IPC（`list_pull_requests` / `checkout_pull_request` / `update_pull_request_worktree` / `open_github_url`）・`settings.json` の `pull_requests` パネルが完成済みである。

## 今回の実装タスク

1. **Pull Requests パネル**（`ui/index.html` / `ui/app.js` / `ui/style.css`）:
   * 既存のパネルの仕組み（ドック・スロット・外枠アイコンでの切替・中身の維持）に `pull_requests` を加える。外枠のアイコン・Settings 画面の配置の選択肢にも加える。
   * 仕様 §3.4 のとおり、選択中のプロジェクトの PR 一覧（番号・タイトル・作成者・Draft・レビュー状態・CI・Local）、`status` ごとの案内、Refresh アイコンを表示する。
   * 取得するのは、`github.enabled == true` のときの、起動時（各プロジェクト 1 回）・パネルを開いたとき・パネルの Refresh・Worktrees 一覧の Refresh・プロジェクト切替時・取り込み/更新の後・連携をオンにしたときだけ。定期取得はしない。同じプロジェクトの取得が実行中なら重ねて呼ばない。
   * 行の選択: `local_worktree_id` があればその worktree を選択。なければ `checkout_pull_request` を呼び（実行中は行に進行表示、二重実行を防ぐ）、Worktrees 一覧を取り直してその worktree を選ぶ。選んだあと、`base_commit_sha` があれば範囲スコープ（`base_commit_sha..head_sha`）にする（空なら今のスコープのまま）。失敗はパネル内に表示する（`unknown_flag` の場合は「gh を更新してください」、`branch_exists` の場合は `git branch -D pr/<番号>` の案内。仕様 §3.2）。
2. **連携のオン/オフとアイコンの状態**（仕様 §3.4・§3.5）:
   * Settings 画面に「GitHub integration（gh CLI）」のチェックボックスを足し、保存と同時に反映する。オフのときは外枠のアイコン・パネル・バッジ・Update アイコンを出さず、`gh` を呼ばない。オンにしたら取得する。
   * オンの間は外枠のアイコンを常に出し、選択中のプロジェクトの最後の `status` が `ok` 以外なら薄く表示して、ツールチップに理由を出す。
3. **リンク**: PR の行と Worktrees のバッジの `#番号` で `open_github_url(url)`、CI のアイコンで `open_github_url(ci_url)`（`ci_url` がなければ押せない）。行の選択とクリック範囲を分け（`stopPropagation`）、ツールチップに「Open on GitHub」「Open CI」を出す。キーボードでも押せるようにする。
4. **Update**: `is_imported` の PR の行と、Worktrees 一覧のブランチ名が `pr/<番号>` の行に Update アイコンを出し、`update_pull_request_worktree` を呼ぶ。成功したら一覧・差分を取り直し、失敗（未コミットの変更・fast-forward できない）は理由を表示する。
5. **Worktrees 一覧のバッジ**: プロジェクトごとに最後に取得した PR 一覧を保持し、`local_worktree_id` で引いて `#番号`・レビュー状態・CI のアイコンを出す（ツールチップに PR のタイトルと状態）。バッジの表示のために `gh` を呼び直さない。
6. **アクセシビリティ**: アイコンに `aria-label` / `title` を付け、キーボードで行を選べるようにする。
7. **ドキュメント**:
   * `README.md` に、GitHub 連携の前提（`gh` のインストールと `gh auth login`）、Pull Requests パネル・バッジ・取り込み先・Update の簡潔な説明、PR の差分の起点は手元の既定のブランチとの merge-base で GitHub の差分と一致しないことがある点（仕様 §3.4）、`docs/specs/005_github_pull_requests.md` の手動確認項目に沿った手動確認手順を追記する。
   * `docs/specs/005_github_pull_requests.md` の受け入れ基準のうち、`[自動テスト]` で検証できた項目を `- [x]` にする（`[手動確認]` は `- [ ]` のまま残す）。

## テスト要件

* `src-tauri/tests/architecture.rs` が引き続き通ること（`ui/app.js` の `invoke` 名がすべて登録済み、生 HTML シンクを使っていない、CSP と Capabilities が変わっていない）。
* UI の見た目・操作は自動テストにせず、README の手動確認手順に書く。

## 完了条件（Exit Criteria）

* 以下の 3 コマンドがすべてエラー・警告なしで通過すること（`-v` / `--nocapture` なし）：
  * `cargo fmt --all --check`
  * `cargo clippy --workspace --all-targets -- -D warnings`
  * `cargo test --workspace`
* 完了報告に、手動確認の手順（PR 一覧とアイコン・バッジ、手元にある PR の選択、ない PR の取り込みとフォークの PR、Update の成功と拒否、`gh` がない・未ログイン・GitHub のリモートがない場合のアイコンと案内、連携のオン/オフ、Refresh でのバッジの更新、PR・CI のページを開く、フックが動かないこと）を明記する。
* 失敗時は 3 段階エスカレーション修復ループ（計 9 回上限）で自律修復し、テスト改ざんは絶対に行わないこと。
