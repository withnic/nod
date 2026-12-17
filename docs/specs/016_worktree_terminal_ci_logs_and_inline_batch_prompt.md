# 016: ワークツリー対応ターミナル送信・CI エラー抜粋＆失敗ジョブ Rerun・Diff インラインバッチプロンプト

## 1. 背景・目的

1. ファイル／行選択のターミナル送信がグローバルに最後にフォーカスしたタブへ送られるため、別 worktree の AI セッションへ誤送信するリスクがあった。現在表示中の worktree（または対象 PR に対応する worktree）のターミナルへ確実に送りたい。
2. CI が失敗したときに GitHub のブラウザ画面へ遷移せず、`nod` の中で失敗ジョブのログを取得して **エラー箇所だけをトークン節約して抜粋** し、そのまま該当 worktree のターミナルへ送りたい。また、失敗したジョブだけの Rerun も `nod` から直接実行したい。
3. ビューア上部バーの `Send to terminal` ボタンはレイアウトを圧迫し、1 箇所ずつしか送れない。モダンなエディタのように Diff / コードの該当行付近から直接インラインで指示を書き、複数箇所をまとめて 1 回のバッチ指示としてターミナルへ送れる UI に刷新したい。

---

## 2. スコープ定義

### In-Scope
1. **現在 worktree のターミナルへの送信ルーティング**
   * `sendLocation` / `pasteText` は対象 `worktreeId` / `worktreePath` に一致する稼働中タブを優先探索する（①フォーカス中ペインのアクティブタブ → ②可視ペインのアクティブタブ → ③全ペイン中の AI セッションタブ → ④同 worktree のその他稼働中タブ）。
   * 該当 worktree のターミナルタブが存在しない場合は別 worktree へ誤送信せず、案内メッセージを表示する。
   * Debug Console の送信・インラインプロンプト送信・CI エラー抜粋送信もすべて対象 worktree のターミナルへ送る。
2. **GitHub CI 失敗ログのトークン最適化抜粋＆失敗ジョブ Rerun（`gh` CLI 連携）**
   * `PullRequestSummary` に `failed_checks: Vec<FailedCiCheck>`（`name`, `workflow_name`, `run_id`, `job_id`, `url`）を追加し、`statusCheckRollup` の `detailsUrl` から GitHub Actions の `run_id` / `job_id` を純粋関数（`parse_actions_ids`）で抽出する。
   * 新規 IPC コマンド 2 件（計 49 件）を追加:
     * `github_cmds::get_ci_failure_log`: `gh run view <run_id> --log-failed` で失敗ステップの RAW ログを取得し、Core 純粋関数 `extract_ci_error_excerpt` で ANSI・タイムスタンプを除去、エラー行＋前後コンテキスト（前 2 行／後 6 行、未検出時は末尾 60 行）のみを抜粋・重複排除し、上限 **120 行 / 6 KB** に収めて返す。
     * `github_cmds::rerun_failed_ci`: `gh run rerun <run_id> --failed` で失敗ジョブのみを再実行する。
   * PR パネルおよび Worktrees パネルの失敗 CI バッジ（`✕`）クリックでブラウザを開かず `nod` 内の **CI Failure Log ダイアログ（`#ci-log-dialog`）** を開き、抜粋確認・**Send errors → Terminal**・**↻ Rerun failed jobs**・コピーを実行できる。さらに PR 行・Worktree 行の `✕` 横に 1 クリックの **↻ Rerun** ボタンを配置する（Rerun 後は PR 再取得・CI ポーリングを自動再開）。
3. **Diff / ファイル上のモダンなインライン・プロンプト（バッチ指示）UI**
   * `.viewer-bar` から従来の `#send-to-terminal` ボタンを削除し、上部ツールバーをすっきりさせる（ショートカット `Mod+Shift+KeyL` は引き続き動作）。
   * Diff（Unified / Split / All changes）およびファイル表示で行番号クリック／Shift+クリック／テキスト選択すると、選択行の直上にフローティングアクションピル（`.inline-selection-pill`: `+ Prompt` / `→ Terminal`）を表示する。行番号ダブルクリックでもインライン入力を直接開ける。
   * `+ Prompt` で該当行の直下にインライン入力欄（`.inline-prompt-composer`）を展開し、`Add to batch`（`Ctrl+Enter`）でキューへ追加＋該当行直下にピン留めコメントカード（`.inline-prompt-card`、編集／削除可）を表示、`Send now`（`Ctrl+Shift+Enter`）で即時送信できる。
   * 複数ファイルにまたがるキューは worktree ごとに保持され、ビューア下部に **Batch Prompt Bar（`#batch-prompt-bar`）** を表示する。一覧展開・該当行ジャンプ・全体指示の追記・一括クリア・**`Send batch (N) → Terminal`** で全項目を番号付き構造化プロンプトとして 1 回で該当 worktree のターミナルへ送信する。

### Out-of-Scope
* 外部 CI（GitHub Actions 以外で `run_id` を持たないチェック）のログ取得および Rerun（従来どおり必要時のみ GitHub ページリンクを案内）。
* インラインプロンプトキューのアプリ再起動をまたぐ永続化。

---

## 3. 受け入れ基準チェックリスト

- [x] Core: `FailedCiCheck`・`CiFailureLogResult`・`parse_actions_ids`・`validate_run_id`・`extract_ci_error_excerpt`（ANSI/タイムスタンプ除去・エラー行抜粋・120 行 / 6 KB 上限・フォールバック）を実装し単体テストを追加した
- [x] Infra / Presentation: `GhPort` / `GhRunner` に `view_run_failed_log`（`gh run view --log-failed`）・`rerun_failed_jobs`（`gh run rerun --failed`）を追加し、`get_ci_failure_log`・`rerun_failed_ci` を Tauri IPC と `architecture.rs`（49 コマンド）に登録した
- [x] UI: `sendLocation` / `pasteText` が現在表示中または対象 PR の worktree のターミナルへルーティングされるようにした
- [x] UI: 失敗 CI クリックで `nod` 内ログ抜粋ダイアログを開き、エラー抜粋のターミナル送信・失敗ジョブのみ Rerun・PR/Worktree 行からの 1 クリック Rerun を実装した
- [x] UI: `.viewer-bar` の旧ボタンを撤去し、選択行フローティングピル・インライン入力欄・ピン留めコメントカード・下部バッチ送信バー（複数ファイル横断）を実装した
- [x] 検証: `node --check ui/app.js`、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --test architecture`、`cargo test -p nod-core`、`reifu scan .` がすべて通過した
- [ ] 手動確認: 複数 worktree のターミナルを開いた状態での送信先ルーティング、CI 失敗 PR の抜粋表示・ターミナル送信・Rerun、および Diff 上の複数箇所インラインバッチ送信を実機確認する
