# Phase 26: Worktree クリーンアップ前の開いているリソース確認と自動クローズ

## 目的

仕様書 `docs/specs/018_cleanup_close_open_worktrees.md` に基づき、`nod` 内で開いているビューア・ターミナル・LSP サーバーをクリーンアップ前に検出してユーザー確認し、承認後にすべて閉じてから worktree を削除できるようにする。

## 実施内容

1. `WorktreeUsage`、`LspRuntime::active_servers_for_worktrees` / `shutdown_worktrees`、`PtyManager::spawn_for_worktree` / `worktree_session_counts` / `close_worktrees` を実装する。
2. IPC `inspect_worktree_usage` を追加し、`delete_cleanup_items` 実行前に `nod` が保持する対象 worktree の LSP / PTY を確実に終了する。
3. `#cleanup-confirm` ダイアログに開いているリソース一覧と `Close & Delete` 確認を追加し、承認時にビューア・タイマー・ターミナルを閉じてから削除を実行する。
4. 仕様書・設計書・アーキテクチャテスト（IPC 51 件）・全検証を完了する。
