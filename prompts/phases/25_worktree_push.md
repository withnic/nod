# Phase 25: Worktree 指定の安全な Git Push

## 目的

仕様書 `docs/specs/017_worktree_push.md` に基づき、Worktrees 一覧の worktree 横から特定ワークツリーのブランチを安全に（`--force` なし・フック無効・確認ダイアログ付きで）リモートへ push できる機能を実装する。

## 実施内容

1. `crates/nod-core/src/features/repo/` の `WorktreeInfo` に追跡状態（`is_detached`, `has_upstream`, `ahead_count`, `behind_count`）を追加し、`RepoService::push_worktree` と単体テストを実装する。
2. `src-tauri/src/infra/git_runner.rs` に `branch_tracking` / `remotes` / `push_branch`（フック無効・60 秒タイムアウト・エラー分類）と結合テストを実装し、IPC コマンド `push_worktree` を登録する。
3. `ui/index.html` / `ui/style.css` / `ui/app.js` に worktree 横の push ボタン（`↑` / `↑N`）と確認ダイアログ `#push-confirm-dialog` を実装する。
4. 設計書・アーキテクチャテスト（IPC 50 件）・検証（fmt / clippy / tests / JS syntax / `reifu scan`）を完了する。
