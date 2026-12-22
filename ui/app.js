"use strict";

const $ = id => document.getElementById(id);
const invoke = window.__TAURI__?.core.invoke;
const defaultSendTemplate = "{path}:{lines}{at} ";
const CI_POLL_MAX_DURATION_MS = 3_600_000;
const DEFAULT_CI_POLL_MINUTES = 3;
const ALL_DIFFS_CONCURRENCY = 4;
const SPLIT_PREVIEW_LIMIT_BYTES = 1024 * 1024;
const PUSH_SUCCESS_FEEDBACK_MS = 4500;
const state = {
  projects: [],
  project: null,
  worktrees: [],
  // The selection is either a worktree (`worktree`) or a project's Repository Root
  // (`root: { projectId }`, with `worktree` null). See selectionTarget().
  worktree: null,
  root: null,
  commits: null,
  diffMode: "unified",
  markdownMode: "source",
  annotate: false,
  changes: [],
  selection: null,
  document: null,
  viewerLines: [],
  gutterSelection: null,
  highlightedLines: [],
  sendTemplate: defaultSendTemplate,
  autoResumeAi: false,
  rememberLayout: true,
  history: [],
  historyIndex: -1,
  commitRequest: 0,
  listRequest: 0,
  treeRequest: 0,
  projectTrees: new Map(),
  displayedProjectTree: null,
  worktreeButtons: new Map(),
  cleanup: null,
  viewRequest: 0,
  repoRequest: 0,
  searchRequest: 0,
  savingViewed: false,
  viewedWrite: Promise.resolve(),
  githubEnabled: false,
  githubPollInterval: DEFAULT_CI_POLL_MINUTES,
  githubProjectPollIntervals: {},
  savingProjectPoll: false,
  pullRequests: new Map(),
  pullRequestRange: null,
  worktreeNavigation: 0,
  editMode: false,
  savingFile: false,
  drafts: new Map(),
  draftTimer: null,
  draftPending: null,
  lspSyncTimer: null,
  lspVersions: new Map(),
  lspEnabled: true,
  editHistoryEnabled: true,
  lspServers: [],
  lspServersLoaded: false,
  lspBusy: false,
  lspInstallProgress: new Map(),
  lspWorktreeStatus: new Map(),
  diagnostics: new Map(),
  debugLogs: [],
  manualEdits: [],
  debugTab: "problems",
  diagFilter: "all",
  editorElements: null,
  pendingJump: null,
  inlinePrompts: new Map(),
  inlinePromptSeq: 0,
  batchListOpen: false,
  ciLogState: null,
  pushingWorktrees: new Set(),
  pushFeedback: new Map(),
  pendingPush: null,
};

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function button(text, action, className) {
  const node = element("button", text, className);
  node.type = "button";
  node.addEventListener("click", action);
  return node;
}

function option(label, value) {
  const node = element("option", label);
  node.value = value;
  return node;
}

function errorMessage(error) {
  return error?.message ?? (typeof error === "string" ? error : JSON.stringify(error));
}

function status(message, isError = false, node = $("status")) {
  node.textContent = message;
  node.classList.toggle("error", isError);
}

function renderWorktrees() {
  updateOpenDirButton();
  if (state.cleanup) return;
  $("toggle-cleanup").disabled = !state.projects.length || changingProjects;
  const list = $("worktrees");
  const focused = document.activeElement;
  const focusedTree = focused?.closest(".worktree-row")?.dataset.key;
  const focusedControl = focused?.dataset.prControl;
  state.worktreeButtons.clear();
  if (!state.projects.length) {
    note(list, "Add project to start reviewing a Git repository.");
    return;
  }
  list.replaceChildren(...state.projects.map(project => {
    // No heading row: each worktree carries "project: branch", and × sits inside the group.
    const group = element("section", null, "project-group");
    group.setAttribute("aria-label", project.name);
    group.title = project.repo.root_dir;
    const trees = element("div", null, "project-trees");
    const remove = button("×", () => changeProjects(() => invoke("remove_project", { projectId: project.id })),
      "project-remove");
    remove.title = "Remove " + project.name;
    remove.setAttribute("aria-label", remove.title);
    group.append(trees, remove);
    trees.append(rootRow(project));
    if (!project.repo.worktrees.length) {
      trees.append(element("span", project.name + ": no worktrees", "project-empty"));
    }
    const pullRequests = state.githubEnabled ? state.pullRequests.get(project.id)?.byWorktree : null;
    for (const tree of project.repo.worktrees) {
      const progress = element("progress");
      progress.setAttribute("aria-label", tree.branch + " review progress");
      const item = button(null, () => {
        if (tree.id !== state.worktree?.id) selectWorktree(tree.id, null, project.id);
      }, "worktree");
      item.title = tree.path;
      item.setAttribute("aria-pressed", String(tree.id === state.worktree?.id));
      const name = element("span", null, "worktree-name");
      name.append(element("span", project.name + ": ", "worktree-project"), tree.branch);
      item.append(name, element("small"), progress);
      updateWorktreeProgress(item, tree, state.worktrees.indexOf(tree));
      state.worktreeButtons.set(tree.id, item);
      const row = element("div", null, "worktree-row");
      row.dataset.key = tree.id;
      if (state.pushingWorktrees.has(tree.id)) row.classList.add("is-pushing");
      const mainRow = element("div", null, "worktree-main");
      mainRow.append(item);
      if (!tree.is_detached && tree.head_sha) {
        mainRow.append(worktreePushButton(project, tree));
      }
      row.append(mainRow);
      const pushNote = worktreePushStatus(tree.id);
      if (pushNote) row.append(pushNote);
      if (state.githubEnabled) {
        const pr = pullRequests?.get(tree.id);
        const number = /^pr\/([1-9]\d*)$/.exec(tree.branch)?.[1];
        const imported = number && Number(number) <= 0xffffffff;
        if (pr || imported) {
          const actions = element("div", null, "pr-meta worktree-pr");
          if (pr) {
            const details = [pr.title, reviewStates[pr.review_decision]?.label, ciStates[pr.ci_state]?.label]
              .filter(Boolean).join(" · ");
            actions.title = details;
            actions.append(pullRequestNumber(project.id, pr, details), ...pullRequestIndicators(project.id, pr));
          }
          if (imported) actions.append(pullRequestUpdate(project.id, number, tree.id, true));
          row.append(actions);
        }
      }
      trees.append(row);
    }
    return group;
  }));
  const item = state.worktreeButtons.get(focusedTree);
  const control = focusedControl && item?.closest(".worktree-row")?.querySelector(`[data-pr-control="${focusedControl}"]`);
  (control || item)?.focus({ preventScroll: true });
}

function worktreePushButton(project, tree) {
  const busy = state.pushingWorktrees.has(tree.id);
  const feedback = state.pushFeedback.get(tree.id);
  const justPushed = !busy && feedback?.kind === "success";
  const hasUnpushed = tree.ahead_count > 0;
  const noUpstream = !tree.has_upstream;
  const classes = ["worktree-push"];
  if (busy) classes.push("is-pushing");
  else if (justPushed) classes.push("is-pushed");
  else if (hasUnpushed) classes.push("has-unpushed");
  else if (noUpstream) classes.push("no-upstream");
  const title = busy
    ? `Uploading ${tree.branch}…`
    : justPushed
      ? feedback.message
      : hasUnpushed
        ? `Push ${tree.branch} (${tree.ahead_count} unpushed commit${tree.ahead_count === 1 ? "" : "s"}${tree.behind_count ? `, ${tree.behind_count} behind` : ""})`
        : noUpstream
          ? `Push ${tree.branch} (publish & set upstream)`
          : `Push ${tree.branch}${tree.behind_count ? ` (${tree.behind_count} behind upstream)` : " (up to date)"}`;
  const btn = button(null, event => {
    event.stopPropagation();
    if (!state.pushingWorktrees.has(tree.id)) openPushConfirmDialog(project, tree);
  }, classes.join(" "));
  if (busy) {
    const spinner = element("span", null, "worktree-push-spinner");
    spinner.setAttribute("aria-hidden", "true");
    btn.append(spinner, element("span", "Pushing"));
  } else if (justPushed) {
    btn.textContent = "✓";
  } else {
    btn.textContent = hasUnpushed ? `↑${tree.ahead_count}` : "↑";
  }
  btn.dataset.prControl = "push";
  btn.disabled = busy;
  if (busy) btn.setAttribute("aria-disabled", "true");
  return labelControl(btn, title);
}

function setWorktreePushFeedback(worktreeId, entry) {
  const previous = state.pushFeedback.get(worktreeId);
  if (previous?.timer) clearTimeout(previous.timer);
  if (!entry) {
    state.pushFeedback.delete(worktreeId);
    return;
  }
  if (entry.kind === "success") {
    entry.timer = setTimeout(() => {
      if (state.pushFeedback.get(worktreeId) === entry) {
        state.pushFeedback.delete(worktreeId);
        renderWorktrees();
      }
    }, PUSH_SUCCESS_FEEDBACK_MS);
  }
  state.pushFeedback.set(worktreeId, entry);
}

function worktreePushStatus(worktreeId) {
  const feedback = state.pushFeedback.get(worktreeId);
  if (!feedback) return null;
  const box = element("div", null, `worktree-push-status is-${feedback.kind}`);
  box.setAttribute("role", "status");
  if (feedback.kind === "pushing") {
    box.append(element("span", feedback.message));
    const bar = element("span", null, "worktree-push-bar");
    bar.setAttribute("aria-hidden", "true");
    box.append(bar);
  } else if (feedback.kind === "success") {
    box.append(element("span", `✓ ${feedback.message}`));
  } else {
    box.append(element("span", feedback.message));
    const close = button("×", event => {
      event.stopPropagation();
      setWorktreePushFeedback(worktreeId, null);
      renderWorktrees();
    }, "worktree-push-dismiss");
    labelControl(close, "Dismiss push error");
    box.append(close);
  }
  return box;
}

function openPushConfirmDialog(project, tree) {
  const dialog = $("push-confirm-dialog");
  state.pendingPush = { project, tree };
  $("push-confirm-target").textContent = `${project.name} · ${tree.branch}`;
  $("push-confirm-details").textContent = !tree.has_upstream
    ? "No upstream branch yet. nod will push safely with --set-upstream (no --force)."
    : tree.ahead_count > 0
      ? `${tree.ahead_count} unpushed commit${tree.ahead_count === 1 ? "" : "s"} will be pushed safely (no --force).`
      : "This branch appears up to date with upstream. Run git push anyway?";
  const warnings = [];
  if (tree.is_main) warnings.push(`Default branch (${tree.branch}).`);
  if (tree.behind_count > 0) {
    warnings.push(`Behind upstream by ${tree.behind_count} commit${tree.behind_count === 1 ? "" : "s"} (push may be rejected).`);
  }
  if (tree.dirty_count > 0) {
    warnings.push(`${tree.dirty_count} uncommitted file${tree.dirty_count === 1 ? "" : "s"} will not be pushed.`);
  }
  const warningEl = $("push-confirm-warning");
  warningEl.textContent = warnings.join(" ");
  warningEl.hidden = warnings.length === 0;
  dialog.showModal();
  (tree.is_main ? $("push-confirm-cancel") : $("push-confirm-submit")).focus();
}

function worktreePushError(error, branch) {
  const message = errorMessage(error);
  if (message.includes("non_fast_forward")) {
    return `Push rejected for ${branch}: remote has newer commits (non-fast-forward).`;
  }
  if (message.includes("auth_failed")) {
    return `Push failed for ${branch}: Git authentication failed. Check your credentials.`;
  }
  if (message.includes("remote_error")) {
    return `Push failed for ${branch}: could not reach remote repository.`;
  }
  return `Push failed for ${branch}: ${message}`;
}

async function executeWorktreePush(project, tree) {
  if (!invoke || state.pushingWorktrees.has(tree.id)) return;
  state.pushingWorktrees.add(tree.id);
  setWorktreePushFeedback(tree.id, {
    kind: "pushing",
    message: `Uploading ${tree.branch}…`,
  });
  renderWorktrees();
  status(`Uploading ${tree.branch}…`);
  try {
    const result = await invoke("push_worktree", { worktreeId: tree.id });
    const msg = `Pushed ${result.branch} to ${result.remote}${result.set_upstream ? " (upstream set)" : ""}.`;
    setWorktreePushFeedback(tree.id, { kind: "success", message: msg });
    status(msg);
    void refreshRepository();
    if (state.githubEnabled) void refreshPullRequests(project.id);
  } catch (error) {
    const msg = worktreePushError(error, tree.branch);
    setWorktreePushFeedback(tree.id, { kind: "error", message: msg });
    status(msg, true);
  } finally {
    state.pushingWorktrees.delete(tree.id);
    renderWorktrees();
  }
}

function setupPushConfirmDialog() {
  const dialog = $("push-confirm-dialog");
  $("push-confirm-cancel").addEventListener("click", () => {
    state.pendingPush = null;
    dialog.close();
  });
  dialog.addEventListener("cancel", () => {
    state.pendingPush = null;
  });
  $("push-confirm-form").addEventListener("submit", event => {
    event.preventDefault();
    const target = state.pendingPush;
    state.pendingPush = null;
    dialog.close();
    if (target) void executeWorktreePush(target.project, target.tree);
  });
}

const cleanupReasons = {
  merged: "merged",
  upstream_gone: "upstream gone",
  prunable: "prunable",
};
const cleanupDetails = {
  protected: "protected",
  dirty: "uncommitted changes",
  unpushed: "unpushed commits",
  locked: "locked",
  not_found: "no longer found",
  changed: "changed since listed",
  stale_worktree_record: "select stale worktree records too",
  branch_not_fully_merged: "not merged into local main — update it and retry",
  worktree_remove_failed: "could not remove the worktree — check whether another app is using the folder",
  worktree_remove_timeout: "worktree removal timed out — Fetch to reload candidates",
  branch_delete_failed: "could not delete the local branch",
  prune_failed: "could not prune stale worktree records",
  up_to_date: "already up to date",
  diverged: "has local commits",
  update_failed: "could not fast-forward the branch",
};

function cleanupItemKey({ kind, worktree_id, branch }) {
  return JSON.stringify([kind, worktree_id, branch]);
}

function cleanupItemName(item) {
  if (item.kind === "stale_worktrees") return `Stale worktree records (${item.stale_count})`;
  return item.branch ?? `HEAD@${item.head_sha.slice(0, 7) || "(unborn)"}`;
}

function cleanupResultText({ outcome, detail }) {
  const label = outcome[0].toUpperCase() + outcome.slice(1);
  return detail ? `${label} — ${cleanupDetails[detail]}` : label;
}

function cleanupRow(row, title, availability) {
  const node = element(availability === "protected" ? "div" : "label", null, "cleanup-row");
  const content = element("span");
  if (availability !== "selectable") node.classList.add("is-unavailable");
  if (availability === "protected") {
    const lock = element("span", "🔒", "cleanup-lock");
    lock.setAttribute("role", "img");
    lock.setAttribute("aria-label", "Protected");
    lock.title = "Protected";
    node.append(lock);
    content.append(element("span", title));
  } else {
    const check = element("input");
    check.type = "checkbox";
    check.checked = row.selected;
    check.disabled = Boolean(state.cleanup.busy) || availability !== "selectable";
    check.setAttribute("aria-label", title);
    check.addEventListener("change", () => {
      row.selected = check.checked;
      updateCleanupControls();
    });
    node.append(check);
    content.append(element("span", title));
  }
  node.append(content);
  return { node, content };
}

function renderCleanupItem(project, row) {
  const { item } = row;
  const { node, content } = cleanupRow(row, `${project.name}: ${cleanupItemName(item)}`, item.status);
  if (item.worktree_name) node.title = item.worktree_name;
  const tags = element("span", null, "cleanup-tags");
  if (item.kind !== "stale_worktrees") tags.append(element("span", item.kind, "cleanup-kind"));
  const pr = item.pr;
  for (const reason of item.reasons) {
    const label = cleanupReasons[reason] ?? `PR #${pr.number} ${pr.state}`;
    tags.append(element("span", label, "cleanup-tag"));
  }
  if (pr && !item.reasons.includes(`pr_${pr.state}`)) {
    const suffix = pr.state === "open" ? "" : " · local commits differ";
    tags.append(element("span", `PR #${pr.number} ${pr.state}${suffix}`, "cleanup-tag"));
  }
  if (tags.childNodes.length) content.append(tags);
  if (item.blocked_by.length) {
    content.append(element("span", item.blocked_by.map(block => cleanupDetails[block]).join(" · "), "cleanup-note"));
  }
  if (row.result) content.append(element("span", row.result, "cleanup-note error"));
  return node;
}

function renderCleanup() {
  const { groups } = state.cleanup;
  const list = $("worktrees");
  list.replaceChildren();
  for (const group of groups.values()) {
    const { project, plan } = group;
    const section = element("section", null, "project-group cleanup-group");
    section.setAttribute("aria-label", project.name);
    if (group.bases.length) {
      const bases = element("div", null, "cleanup-base");
      for (const row of group.bases) {
        const { branch, behind, upstream, state: availability } = row.item;
        const title = `${project.name}: ${branch} — ${behind} behind ${upstream}`;
        const { node, content } = cleanupRow(row, title, availability === "updatable" ? "selectable" : "blocked");
        if (availability !== "updatable") {
          content.append(element("span", cleanupDetails[availability], "cleanup-note"));
        }
        bases.append(node);
      }
      const update = button("Update", () => void updateCleanupBases(group));
      update.dataset.cleanupUpdate = project.id;
      update.setAttribute("aria-label", `Update (${project.name})`);
      bases.append(update);
      section.append(bases);
    }
    for (const result of group.baseResults) {
      const style = result.outcome === "updated" ? "cleanup-result" : "error";
      section.append(element("div", `${project.name}: ${result.branch} — ${cleanupResultText(result)}`,
        `cleanup-note ${style}`));
    }
    if (group.error) section.append(element("div", group.error, "cleanup-note error"));
    if (plan?.fetch === "failed") {
      section.append(element("div", `${project.name}: Fetch failed. Showing candidates using existing refs.`, "cleanup-note error"));
    }
    if (plan && plan.github !== "ok" && plan.github !== "disabled") {
      section.append(element("div", `${project.name}: PR status unavailable (gh could not be used).`, "cleanup-note"));
    }
    section.append(...group.items.map(row => renderCleanupItem(project, row)));
    if (plan && !group.items.length) section.append(element("div", project.name + ": no cleanup items.", "project-empty"));
    list.append(section);
  }
  if (!groups.size && !state.cleanup.busy) note(list, "No projects to clean up.");
  updateCleanupControls();
}

function updateCleanupControls() {
  const { busy, groups } = state.cleanup;
  const rows = [...groups.values()].flatMap(group => group.items);
  const count = rows.filter(row => row.selected).length;
  $("toggle-cleanup").disabled = Boolean(busy);
  $("refresh").disabled = Boolean(busy);
  $("cleanup-fetch").disabled = Boolean(busy);
  $("cleanup-cancel").disabled = Boolean(busy);
  $("cleanup-default").disabled = Boolean(busy) || !rows.some(row => row.item.status === "selectable");
  $("cleanup-clear").disabled = Boolean(busy) || !count;
  $("cleanup-delete").disabled = Boolean(busy) || !count;
  $("cleanup-delete").textContent = `Delete (${count})`;
  for (const update of $("worktrees").querySelectorAll("[data-cleanup-update]")) {
    const { bases } = groups.get(update.dataset.cleanupUpdate);
    update.disabled = Boolean(busy) || !bases.some(row => row.selected);
  }
}

async function runCleanupOperation(message, operation) {
  const cleanup = state.cleanup;
  if (!cleanup || cleanup.busy) return;
  cleanup.busy = true;
  const feedback = $("cleanup-status");
  status(message, false, feedback);
  renderCleanup();
  try {
    status(await operation() ?? "", false, feedback);
  } catch (error) {
    status(errorMessage(error), true, feedback);
  } finally {
    cleanup.deletingWorktreeIds = null;
    cleanup.busy = false;
    renderCleanup();
  }
}

function cleanupRows(items, previous, key, selectable) {
  const selections = new Map(previous.filter(row => selectable(row.item)).map(row => [key(row.item), row.selected]));
  return items.map(item => ({
    item,
    selected: selectable(item) && (selections.get(key(item)) ?? item.selected_by_default),
  }));
}

async function loadCleanupPlans(fetch, projects = state.projects) {
  const { groups } = state.cleanup;
  if (projects === state.projects) {
    const ids = new Set(projects.map(project => project.id));
    for (const id of groups.keys()) if (!ids.has(id)) groups.delete(id);
  }
  await Promise.all(projects.map(async project => {
    const group = groups.get(project.id) ?? { items: [], bases: [], baseResults: [] };
    groups.set(project.id, group);
    group.project = project;
    try {
      const plan = await invoke("list_cleanup_candidates", { projectId: project.id, fetch });
      group.items = cleanupRows(plan.items, group.items, cleanupItemKey, item => item.status === "selectable");
      group.bases = cleanupRows(plan.base_branches, group.bases, item => item.branch, item => item.state === "updatable");
      group.plan = plan;
      group.error = "";
    } catch (error) {
      group.error = `${project.name}: Could not list cleanup candidates — ${errorMessage(error)}`;
    }
  }));
}

function updateCleanupBases(group) {
  return runCleanupOperation("Updating base branches…", async () => {
    const targets = group.bases.filter(row => row.selected).map(({ item: { branch, tip, upstream_tip } }) =>
      ({ branch, tip, upstream_tip }));
    const { items } = await invoke("update_base_branches", { projectId: group.project.id, targets });
    group.baseResults = items;
    renderCleanup();
    await loadCleanupPlans(false, [group.project]);
    await refreshRepository(true);
  });
}

function cleanupSelection() {
  return [...state.cleanup.groups.values()]
    .map(group => ({ group, rows: group.items.filter(row => row.selected) }))
    .filter(({ rows }) => rows.length);
}

function normalizeWorktreePath(path) {
  return String(path ?? "").replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

function selectedCleanupWorktrees(selection) {
  const worktreeIds = new Set();
  const worktreePaths = new Set();
  const labels = new Map();
  for (const { group, rows } of selection) {
    for (const { item } of rows) {
      if (item.kind !== "worktree" || !item.worktree_id) continue;
      worktreeIds.add(item.worktree_id);
      labels.set(item.worktree_id, `${group.project.name}: ${cleanupItemName(item)}`);
      const info = group.project.repo.worktrees.find(tree => tree.id === item.worktree_id);
      if (info?.path) worktreePaths.add(normalizeWorktreePath(info.path));
    }
  }
  return { worktreeIds, worktreePaths, labels };
}

function releaseDeletingWorktreeView(worktreeIds) {
  for (const id of worktreeIds) state.inlinePrompts.delete(id);
  if (!state.worktree || !worktreeIds.has(state.worktree.id)) return;
  if (state.draftTimer) {
    clearTimeout(state.draftTimer);
    state.draftTimer = null;
  }
  if (state.lspSyncTimer) {
    clearTimeout(state.lspSyncTimer);
    state.lspSyncTimer = null;
  }
  state.draftPending = null;
  state.editMode = false;
  state.commits = null;
  state.changes = [];
  state.diagnostics.clear();
  state.worktree = null;
  clearViewer();
  updateProjectBar();
  renderDebugConsole();
}

async function confirmCleanup(terminal) {
  const selection = cleanupSelection();
  if (!selection.length || state.cleanup.busy) return;
  $("cleanup-confirm-items").replaceChildren(...selection.flatMap(({ group, rows }) =>
    rows.map(({ item }) => {
      let kind = "";
      if (item.kind === "branch") kind = " (local branch)";
      if (item.kind === "worktree") kind = item.branch ? " (worktree and local branch)" : " (worktree)";
      return element("li", `${group.project.name}: ${cleanupItemName(item)}${kind}`);
    })));
  const bases = selection.flatMap(({ group }) =>
    group.bases.filter(({ item }) => item.state === "updatable").map(({ item }) =>
      element("li", `${group.project.name}: Local ${item.branch} is behind ${item.upstream}. Some branches may fail to delete. Use Update first.`)));
  $("cleanup-confirm-bases").replaceChildren(...bases);
  $("cleanup-confirm-bases").hidden = !bases.length;

  const { worktreeIds, worktreePaths, labels } = selectedCleanupWorktrees(selection);
  const openItems = [];
  if (state.worktree && worktreeIds.has(state.worktree.id)) {
    const label = labels.get(state.worktree.id) ?? state.worktree.branch;
    const fileNote = state.selection?.path ? ` (${state.selection.path})` : "";
    const unsavedNote = (state.editMode || state.drafts.size > 0) ? " · unsaved edits" : "";
    openItems.push(`${label} — Active viewer${fileNote}${unsavedNote}`);
  }
  const openTabs = terminal.getOpenWorktreeTabs(worktreeIds, worktreePaths);
  for (const tab of openTabs) {
    const label = labels.get(tab.worktreeId) ?? tab.worktreeLabel;
    const phaseNote = tab.phase === "running" || tab.phase === "starting" ? "running" : tab.phase;
    openItems.push(`${label} — Terminal tab: ${tab.title} (${phaseNote})`);
  }
  if (worktreeIds.size > 0 && invoke) {
    try {
      const usageList = await invoke("inspect_worktree_usage", { worktreeIds: [...worktreeIds] });
      for (const usage of usageList) {
        const label = labels.get(usage.worktree_id) ?? usage.worktree_id;
        if (usage.lsp_servers?.length) {
          openItems.push(`${label} — Language server (LSP): ${usage.lsp_servers.join(", ")}`);
        }
        if (usage.terminal_sessions_other_windows > 0) {
          const n = usage.terminal_sessions_other_windows;
          openItems.push(`${label} — Terminal session in another nod window (${n})`);
        }
      }
    } catch {
      // Proceed with frontend-detected open resources if backend usage lookup fails.
    }
  }
  const openBox = $("cleanup-confirm-open");
  $("cleanup-confirm-open-list").replaceChildren(...openItems.map(text => element("li", text)));
  openBox.hidden = openItems.length === 0;
  $("cleanup-confirm-title").textContent = openItems.length
    ? "Close open items and delete?"
    : "Delete selected items?";
  $("cleanup-confirm-effects").textContent = openItems.length
    ? "nod will close these open views, terminal tabs, and language servers first, then delete the selected worktrees. Remote branches will remain untouched."
    : "Remote branches will remain untouched.";
  $("cleanup-confirm-delete").textContent = openItems.length ? "Close & Delete" : "Delete";
  $("cleanup-confirm").showModal();
  $("cleanup-confirm-cancel").focus();
}

function deleteCleanupSelection(terminal) {
  return runCleanupOperation("Closing open items and deleting…", async () => {
    const selection = cleanupSelection();
    const { worktreeIds, worktreePaths } = selectedCleanupWorktrees(selection);
    state.cleanup.deletingWorktreeIds = worktreeIds;
    releaseDeletingWorktreeView(worktreeIds);
    const tabsStillOpen = await terminal.closeWorktreeTabs(worktreeIds, worktreePaths);
    let deleted = 0;
    let remaining = 0;
    for (const { group, rows } of selection) {
      const pending = rows.filter(row => {
        if (!tabsStillOpen.has(row.item.worktree_id)) return true;
        row.result = "Skipped — could not close all nod terminal tabs for this worktree";
        remaining++;
        return false;
      });
      // Prune first so branches with stale checkout records can be deleted in any batch.
      pending.sort((a, b) => Number(b.item.kind === "stale_worktrees") - Number(a.item.kind === "stale_worktrees"));
      for (let start = 0; start < pending.length; start += 200) {
        const batch = pending.slice(start, start + 200);
        const targets = batch.map(({ item: { kind, worktree_id, branch } }) => ({ kind, worktree_id, branch }));
        try {
          const { items } = await invoke("delete_cleanup_items", { projectId: group.project.id, targets });
          const results = new Map(items.map(result => [cleanupItemKey(result.target), result]));
          const removed = new Set();
          for (const row of batch) {
            const result = results.get(cleanupItemKey(row.item));
            if (result?.outcome === "deleted") {
              removed.add(row);
              deleted++;
            } else {
              row.result = result ? cleanupResultText(result) : "Failed — no result returned";
              remaining++;
            }
          }
          group.items = group.items.filter(row => !removed.has(row));
        } catch (error) {
          for (const row of batch) row.result = `Failed — ${errorMessage(error)}`;
          remaining += batch.length;
        }
      }
    }
    let refreshed;
    do {
      refreshed = await refreshRepository(true, null, { afterCleanupDelete: true });
    } while (refreshed === false);
    const summary = `Deleted ${deleted} · ${remaining} skipped or failed.`;
    return refreshed ? summary : summary + " Could not refresh worktrees.";
  });
}

function setupCleanup(terminal) {
  const dialog = $("cleanup-confirm");
  const toggle = $("toggle-cleanup");
  function toggleCleanup() {
    if (state.cleanup?.busy || changingProjects) return;
    const opening = !state.cleanup;
    const deferredProjectId = state.cleanup?.deferredProjectId;
    state.cleanup = opening ? { groups: new Map(), busy: false } : null;
    toggle.setAttribute("aria-pressed", String(opening));
    for (const id of ["cleanup-actions", "cleanup-status"]) $(id).hidden = !opening;
    $("add-project").hidden = opening;
    if (opening) {
      ++state.worktreeNavigation;
      state.worktreeButtons.clear();
      void runCleanupOperation("Loading cleanup candidates…", () => loadCleanupPlans(false));
    } else {
      renderWorktrees();
      toggle.focus({ preventScroll: true });
      void refreshRepository(true, deferredProjectId);
    }
  }
  toggle.addEventListener("click", toggleCleanup);
  $("cleanup-cancel").addEventListener("click", toggleCleanup);
  $("cleanup-fetch").addEventListener("click", () => {
    void runCleanupOperation("Fetching cleanup candidates…", () => loadCleanupPlans(true));
  });
  for (const [id, useDefault] of [["cleanup-default", true], ["cleanup-clear", false]]) {
    $(id).addEventListener("click", () => {
      for (const group of state.cleanup.groups.values()) {
        for (const row of group.items) {
          row.selected = useDefault && row.item.status === "selectable" && row.item.selected_by_default;
        }
      }
      renderCleanup();
    });
  }
  $("cleanup-delete").addEventListener("click", () => { void confirmCleanup(terminal); });
  $("cleanup-confirm-cancel").addEventListener("click", () => dialog.close());
  $("cleanup-confirm-form").addEventListener("submit", event => {
    event.preventDefault();
    dialog.close();
    void deleteCleanupSelection(terminal);
  });
}

// Repository Root row: always first in the group, no progress bar and no Alt+1..9 number.
function rootRow(project) {
  const key = "root:" + project.id;
  const selected = state.root?.projectId === project.id;
  const item = button(null, () => {
    if (!selected) selectRoot(project.id);
  }, "worktree repository-root");
  item.title = project.repo.root_dir;
  item.setAttribute("aria-pressed", String(selected));
  const icon = $("panel-icons").content.querySelector('[data-icon="worktree-files"] svg').cloneNode(true);
  icon.classList.add("root-icon");
  const name = element("span", null, "worktree-name");
  name.append(icon, element("span", project.name + ": ", "worktree-project"), "Repository Root");
  const hint = project.id === state.project?.id ? "Alt+0 · " : "";
  item.append(name, element("small", hint + (project.repo.is_bare ? "bare parent" : "repository top")));
  state.worktreeButtons.set(key, item);
  const row = element("div", null, "worktree-row");
  row.dataset.key = key;
  row.append(item);
  return row;
}

function selectionTarget() {
  if (state.root) return { kind: "root", projectId: state.root.projectId };
  return state.worktree ? { kind: "worktree", id: state.worktree.id } : null;
}

const githubUnavailable = {
  gh_not_found: "Install GitHub CLI (gh) and make sure it is on PATH.",
  not_authenticated: "Run gh auth login to sign in to GitHub.",
  not_github_repo: "This project has no GitHub remote that gh can use.",
  no_worktree: "This project has no worktree where gh can run.",
};
const reviewStates = {
  approved: { icon: "✓", label: "Approved" },
  changes_requested: { icon: "!", label: "Changes requested" },
  review_required: { icon: "◇", label: "Review required" },
};
const ciStates = {
  success: { icon: "✓", label: "CI passed" },
  failure: { icon: "×", label: "CI failed" },
  pending: { icon: "◷", label: "CI running" },
};

function normalizeProjectKey(raw) {
  if (typeof raw !== "string") return "";
  let s = raw.replaceAll("\\", "/");
  if (s.startsWith("//?/")) s = s.slice(4);
  if (/^[a-z]:/.test(s)) s = s[0].toUpperCase() + s.slice(1);
  while (s.length > 1 && s.endsWith("/") && !/^[A-Za-z]:\/$/.test(s)) {
    s = s.slice(0, -1);
  }
  return s;
}

function projectPollOverride(project) {
  const key = normalizeProjectKey(project?.repo?.root_dir);
  if (!key) return null;
  const overrides = state.githubProjectPollIntervals;
  if (overrides && Object.hasOwn(overrides, key) && Number.isInteger(overrides[key])) {
    return overrides[key];
  }
  return null;
}

function effectivePollInterval(project) {
  return projectPollOverride(project) ?? state.githubPollInterval;
}

function pullRequestState(projectId) {
  if (!state.pullRequests.has(projectId)) {
    state.pullRequests.set(projectId, {
      byWorktree: new Map(),
      operations: new Map(),
      pollTimer: null,
      pollStartedAt: null,
      pollExpired: false,
    });
  }
  return state.pullRequests.get(projectId);
}

function clearPollTimer(cache) {
  if (cache?.pollTimer != null) {
    clearTimeout(cache.pollTimer);
    cache.pollTimer = null;
  }
}

function stopPullRequestPolling(projectId, { expired = false } = {}) {
  const cache = state.pullRequests.get(projectId);
  if (!cache) return;
  clearPollTimer(cache);
  cache.pollStartedAt = expired ? cache.pollStartedAt : null;
  cache.pollExpired = expired;
}

function stopAllPullRequestPolling() {
  for (const projectId of state.pullRequests.keys()) {
    stopPullRequestPolling(projectId);
  }
}

function pruneRemovedProjectPolling() {
  const active = new Set(state.projects.map(project => project.id));
  for (const projectId of state.pullRequests.keys()) {
    if (!active.has(projectId)) {
      stopPullRequestPolling(projectId);
      state.pullRequests.delete(projectId);
    }
  }
}

function schedulePullRequestPolling(projectId, { isError = false } = {}) {
  const cache = state.pullRequests.get(projectId);
  const project = state.projects.find(item => item.id === projectId);
  if (!cache || !project) {
    stopPullRequestPolling(projectId);
    return;
  }
  const intervalMinutes = effectivePollInterval(project);
  if (!state.githubEnabled || intervalMinutes <= 0) {
    stopPullRequestPolling(projectId);
    return;
  }
  if (isError) {
    if (cache.pollStartedAt == null || cache.pollExpired) return;
  } else {
    const hasPending = cache.response?.status === "ok"
      && cache.response.items.some(pr => pr.ci_state === "pending");
    if (!hasPending) {
      stopPullRequestPolling(projectId);
      return;
    }
    if (cache.pollExpired) {
      clearPollTimer(cache);
      return;
    }
    if (cache.pollStartedAt == null) cache.pollStartedAt = Date.now();
  }
  const remaining = CI_POLL_MAX_DURATION_MS - (Date.now() - cache.pollStartedAt);
  if (remaining <= 0) {
    stopPullRequestPolling(projectId, { expired: true });
    return;
  }
  clearPollTimer(cache);
  const delay = Math.min(intervalMinutes * 60_000, remaining);
  cache.pollTimer = setTimeout(() => {
    cache.pollTimer = null;
    const currentProject = state.projects.find(item => item.id === projectId);
    if (!state.githubEnabled || !currentProject || effectivePollInterval(currentProject) <= 0) {
      stopPullRequestPolling(projectId);
      if (state.project?.id === projectId) renderPullRequests();
      return;
    }
    if (cache.pollStartedAt != null && Date.now() - cache.pollStartedAt >= CI_POLL_MAX_DURATION_MS) {
      stopPullRequestPolling(projectId, { expired: true });
      if (state.project?.id === projectId) renderPullRequests();
      return;
    }
    void refreshPullRequests(projectId, { fromPoll: true });
  }, delay);
}

function rescheduleAllPullRequests() {
  pruneRemovedProjectPolling();
  for (const project of state.projects) {
    schedulePullRequestPolling(project.id);
  }
}

function refreshPullRequests(projectId = state.project?.id, { fromPoll = false } = {}) {
  if (!invoke || !state.githubEnabled || !projectId) return;
  const cache = pullRequestState(projectId);
  if (!fromPoll) {
    clearPollTimer(cache);
    cache.pollStartedAt = null;
    cache.pollExpired = false;
  }
  if (cache.pending) return cache.pending;
  cache.listError = "";
  cache.pending = invoke("list_pull_requests", { projectId }).then(response => {
    cache.response = response;
    cache.byWorktree.clear();
    for (const pr of response.items) {
      if (pr.local_worktree_id && !cache.byWorktree.has(pr.local_worktree_id)) {
        cache.byWorktree.set(pr.local_worktree_id, pr);
      }
    }
    if (state.githubEnabled) renderWorktrees();
    schedulePullRequestPolling(projectId);
  }).catch(error => {
    cache.listError = `Could not refresh pull requests. ${errorMessage(error)}`;
    schedulePullRequestPolling(projectId, { isError: true });
  }).finally(() => {
    cache.pending = null;
    if (state.project?.id === projectId) renderPullRequests();
  });
  if (state.project?.id === projectId) renderPullRequests();
  return cache.pending;
}

function refreshAllPullRequests() {
  for (const project of state.projects) void refreshPullRequests(project.id);
}

function labelControl(node, label, title = label) {
  node.setAttribute("aria-label", label);
  node.title = title;
  return node;
}

function pullRequestAction(text, kind, label, action, title = label) {
  const control = button(text, event => {
    event.stopPropagation();
    if (state.githubEnabled && control.getAttribute("aria-disabled") !== "true") void action();
  }, "pr-action");
  control.dataset.prControl = kind;
  return labelControl(control, label, title);
}

function pullRequestNumber(projectId, pr, details = pr.title) {
  return pullRequestAction(`#${pr.number}`, "number", `Open on GitHub · #${pr.number}`,
    () => openPullRequestUrl(projectId, pr.url), `Open on GitHub · ${details}`);
}

function failedCiRuns(pr) {
  const byRun = new Map();
  for (const check of pr.failed_checks ?? []) {
    if (!check.run_id) continue;
    const entry = byRun.get(check.run_id) ?? {
      runId: check.run_id,
      workflowName: check.workflow_name ?? null,
      checkNames: [],
      url: check.url ?? pr.ci_url ?? null,
    };
    if (check.name && !entry.checkNames.includes(check.name)) entry.checkNames.push(check.name);
    if (!entry.workflowName && check.workflow_name) entry.workflowName = check.workflow_name;
    byRun.set(check.run_id, entry);
  }
  return [...byRun.values()];
}

function worktreeTargetForPr(projectId, pr) {
  const project = state.projects.find(item => item.id === projectId);
  const matched = pr?.local_worktree_id
    ? project?.repo.worktrees.find(tree => tree.id === pr.local_worktree_id)
    : null;
  if (matched) return { worktreeId: matched.id, worktreePath: matched.path };
  if (state.worktree) return { worktreeId: state.worktree.id, worktreePath: state.worktree.path };
  return null;
}

async function rerunFailedCiRun(projectId, runId, { onStatus } = {}) {
  if (!invoke || !projectId || !runId) return false;
  onStatus?.("Triggering rerun of failed CI jobs…", false);
  try {
    await invoke("rerun_failed_ci", { projectId, runId });
    onStatus?.("Triggered rerun of failed jobs. Polling CI status…", false);
    status("Triggered rerun of failed CI jobs.");
    void refreshPullRequests(projectId);
    return true;
  } catch (error) {
    const msg = `Could not rerun failed jobs. ${errorMessage(error)}`;
    onStatus?.(msg, true);
    reportPullRequestError(projectId, msg);
    return false;
  }
}

async function rerunFailedCiForPr(projectId, pr) {
  const runs = failedCiRuns(pr);
  if (!runs.length) {
    openCiFailureDialog(projectId, pr);
    return;
  }
  const cache = pullRequestState(projectId);
  const opKey = `rerun-${pr.number}`;
  if (cache.operations.has(opKey)) return;
  cache.operations.add(opKey);
  renderPullRequests();
  renderWorktrees();
  try {
    let ok = 0;
    for (const run of runs) {
      if (await rerunFailedCiRun(projectId, run.runId)) ok += 1;
    }
    if (ok) status(`Rerunning failed jobs for PR #${pr.number} (${ok} workflow${ok > 1 ? "s" : ""}).`);
  } finally {
    cache.operations.delete(opKey);
    renderPullRequests();
    renderWorktrees();
  }
}

async function loadCiFailureRun(dialogState, run) {
  const meta = $("ci-log-meta");
  const statusEl = $("ci-log-status");
  const excerptEl = $("ci-log-excerpt");
  const sendBtn = $("ci-log-send");
  const copyBtn = $("ci-log-copy");
  const rerunBtn = $("ci-log-rerun");
  const ghBtn = $("ci-log-open-github");

  dialogState.activeRun = run;
  dialogState.excerpt = "";
  const checkLabel = run.checkNames.join(", ") || "Failed check";
  meta.textContent = `PR #${dialogState.pr.number} · ${run.workflowName ? run.workflowName + " · " : ""}${checkLabel} (run #${run.runId})`;
  ghBtn.hidden = !run.url;
  rerunBtn.disabled = false;
  sendBtn.disabled = true;
  copyBtn.disabled = true;
  excerptEl.textContent = "";
  status("Fetching failed CI log and extracting error excerpts…", false, statusEl);

  const req = ++dialogState.request;
  try {
    const result = await invoke("get_ci_failure_log", {
      projectId: dialogState.projectId,
      runId: run.runId,
      workflowName: run.workflowName,
      checkNames: run.checkNames,
    });
    if (dialogState.request !== req) return;
    dialogState.excerpt = result.excerpt;
    dialogState.result = result;
    const summary = result.excerpt
      ? `Extracted ${result.excerpt_lines} error lines from ${result.total_lines} raw lines${result.truncated ? " (capped for token budget)" : ""}.`
      : `Log downloaded (${result.total_lines} lines), no failed output found.`;
    status(summary, false, statusEl);
    excerptEl.textContent = result.excerpt || "(No failed log output returned by GitHub Actions.)";
    sendBtn.disabled = !result.excerpt;
    copyBtn.disabled = !result.excerpt;
  } catch (error) {
    if (dialogState.request !== req) return;
    status(`Could not load CI failure log. ${errorMessage(error)}`, true, statusEl);
    excerptEl.textContent = "";
  }
}

function openCiFailureDialog(projectId, pr) {
  const dialog = $("ci-log-dialog");
  const runsBar = $("ci-log-runs");
  const meta = $("ci-log-meta");
  const statusEl = $("ci-log-status");
  const excerptEl = $("ci-log-excerpt");
  const sendBtn = $("ci-log-send");
  const copyBtn = $("ci-log-copy");
  const rerunBtn = $("ci-log-rerun");
  const ghBtn = $("ci-log-open-github");

  const runs = failedCiRuns(pr);
  const dialogState = {
    projectId,
    pr,
    runs,
    activeRun: null,
    result: null,
    excerpt: "",
    request: 0,
  };
  state.ciLogState = dialogState;
  runsBar.replaceChildren();
  runsBar.hidden = runs.length <= 1;

  if (!runs.length) {
    const names = (pr.failed_checks ?? []).map(c => c.name).join(", ");
    meta.textContent = `PR #${pr.number}${names ? " · " + names : ""}`;
    status("This failed check does not expose a GitHub Actions run ID (external CI).", true, statusEl);
    excerptEl.textContent = pr.ci_url ? `Check URL: ${pr.ci_url}` : "No Actions run ID available.";
    sendBtn.disabled = true;
    copyBtn.disabled = true;
    rerunBtn.disabled = true;
    ghBtn.hidden = !pr.ci_url;
    dialog.showModal();
    return;
  }

  for (const run of runs) {
    const label = run.workflowName || run.checkNames[0] || `Run #${run.runId}`;
    const btn = button(label, () => {
      for (const child of runsBar.children) child.setAttribute("aria-pressed", String(child === btn));
      void loadCiFailureRun(dialogState, run);
    });
    btn.setAttribute("aria-pressed", String(run === runs[0]));
    runsBar.append(btn);
  }
  dialog.showModal();
  void loadCiFailureRun(dialogState, runs[0]);
}

function setupCiFailureDialog() {
  const dialog = $("ci-log-dialog");
  $("close-ci-log").addEventListener("click", () => dialog.close());
  $("ci-log-open-github").addEventListener("click", () => {
    const url = state.ciLogState?.activeRun?.url ?? state.ciLogState?.pr?.ci_url;
    if (url && state.ciLogState) void openPullRequestUrl(state.ciLogState.projectId, url);
  });
  $("ci-log-copy").addEventListener("click", async () => {
    const text = state.ciLogState?.excerpt;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      status("Copied CI error excerpt.", false, $("ci-log-status"));
    } catch (error) {
      status(errorMessage(error), true, $("ci-log-status"));
    }
  });
  $("ci-log-rerun").addEventListener("click", async () => {
    const ds = state.ciLogState;
    if (!ds?.activeRun) return;
    const btn = $("ci-log-rerun");
    btn.disabled = true;
    try {
      await rerunFailedCiRun(ds.projectId, ds.activeRun.runId, {
        onStatus: (msg, isErr) => status(msg, isErr, $("ci-log-status")),
      });
    } finally {
      btn.disabled = false;
    }
  });
  $("ci-log-send").addEventListener("click", () => {
    const ds = state.ciLogState;
    if (!ds?.excerpt) return;
    const run = ds.activeRun;
    const checks = run?.checkNames?.length ? ` (${run.checkNames.join(", ")})` : "";
    const workflow = run?.workflowName ? `${run.workflowName}` : "CI";
    const prompt = `CI failed on PR #${ds.pr.number} [${workflow}${checks}]. Please investigate and fix these errors:\n\n\`\`\`\n${ds.excerpt}\n\`\`\`\n`;
    const target = worktreeTargetForPr(ds.projectId, ds.pr);
    const sent = terminalApi?.pasteText(prompt, layoutApi.showTerminal, target);
    if (sent) dialog.close();
    else status("Open a terminal tab for this worktree first.", true, $("ci-log-status"));
  });
}

function pullRequestIndicators(projectId, pr) {
  const indicators = [];
  const review = reviewStates[pr.review_decision];
  if (review) {
    const icon = element("span", review.icon, `pr-indicator pr-review ${pr.review_decision}`);
    icon.setAttribute("role", "img");
    indicators.push(labelControl(icon, review.label));
  }
  const ci = ciStates[pr.ci_state];
  if (ci) {
    let icon;
    if (pr.ci_state === "failure") {
      icon = pullRequestAction(
        ci.icon,
        "ci",
        "Inspect CI failure logs in nod",
        () => openCiFailureDialog(projectId, pr),
        "CI failed · View error excerpt / send to terminal / rerun",
      );
    } else if (pr.ci_url) {
      icon = pullRequestAction(ci.icon, "ci", `Open CI · ${ci.label}`, () => openPullRequestUrl(projectId, pr.ci_url));
    } else {
      icon = labelControl(element("span", ci.icon), ci.label);
      icon.setAttribute("role", "img");
      icon.addEventListener("click", event => event.stopPropagation());
    }
    icon.classList.add("pr-indicator", "pr-ci", pr.ci_state);
    indicators.push(icon);
    if (pr.ci_state === "failure" && failedCiRuns(pr).length) {
      const busy = state.pullRequests.get(projectId)?.operations.has(`rerun-${pr.number}`);
      const rerun = pullRequestAction(
        busy ? "…" : "↻",
        "ci-rerun",
        `Rerun failed CI jobs for PR #${pr.number}`,
        () => rerunFailedCiForPr(projectId, pr),
      );
      rerun.classList.add("pr-indicator", "pr-ci-rerun");
      if (busy) rerun.setAttribute("aria-disabled", "true");
      indicators.push(rerun);
    }
  }
  return indicators;
}

function pullRequestUpdate(projectId, number, worktreeId, fromWorktrees = false) {
  const busy = state.pullRequests.get(projectId)?.operations.has(String(number));
  const label = `${busy ? "Updating" : "Update"} PR #${number}`;
  const control = pullRequestAction(busy ? "…" : "↻", "update", label,
    () => updatePullRequest(projectId, number, worktreeId, fromWorktrees));
  control.classList.add("pr-indicator");
  if (busy) control.setAttribute("aria-disabled", "true");
  return control;
}

function renderPullRequests() {
  const project = state.project;
  const cache = state.pullRequests.get(project?.id);
  const list = $("pull-requests-list");
  const projectName = $("pull-requests-project");
  projectName.textContent = project?.name ?? "";
  projectName.title = projectName.textContent;
  const refresh = $("refresh-pull-requests");
  refresh.disabled = !state.githubEnabled || !project;
  refresh.setAttribute("aria-disabled", String(Boolean(cache?.pending)));
  const pollingBar = $("pull-requests-polling");
  const pollInput = $("pull-requests-poll-interval");
  const pollDefault = $("pull-requests-poll-default");
  const pollState = $("pull-requests-poll-state");
  if (!state.githubEnabled || !project) {
    pollingBar.hidden = true;
  } else {
    pollingBar.hidden = false;
    const override = projectPollOverride(project);
    const effective = override ?? state.githubPollInterval;
    pollInput.placeholder = String(state.githubPollInterval);
    if (document.activeElement !== pollInput) {
      pollInput.value = override !== null ? String(override) : "";
    }
    pollInput.disabled = state.savingProjectPoll;
    pollDefault.hidden = override === null;
    pollDefault.disabled = state.savingProjectPoll;
    pollDefault.title = `Use default (${state.githubPollInterval}m)`;
    pollState.textContent = cache?.pollExpired
      ? "Polling stopped (1h limit)"
      : cache?.pollTimer != null
        ? `Polling every ${effective}m`
        : effective === 0
          ? "Auto-poll off"
          : "";
  }
  list.setAttribute("aria-busy", String(Boolean(cache?.pending)));
  const unavailable = githubUnavailable[cache?.response?.status];
  const activity = $("activity-pull-requests");
  if (activity) {
    activity.classList.toggle("pr-unavailable", Boolean(unavailable));
    labelControl(activity, unavailable ? `Pull Requests · ${unavailable}` : "Pull Requests");
  }
  const feedback = $("pull-requests-status");
  const message = [cache?.actionError, cache?.listError].filter(Boolean).join(" ");
  status(message, Boolean(message), feedback);
  feedback.hidden = !message;
  if (!state.githubEnabled || !project || unavailable || !cache?.response?.items.length) {
    const empty = unavailable || (!project ? "Select a project to see its pull requests."
      : cache?.pending ? "Loading pull requests…" : cache?.response ? "No open pull requests." : "");
    if (empty) note(list, empty);
    else list.replaceChildren();
    return;
  }
  const focused = document.activeElement;
  const focusedRow = focused?.closest(".pr-row");
  const focusedControl = focused?.dataset.prControl;
  let nextFocus;
  list.replaceChildren(...cache.response.items.map(pr => {
    const row = element("div", null, "pr-row");
    row.dataset.number = pr.number;
    row.dataset.projectId = project.id;
    const select = () => selectPullRequest(project.id, pr);
    row.addEventListener("click", () => void select());
    const summary = element("div", null, "pr-summary");
    const title = element("button", pr.title || `Pull request #${pr.number}`, "pr-title");
    title.type = "button";
    title.title = title.textContent;
    title.dataset.prControl = "select";
    summary.append(pullRequestNumber(project.id, pr), title);
    const meta = element("div", null, "pr-meta");
    if (pr.author) meta.append(element("span", pr.author));
    if (pr.is_draft) meta.append(element("span", "Draft", "pr-tag"));
    meta.append(...pullRequestIndicators(project.id, pr));
    if (pr.local_worktree_id) meta.append(element("span", "Local", "pr-tag"));
    const operation = cache.operations.get(String(pr.number));
    if (operation) {
      title.setAttribute("aria-disabled", "true");
      const progress = element("span", operation, "pr-progress");
      progress.setAttribute("role", "status");
      meta.append(progress);
    }
    if (pr.is_imported) meta.append(pullRequestUpdate(project.id, pr.number, pr.local_worktree_id));
    row.append(summary, meta);
    if (focusedRow?.dataset.projectId === project.id && focusedRow.dataset.number === row.dataset.number) {
      nextFocus = row.querySelector(`[data-pr-control="${focusedControl}"]`) ?? title;
    }
    return row;
  }));
  nextFocus?.focus({ preventScroll: true });
}

function reportPullRequestError(projectId, message, fromWorktrees = false) {
  pullRequestState(projectId).actionError = message;
  if (!state.githubEnabled) return;
  if (state.project?.id === projectId) renderPullRequests();
  if (fromWorktrees || state.project?.id !== projectId || $("panel-pull-requests").hidden) {
    status(message, true);
  }
}

async function openPullRequestUrl(projectId, url) {
  try {
    await invoke("open_github_url", { url });
  } catch (error) {
    reportPullRequestError(projectId, `Could not open GitHub. ${errorMessage(error)}`);
  }
}

function pullRequestError(error, number) {
  const message = errorMessage(error);
  if (message.includes("unknown_flag")) return "gh を更新してください。";
  if (message.includes("branch_exists")) {
    return `Branch pr/${number} already exists. Delete it with \`git branch -D pr/${number}\` and try again.`;
  }
  if (message.includes("not_fast_forward")) return "Update refused because the branch cannot fast-forward.";
  if (message.includes("uncommitted changes")) return "Update refused because the worktree has uncommitted changes.";
  return message;
}

async function runPullRequestOperation(projectId, number, progress, action, fromWorktrees = false) {
  const cache = pullRequestState(projectId);
  const key = String(number);
  if (!state.githubEnabled || cache.operations.has(key)) return;
  const previousError = cache.actionError;
  cache.actionError = "";
  if (previousError && $("status").textContent === previousError) status("");
  cache.operations.set(key, progress);
  renderPullRequests();
  renderWorktrees();
  try {
    await action();
  } catch (error) {
    reportPullRequestError(projectId, pullRequestError(error, number), fromWorktrees);
  } finally {
    cache.operations.delete(key);
    renderPullRequests();
    renderWorktrees();
  }
}

async function refreshAfterPullRequestChange(projectId, updatedWorktreeId = null) {
  const cache = pullRequestState(projectId);
  // A list started before the Git operation completed may still carry the old worktree mapping.
  void Promise.resolve(cache.pending).then(() => {
    if (state.projects.some(project => project.id === projectId)) return refreshPullRequests(projectId);
  });
  let result;
  do {
    result = await refreshRepository(true, null, { updatedWorktreeId });
  } while (result === false);
  if (!result) throw new Error("Could not reload worktrees after the PR operation. Refresh Worktrees and try again.");
}

function selectPullRequest(projectId, pr) {
  const cache = pullRequestState(projectId);
  if (state.cleanup) return;
  if (!state.githubEnabled || projectId !== state.project?.id || cache.operations.has(String(pr.number))) return;
  const select = id => {
    const worktree = state.worktrees.find(tree => tree.id === id);
    if (!worktree) throw new Error("The worktree is unavailable. Refresh pull requests and try again.");
    const hasRange = Boolean(worktree.base_commit_sha && worktree.head_sha);
    const sameWorktree = worktree.id === state.worktree?.id;
    const scope = hasRange ? {
      scope: "range",
      baseRef: worktree.base_commit_sha,
      targetRef: worktree.head_sha,
    } : {
      scope: $("scope").value,
      baseRef: sameWorktree ? $("base-ref").value : "",
      targetRef: sameWorktree ? $("target-ref").value : "",
    };
    cache.actionError = "";
    selectWorktree(id, scope, projectId, hasRange);
    renderPullRequests();
  };
  if (pr.local_worktree_id) {
    try {
      select(pr.local_worktree_id);
    } catch (error) {
      reportPullRequestError(projectId, errorMessage(error));
    }
    return;
  }
  const navigation = ++state.worktreeNavigation;
  return runPullRequestOperation(projectId, pr.number, "Importing…", async () => {
    const result = await invoke("checkout_pull_request", { projectId, number: pr.number });
    await refreshAfterPullRequestChange(projectId);
    if (state.githubEnabled && state.worktreeNavigation === navigation) select(result.worktree_id);
  });
}

function updatePullRequest(projectId, number, worktreeId, fromWorktrees) {
  return runPullRequestOperation(projectId, number, "Updating…", async () => {
    await invoke("update_pull_request_worktree", { worktreeId });
    await refreshAfterPullRequestChange(projectId, worktreeId);
  }, fromWorktrees);
}

let changingProjects = false;

async function changeProjects(change, { cancelOnNull = false } = {}) {
  if (changingProjects || state.cleanup) return;
  changingProjects = true;
  $("add-project").disabled = true;
  $("refresh").disabled = true;
  $("toggle-cleanup").disabled = true;
  try {
    const result = await change();
    if (cancelOnNull && result === null) return;
    await refreshRepository(true, result?.id);
  } catch (error) {
    status(errorMessage(error), true);
  } finally {
    changingProjects = false;
    $("add-project").disabled = false;
    $("refresh").disabled = false;
    $("toggle-cleanup").disabled = !state.projects.length;
  }
}

function updateWorktreeProgress(item, tree, index) {
  const shortcut = index >= 0 && index < 9 ? `Alt+${index + 1} · ` : "";
  item.classList.toggle("review-complete", updateViewedCount(item.querySelector("small"),
    tree.viewed_count, tree.dirty_count, shortcut));
  const progress = item.querySelector("progress");
  progress.max = Math.max(1, tree.dirty_count);
  progress.value = tree.viewed_count;
}

function updateViewedCount(node, viewed, total, prefix = "") {
  const complete = total > 0 && viewed === total;
  node.textContent = `${prefix}${viewed}/${total} ${complete ? "· All viewed" : "viewed"}`;
  node.classList.toggle("review-complete", complete);
  return complete;
}

// A read started before a write may carry the old Viewed state.
async function readAfterViewedWrite(read) {
  let write, result;
  do {
    write = state.viewedWrite;
    await write;
    result = await read();
  } while (write !== state.viewedWrite);
  return result;
}

async function refreshRepository(reload = false, preferredProjectId = null,
  { allPullRequests = false, updatedWorktreeId = null, afterCleanupDelete = false } = {}) {
  const request = ++state.repoRequest;
  if (reload) status("Refreshing repository…");
  try {
    const workspace = await readAfterViewedWrite(() => invoke("get_workspace_context"));
    if (request !== state.repoRequest) return false;
    state.projects = workspace.projects;
    pruneRemovedProjectPolling();
    const cleanup = state.cleanup;
    if (cleanup && preferredProjectId) cleanup.deferredProjectId = preferredProjectId;
    const keepSelection = cleanup && !afterCleanupDelete;
    const currentProject = state.projects.find(item => item.id === state.project?.id);
    if (keepSelection && state.project && !currentProject) {
      updateHistoryButtons();
      if (reload) status("");
      return true;
    }
    const targetProjectId = (cleanup ? null : preferredProjectId) ?? state.project?.id;
    const project = state.projects.find(item => item.id === targetProjectId)
      ?? state.projects.find(item => item.id === workspace.active_project_id)
      ?? state.projects[0];
    if (afterCleanupDelete && !project?.repo.worktrees.length) {
      const other = state.projects.find(item => item.repo.worktrees.length);
      if (other) {
        const tree = other.repo.worktrees.find(tree => tree.branch === other.repo.default_branch) ?? other.repo.worktrees[0];
        const selected = selectWorktree(tree.id, null, other.id, false, true);
        updateHistoryButtons();
        if (reload && selected) status("");
        return selected;
      }
    }
    const sameProject = project?.id === state.project?.id;
    showProject(project, !allPullRequests);
    if (reload && sameProject) void loadProjectTree();
    updateHistoryButtons();
    const selected = state.worktrees.find(tree => tree.id === state.worktree?.id);
    const fallbackToWorktree = () => {
      if (keepSelection) return;
      const fallback = afterCleanupDelete
        ? state.worktrees.find(tree => tree.branch === project?.repo.default_branch)
        : null;
      selectWorktree((fallback ?? state.worktrees[0])?.id, null, project?.id, false, afterCleanupDelete);
    };
    if (state.root) {
      // Keep the Repository Root while its project is still the shown one.
      if (state.root.projectId !== project?.id) {
        fallbackToWorktree();
      } else {
        renderWorktrees();
        if (reload) {
          const selection = state.selection;
          void loadWorktreeFiles();
          if (selection) void openFile(selection.kind, selection.path, selection.search, false, selection.source);
        }
      }
    } else if (!selected) {
      fallbackToWorktree();
    } else {
      const scope = diffArgs();
      const pr = state.pullRequestRange;
      state.worktree = selected;
      updateProjectBar();
      if (updatedWorktreeId === selected.id && pr?.worktreeId === selected.id && scope?.scope === "range"
          && scope.baseRef === pr.baseRef && scope.targetRef === pr.targetRef
          && selected.base_commit_sha && selected.head_sha) {
        const range = { scope: "range", baseRef: selected.base_commit_sha, targetRef: selected.head_sha };
        restoreScope(range);
        state.pullRequestRange = { ...diffArgs(), projectId: project.id };
      }
      renderWorktrees();
      if (reload) {
        const selection = state.selection;
        void loadCommits(selected);
        void loadFiles();
        void loadWorktreeFiles();
        if (selection) void openFile(selection.kind, selection.path, selection.search, false, selection.source);
      }
    }
    if (allPullRequests) refreshAllPullRequests();
    if (reload) {
      status(state.worktree || state.root ? "" : project ? "No worktrees found." : "Add project to start reviewing.");
    }
    return true;
  } catch (error) {
    if (request !== state.repoRequest) return false;
    status(errorMessage(error), true);
  }
}

function updateProjectBar() {
  const node = $("repo-path");
  const path = state.project?.repo.root_dir ?? "";
  node.replaceChildren();
  if (state.worktree) {
    const wt = state.worktree;
    const label = wt.name && wt.branch && wt.name !== wt.branch
      ? `${wt.name} (${wt.branch})`
      : (wt.branch || wt.name);
    node.append(element("span", label, "repo-worktree-badge"));
    if (path) node.append(element("span", path, "repo-root-path"));
    node.title = `${label} · ${wt.path}`;
  } else if (state.root) {
    node.append(element("span", "Repository Root", "repo-worktree-badge is-root"));
    if (path) node.append(element("span", path, "repo-root-path"));
    node.title = path ? `Repository Root · ${path}` : "Repository Root";
  } else {
    if (path) node.append(element("span", path, "repo-root-path"));
    node.title = path;
  }
}

function showProject(project, fetchPullRequests = true) {
  const changed = project?.id !== state.project?.id;
  state.project = project;
  state.worktrees = project?.repo.worktrees ?? [];
  updateProjectBar();
  if (changed) {
    ++state.worktreeNavigation;
    void loadProjectTree();
    renderPullRequests();
    if (fetchPullRequests && project) void refreshPullRequests(project.id);
  }
}

function projectForWorktree(id) {
  return state.projects.find(project => project.repo.worktrees.some(tree => tree.id === id));
}

function selectWorktree(id, scopeArgs = null, projectId = null, fromPullRequest = false, afterCleanupDelete = false) {
  if (state.cleanup && !afterCleanupDelete) return false;
  const project = projectId
    ? state.projects.find(item => item.id === projectId)
    : projectForWorktree(id);
  if (id != null && !project?.repo.worktrees.some(tree => tree.id === id)) return false;
  const previous = JSON.stringify(selectionTarget());
  enterProject(project);
  state.root = null;
  state.worktree = state.worktrees.find(tree => tree.id === id) ?? null;
  applySelection(scopeArgs);
  state.pullRequestRange = fromPullRequest ? { ...diffArgs(), projectId } : null;
  if (state.worktree) void loadCommits(state.worktree);
  notifySelectionChanged(previous);
  return true;
}

// Repository Root: a light mode that never asks for the diff, commits or worktree tree.
function selectRoot(projectId) {
  if (state.cleanup) return false;
  const project = state.projects.find(item => item.id === projectId);
  if (!project) return false;
  const previous = JSON.stringify(selectionTarget());
  enterProject(project);
  state.worktree = null;
  state.root = { projectId };
  applySelection(null);
  state.pullRequestRange = null;
  notifySelectionChanged(previous);
  return true;
}

function enterProject(project) {
  ++state.worktreeNavigation;
  if (project && project !== state.project) {
    showProject(project);
    void invoke("get_repo_context", { projectId: project.id }).catch(error => {
      if (state.project?.id === project.id) status(errorMessage(error), true);
    });
  }
}

function applySelection(scopeArgs) {
  void flushDraftNow();
  state.editMode = false;
  state.commits = null;
  ++state.commitRequest;
  $("base-ref").replaceChildren();
  $("target-ref").replaceChildren();
  restoreScope(scopeArgs);
  updateProjectBar();
  renderWorktrees();
  updateProjectTreeWorktrees();
  clearViewer();
  void loadFiles();
  void loadWorktreeFiles();
  if (state.worktree) {
    void loadWorktreeDrafts(state.worktree.id);
    void loadWorktreeDiagnostics(state.worktree.id);
    void loadManualEdits(state.worktree.id);
  } else {
    renderDebugConsole();
  }
}

function notifySelectionChanged(previous) {
  if (previous === JSON.stringify(selectionTarget())) return;
  const root = state.root ? { projectId: state.root.projectId } : null;
  window.dispatchEvent(new CustomEvent("nod:worktree-changed", {
    detail: { worktree: state.worktree, root },
  }));
}

async function loadCommits(worktree) {
  const request = ++state.commitRequest;
  try {
    const commits = await invoke("list_worktree_commits", { worktreeId: worktree.id });
    if (request !== state.commitRequest) return;
    state.commits = commits;
    populateRefs();
    if ($("scope").value !== "uncommitted") {
      const previous = state.selection;
      void loadFiles();
      if (previous?.kind === "diff") void openFile("diff", previous.path, null, false);
    }
  } catch (error) {
    if (request === state.commitRequest) status(errorMessage(error), true);
  }
}

function populateRefs(scopeArgs = null) {
  const commits = state.commits ?? [];
  const target = $("target-ref");
  const base = $("base-ref");
  const previousTarget = scopeArgs ? scopeArgs.targetRef : target.value;
  const previousBase = scopeArgs ? scopeArgs.baseRef : base.value;
  const label = commit => `${commit.short_sha} · ${commit.subject}`;
  const mergeBase = state.worktree?.base_commit_sha;
  const baseOptions = mergeBase
    ? [option(`Merge base · ${mergeBase.slice(0, 7)}`, mergeBase)]
    : [];
  baseOptions.push(...commits.filter(commit => commit.sha !== mergeBase)
    .map(commit => option(label(commit), commit.sha)));
  const targetOptions = commits.map(commit => option(label(commit), commit.sha));
  for (const [options, ref] of [[baseOptions, previousBase], [targetOptions, previousTarget]]) {
    if (ref && !options.some(item => item.value === ref)) options.push(option(ref.slice(0, 7), ref));
  }
  base.replaceChildren(...baseOptions);
  target.replaceChildren(...targetOptions);
  if (previousBase) base.value = previousBase;
  target.value = previousTarget || commits.at(-1)?.sha || "";
}

function restoreScope(args) {
  $("scope").value = args?.scope ?? "uncommitted";
  $("scope").disabled = !state.worktree;
  $("refresh-changes").disabled = !state.worktree;
  populateRefs(args);
  updateScopeControls();
}

function updateScopeControls() {
  const scope = $("scope").value;
  $("base-control").hidden = scope !== "range";
  $("target-control").hidden = scope === "uncommitted";
  $("target-label").textContent = scope === "range" ? "To" : "Commit";
}

function diffArgs() {
  const scope = $("scope").value;
  const targetRef = scope === "uncommitted" ? null : $("target-ref").value;
  const baseRef = scope === "range" ? $("base-ref").value : null;
  if (!state.worktree || targetRef === "" || baseRef === "") return null;
  return { worktreeId: state.worktree.id, scope, targetRef, baseRef };
}

function viewedTarget({ scope, baseRef, targetRef }) {
  // Ref options carry full SHAs from the backend, so these keys match DiffDetail.target_ref.
  if (scope === "uncommitted") return "WORKTREE";
  return scope === "range" ? `${baseRef}..${targetRef}` : targetRef;
}

function note(container, message) {
  container.replaceChildren(element("p", message, "empty"));
}

async function loadFiles() {
  const request = ++state.listRequest;
  const list = $("file-list");
  const args = diffArgs();
  state.changes = [];
  $("mark-all").disabled = true;
  $("changed-count").textContent = "";

  if (!args) {
    const message = state.root ? "Repository Root has no diff."
      : !state.worktree ? "No worktrees."
      : state.commits ? "No commits available." : "Loading commits…";
    note(list, message);
    updateAllDiffsButton();
    if (state.allDiffs) openAllDiffs();
    return;
  }
  note(list, "Loading files…");
  try {
    const files = await readAfterViewedWrite(() => invoke("list_worktree_diff", args));
    if (request !== state.listRequest) return;
    state.changes = files;
    renderChanges(args);
    if (state.allDiffs) openAllDiffs();
  } catch (error) {
    if (request !== state.listRequest) return;
    const message = errorMessage(error);
    note(list, message);
    updateAllDiffsButton();
    if (state.allDiffs) {
      openAllDiffs();
      note($("viewer-content"), message);
    }
    const pr = state.pullRequestRange;
    if (state.githubEnabled && pr?.worktreeId === args.worktreeId && args.scope === "range"
        && pr.baseRef === args.baseRef && pr.targetRef === args.targetRef) {
      reportPullRequestError(pr.projectId, `Could not load the pull request diff. ${message}`);
    }
  }
}

// Re-read the diff list (and the open diff) without collapsing the Worktree Files tree.
function refreshChangedFiles() {
  const worktree = state.worktree;
  if (!worktree) return;
  const selection = state.selection;
  void refreshRepository(); // worktree progress counts
  if ($("scope").value === "uncommitted") {
    void loadFiles();
    if (selection?.kind === "diff") void openFile("diff", selection.path, selection.search, false);
  } else {
    void loadCommits(worktree); // also reloads the list and the open diff
  }
}

async function loadWorktreeFiles() {
  const request = ++state.treeRequest;
  const list = $("worktree-file-list");
  const worktreeId = state.worktree?.id;
  const root = state.root;
  $("worktree-files-title").textContent = root ? "Repository Root" : "Worktree Files";
  $("root-actions").hidden = !root;
  list.removeAttribute("title");
  if (root) {
    void loadRootFiles(list, root.projectId, () => request === state.treeRequest);
    return;
  }
  if (!worktreeId) {
    note(list, "No worktrees.");
    return;
  }
  note(list, "Loading files…");
  try {
    const entries = await invoke("list_worktree_tree", { worktreeId, dir: null });
    if (request === state.treeRequest) {
      void renderTree(list, entries, { worktreeId, current: () => request === state.treeRequest });
    }
  } catch (error) {
    if (request === state.treeRequest) note(list, errorMessage(error));
  }
}

// Only the allowed Markdown files directly under root_dir (one get_root_workspace_summary call).
async function loadRootFiles(list, projectId, current) {
  note(list, "Loading files…");
  try {
    const summary = await invoke("get_root_workspace_summary", { projectId });
    if (!current()) return;
    list.title = summary.root_dir;
    if (!summary.markdown_files.length) {
      note(list, "No STATUS.md, HANDOFF.md, BASE.md or AGENTS.md here.");
      return;
    }
    list.replaceChildren(...summary.markdown_files.map(name => {
      const file = fileButton("root-file", name, name, "tree-file", { projectId });
      file.dataset.projectId = projectId;
      return file;
    }));
    updateFileSelection();
  } catch (error) {
    if (current()) note(list, errorMessage(error));
  }
}

async function openRepositoryRoot(target) {
  const projectId = state.root?.projectId;
  if (!projectId) return;
  try {
    await invoke("open_repository_root", { projectId, target });
    status("");
  } catch (error) {
    status(errorMessage(error), true);
  }
}

function saveProjectTreeScroll() {
  const displayed = state.displayedProjectTree;
  if (displayed && !displayed.loading && !$("panel-project-tree").hidden) {
    displayed.view.scrollTop = $("project-tree-list").scrollTop;
  }
}

async function loadProjectTree() {
  saveProjectTreeScroll();
  const project = state.project;
  const list = $("project-tree-list");
  $("project-tree-title").textContent = project?.name ?? "Project Files";
  $("refresh-project-tree").disabled = !project;
  if (!project) {
    state.displayedProjectTree = null;
    note(list, "No project selected.");
    return;
  }
  const projectId = project.id;
  if (!state.projectTrees.has(projectId)) {
    state.projectTrees.set(projectId, { expanded: new Set(["/"]), scrollTop: 0 });
  }
  const view = state.projectTrees.get(projectId);
  const displayed = { view, loading: true };
  state.displayedProjectTree = displayed;
  const current = () => state.displayedProjectTree === displayed;
  note(list, "Loading files…");
  try {
    const rootEntries = await invoke("list_project_tree", { projectId, dir: null });
    if (!current()) return;
    const rootWorktree = rootEntries.length === 1 && rootEntries[0].path === "" && rootEntries[0].worktree;
    const entries = rootWorktree ? rootEntries : [{ name: project.name, path: "", is_dir: true }];
    await renderTree(list, entries, { projectId, view, rootEntries, current, prefix: "" });
  } catch (error) {
    if (current()) note(list, errorMessage(error));
  } finally {
    if (current()) {
      displayed.loading = false;
      if (!$("panel-project-tree").hidden) list.scrollTop = view.scrollTop;
    }
  }
}

function updateProjectTreeWorktrees() {
  for (const summary of $("project-tree-list").querySelectorAll("summary[data-worktree-id]")) {
    summary.setAttribute("aria-current", String(summary.dataset.worktreeId === state.worktree?.id));
  }
}

function updateViewedControls() {
  const viewedCount = state.changes.filter(file => file.viewed).length;
  updateViewedCount($("changed-count"), viewedCount, state.changes.length);
  $("mark-all").disabled = state.savingViewed || viewedCount === state.changes.length;
  const files = new Map(state.changes.map(file => [file.path, file]));
  for (const checkbox of $("file-list").querySelectorAll('input[type="checkbox"][data-path]')) {
    checkbox.checked = files.get(checkbox.dataset.path)?.viewed ?? false;
    checkbox.setAttribute("aria-disabled", String(state.savingViewed));
  }
}

function renderChanges(args) {
  const list = $("file-list");
  const active = document.activeElement;
  const focusedPath = list.contains(active) ? active.dataset.path : null;
  const files = state.changes;
  if (!files.length) {
    note(list, "No changed files in this scope.");
    updateViewedControls();
    updateAllDiffsButton();
    return;
  }
  const fragment = document.createDocumentFragment();
  let focusedFile;
  for (const file of files) {
    const row = element("div", null, "file-row");
    const checkbox = element("input");
    checkbox.type = "checkbox";
    checkbox.dataset.path = file.path;
    checkbox.setAttribute("aria-label", `Viewed: ${file.path}`);
    checkbox.addEventListener("change", () => saveViewed(args, [file], checkbox.checked));
    const item = fileButton("diff", file.path, file.path);
    if (file.path === focusedPath) focusedFile = active.matches("input") ? checkbox : item;
    item.title = file.old_path ? `${file.old_path} → ${file.path}` : file.path;
    row.append(checkbox, element("span", file.status, "badge"), item,
      element("small", file.is_binary ? "binary" : `+${file.additions} −${file.deletions}`));
    fragment.append(row);
  }
  list.replaceChildren(fragment);
  updateViewedControls();
  updateAllDiffsButton();
  updateFileSelection();
  updateDirtyIndicators();
  focusedFile?.focus({ preventScroll: true });
}

function applyViewedChanges(args, changes, viewed, countDelta) {
  const current = diffArgs();
  if (current?.worktreeId === args.worktreeId && current.scope === args.scope
      && viewedTarget(current) === viewedTarget(args)) {
    const changed = new Map(changes.map(file => [file.path, file.content_hash]));
    for (const file of state.changes) {
      if (changed.get(file.path) === file.content_hash) file.viewed = viewed;
    }
    const summary = state.selection?.kind === "diff" && state.document?.summary;
    if (summary && changed.get(summary.path) === summary.content_hash) summary.viewed = viewed;
    if (state.allDiffs) {
      for (const file of changes) {
        if (viewed) state.allDiffs.collapsed.add(file.path);
        else state.allDiffs.collapsed.delete(file.path);
        const section = diffSection(file.path);
        if (section) section.open = !viewed;
      }
    }
  }
  if (args.scope === "uncommitted") {
    const tree = projectForWorktree(args.worktreeId)?.repo.worktrees.find(tree => tree.id === args.worktreeId);
    if (tree) {
      tree.viewed_count += countDelta;
      const item = state.worktreeButtons.get(tree.id);
      if (item) updateWorktreeProgress(item, tree, state.worktrees.indexOf(tree));
    }
  }
  if (state.changes.length) updateViewedControls();
}

function saveViewed(args, files, viewed) {
  if (state.savingViewed || !args) {
    updateViewedControls();
    return;
  }
  const changes = files.filter(file => file.viewed !== viewed);
  if (!changes.length) return;
  state.savingViewed = true;
  const direction = viewed ? 1 : -1;
  applyViewedChanges(args, changes, viewed, direction * changes.length);
  if ($("status").textContent.startsWith("Could not save Viewed:")) status("");
  state.viewedWrite = persistViewed(args, changes, viewed, direction);
}

async function persistViewed(args, changes, viewed, direction) {
  let savedCount = 0;
  try {
    for (const file of changes) {
      await invoke("set_file_viewed", {
        worktreeId: args.worktreeId,
        scope: args.scope,
        targetRef: viewedTarget(args),
        path: file.path,
        contentHash: file.content_hash,
        viewed,
      });
      savedCount++;
    }
  } catch (error) {
    const unsaved = changes.slice(savedCount);
    applyViewedChanges(args, unsaved, !viewed, -direction * unsaved.length);
    status(`Could not save Viewed: ${errorMessage(error)}`, true);
  } finally {
    state.savingViewed = false;
    if (state.changes.length) updateViewedControls();
  }
}

function fileButton(kind, path, label, className, source = null) {
  const item = button(label, () => {
    if (state.allDiffs && kind === "diff") scrollToDiff(path);
    else void openFile(kind, path, null, true, source);
  }, className);
  item.dataset.path = path;
  item.dataset.kind = kind;
  item.title = path;
  return item;
}

function updateFileSelection() {
  for (const item of document.querySelectorAll(".file-list button[data-path]")) {
    const selection = state.selection;
    if (selection?.kind === "diff-all") {
      item.setAttribute("aria-current", String(item.dataset.kind === "diff" && item.dataset.path === state.allDiffs?.current));
      continue;
    }
    const current = item.dataset.kind === selection?.kind && item.dataset.path === selection.path
      && (!item.dataset.worktreeId || item.dataset.worktreeId === selection.args.worktreeId)
      && (!item.dataset.projectId || item.dataset.projectId === selection.args.projectId);
    item.setAttribute("aria-current", String(current));
  }
}

function handleFileListKey(event) {
  if (event.isComposing || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
  const fileSelector = "button[data-path]";
  const focusedFile = event.target.closest(fileSelector);
  if (event.key === "Enter" && focusedFile?.dataset.kind === "diff"
      && state.selection?.kind === "diff" && state.selection.path === focusedFile.dataset.path) {
    event.preventDefault();
    if (!event.repeat && state.document) {
      const file = state.changes.find(file => file.path === state.selection.path);
      if (file) saveViewed(diffArgs(), [file], true);
    }
    return;
  }
  const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
  if (!step) return;

  const list = event.currentTarget;
  const focused = event.target.closest(fileSelector + ", summary")
    ?? event.target.closest(".file-row")?.querySelector(fileSelector)
    ?? list.querySelector(`${fileSelector}[aria-current="true"]`);
  const entries = Array.from(list.querySelectorAll(fileSelector + ", summary"));
  const current = entries.indexOf(focused);
  const start = current === -1 && step < 0 ? entries.length : current;
  event.preventDefault();
  for (let index = start + step; index >= 0 && index < entries.length; index += step) {
    const item = entries[index];
    if (!item.matches(fileSelector) || item.closest("details:not([open])")) continue;
    item.focus();
    item.click();
    break;
  }
}

function renderTree(container, entries, context) {
  if (!entries.length) {
    note(container, "Empty directory.");
    return;
  }
  const { worktreeId, projectId, view, rootEntries, current, prefix } = context;
  const fragment = document.createDocumentFragment();
  const expanded = [];
  for (const entry of entries) {
    const treePath = prefix ? prefix + "/" + entry.path : entry.path;
    if (!entry.is_dir) {
      const kind = worktreeId ? "file" : "project-file";
      const source = projectId ? (worktreeId ? { worktreeId } : { projectId }) : null;
      const identity = worktreeId ? { worktreeId } : { projectId };
      const file = fileButton(kind, entry.path, entry.name, "tree-file", source);
      Object.assign(file.dataset, identity);
      file.classList.toggle("is-ignored", entry.is_ignored === true);
      fragment.append(file);
      continue;
    }
    const directory = element("details", null, "directory");
    directory.classList.toggle("is-ignored", entry.is_ignored === true);
    const summary = element("summary", entry.name);
    const nestedWorktree = entry.worktree;
    if (nestedWorktree) {
      summary.dataset.worktreeId = nestedWorktree.worktree_id;
      summary.append(element("span", nestedWorktree.branch, "tree-branch"));
    }
    const children = element("div");
    directory.append(summary, children);
    let requested = false;
    const loadChildren = async () => {
      if (requested || !current()) return;
      requested = true;
      note(children, "Loading directory…");
      try {
        let descendants;
        let nestedContext = context;
        if (nestedWorktree) {
          const id = nestedWorktree.worktree_id;
          descendants = await invoke("list_worktree_tree", { worktreeId: id, dir: null });
          nestedContext = { ...context, worktreeId: id, prefix: treePath };
        } else if (worktreeId) {
          descendants = await invoke("list_worktree_tree", { worktreeId, dir: entry.path });
        } else if (entry.path === "") {
          descendants = rootEntries;
        } else {
          descendants = await invoke("list_project_tree", { projectId, dir: entry.path });
        }
        if (current()) await renderTree(children, descendants, nestedContext);
      } catch (error) {
        if (current()) note(children, errorMessage(error));
        requested = false;
      }
    };
    const expansionPath = entry.path === "" && !nestedWorktree ? "/" : treePath;
    directory.open = view?.expanded.has(expansionPath) ?? false;
    directory.addEventListener("toggle", () => {
      if (!current()) return;
      if (directory.open) {
        view?.expanded.add(expansionPath);
        void loadChildren();
      } else {
        view?.expanded.delete(expansionPath);
      }
    });
    fragment.append(directory);
    if (directory.open) expanded.push(loadChildren);
  }
  container.replaceChildren(fragment);
  updateFileSelection();
  updateDirtyIndicators();
  if (projectId) updateProjectTreeWorktrees();
  return Promise.all(expanded.map(load => load()));
}

function clearViewer() {
  void flushDraftNow();
  ++state.viewRequest;
  state.editMode = false;
  state.editorElements = null;
  state.selection = null;
  state.document = null;
  renderViewer();
  updateFileSelection();
}

function locationAvailable(location) {
  return location.kind === "project-file" || location.kind === "root-file"
    ? state.projects.some(project => project.id === location.args.projectId)
    : Boolean(projectForWorktree(location.args.worktreeId));
}

function updateHistoryButtons() {
  const available = locationAvailable;
  $("history-back").disabled = !state.history.slice(0, Math.max(0, state.historyIndex)).some(available);
  $("history-forward").disabled = !state.history.slice(state.historyIndex + 1).some(available);
}

function rememberFile(location) {
  const previous = state.history[state.historyIndex];
  if (JSON.stringify(previous) === JSON.stringify(location)) return;
  state.history.splice(state.historyIndex + 1);
  state.history.push(location);
  if (state.history.length > 100) state.history.shift();
  state.historyIndex = state.history.length - 1;
  updateHistoryButtons();
}

function navigateHistory(direction) {
  for (let index = state.historyIndex + direction; index >= 0 && index < state.history.length; index += direction) {
    const location = state.history[index];
    const { worktreeId } = location.args;
    if (!locationAvailable(location)) continue;
    if (state.cleanup && !location.source && (location.kind === "root-file"
      ? state.root?.projectId !== location.args.projectId
      : state.worktree?.id !== worktreeId)) return;
    state.historyIndex = index;
    updateHistoryButtons();
    if (location.kind === "root-file") {
      if (state.root?.projectId !== location.args.projectId) selectRoot(location.args.projectId);
    } else if (!location.source && state.worktree?.id !== worktreeId) {
      selectWorktree(worktreeId, location.args);
    } else if (location.kind === "diff") {
      restoreScope(location.args);
      void loadFiles();
    }
    void openFile(location.kind, location.path, location.search, false, location.source);
    return;
  }
}

async function openFile(kind, path, search = null, record = true, source = null, options = null) {
  hideViewerLspPopover();
  await flushDraftNow();
  const args = kind === "diff" ? diffArgs() : source ?? { worktreeId: state.worktree?.id };
  const location = { kind, path, search, args, source };
  if (!args || !locationAvailable(location)) return;
  if (state.allDiffs) {
    state.allDiffs = null;
    updateAllDiffsButton();
  }
  layoutApi?.showViewer();
  const worktree = projectForWorktree(args.worktreeId)?.repo.worktrees.find(tree => tree.id === args.worktreeId);
  const request = ++state.viewRequest;
  const listRequest = state.listRequest;
  const selection = {
    ...location, worktreePath: worktree?.path,
    blame: null, blamePending: false, blameError: null,
  };
  state.selection = selection;
  state.editorElements = null;
  if (options?.jump) state.pendingJump = options.jump;
  if (kind === "file" && args.worktreeId) {
    const hasDraft = state.drafts.has(draftKey(args.worktreeId, path));
    state.editMode = Boolean(options?.edit || hasDraft);
  } else {
    state.editMode = false;
  }
  if (record) rememberFile(location);
  state.document = null;
  renderViewer();
  updateFileSelection();
  try {
    const result = kind === "diff"
      ? await readAfterViewedWrite(() => invoke("get_diff_file_detail", { ...args, path }))
      : kind === "project-file"
        ? await invoke("read_project_file", { ...args, path })
        : kind === "root-file"
          ? await invoke("read_root_markdown_file", { projectId: args.projectId, fileName: path })
          : await invoke("read_worktree_file", { ...args, path });
    if (request !== state.viewRequest) return;
    state.document = result;
    if (search && result.language === "markdown") state.markdownMode = "source";
    if (kind === "file" && args.worktreeId && !result.is_binary && !result.image_data_url && !result.truncated) {
      const draft = state.drafts.get(draftKey(args.worktreeId, path));
      if (draft) {
        state.editMode = true;
        if (draft.content === result.content) {
          state.drafts.delete(draftKey(args.worktreeId, path));
          void invoke("discard_worktree_draft", { worktreeId: args.worktreeId, path }).catch(() => {});
        }
      }
      const activeText = draft ? draft.content : result.content;
      void syncLspDocument(args.worktreeId, path, activeText, false);
    } else if (kind !== "file") {
      state.editMode = false;
      if (kind === "diff" && args.scope === "uncommitted" && args.worktreeId
        && !result.is_binary && !result.image_data_url && typeof result.new_content === "string") {
        void syncLspDocument(args.worktreeId, path, result.new_content, false);
      }
    }
    if (kind === "diff" && listRequest === state.listRequest) {
      const index = state.changes.findIndex(file => file.path === path);
      if (index >= 0) {
        const previous = state.changes[index];
        state.changes[index] = result.summary;
        renderChanges(args);
        if (args.scope === "uncommitted" && previous.viewed !== result.summary.viewed) {
          void refreshRepository();
        }
      }
    }
    renderViewer();
    void loadBlame();
  } catch (error) {
    if (request === state.viewRequest) note($("viewer-content"), errorMessage(error));
  }
}

function canAnnotate() {
  const result = state.document;
  return result && state.selection.args.worktreeId
    && !(state.selection.kind === "diff" ? result.summary.is_binary : result.is_binary);
}

async function loadBlame() {
  const selection = state.selection;
  if (!state.annotate || !canAnnotate() || selection.blamePending || selection.blame) return;
  const { worktreeId, scope = "uncommitted", targetRef = null } = selection.args;
  selection.blamePending = true;
  selection.blameError = null;
  try {
    const entries = await invoke("get_file_blame", { worktreeId, path: selection.path, scope, targetRef });
    selection.blame = new Map(entries.map(entry => [entry.line, entry]));
  } catch (error) {
    selection.blameError = errorMessage(error);
  } finally {
    selection.blamePending = false;
    if (selection === state.selection && state.annotate) renderViewer(true);
  }
}

function blameGutter(entry) {
  const cell = element("span", null, "blame-gutter");
  if (entry) {
    cell.title = `${entry.sha}\n${entry.summary}`;
    cell.append(
      element("span", entry.short_sha, "blame-sha"),
      element("span", entry.author, "blame-author"),
      element("time", entry.authored_at.slice(0, 10)),
    );
  }
  return cell;
}

const keywords = /\b(?:as|async|await|break|case|class|const|continue|def|else|enum|export|false|fn|for|from|function|if|impl|import|in|interface|let|match|mod|mut|new|null|pub|return|self|struct|switch|throw|trait|true|type|use|var|while)\b/g;

function code(text, style = "", highlight = true) {
  const cell = element("span", null, `code ${style}`);
  if (!highlight || !text) {
    cell.textContent = text;
    return cell;
  }
  let offset = 0;
  for (const match of text.matchAll(keywords)) {
    cell.append(text.slice(offset, match.index), element("span", match[0], "keyword"));
    offset = match.index + match[0].length;
  }
  cell.append(text.slice(offset));
  return cell;
}

function appendSearchHighlights(node, text, ranges) {
  let offset = 0;
  for (const [start, end] of ranges) {
    node.append(text.slice(offset, start), element("mark", text.slice(start, end), "search-match"));
    offset = end;
  }
  node.append(text.slice(offset));
}

function lines(text) {
  const result = text.split("\n");
  if (result.at(-1) === "") result.pop();
  return result;
}

function appendViewerLine(grid, cell, { before = null, after = null, side = null, filePath = null } = {}) {
  const numbers = side === "before" ? [before]
    : side === "after" || grid.classList.contains("file") ? [after] : [before, after];
  const gutters = numbers.map(number => {
    const gutter = element("span", number, "line-number");
    if (number !== null) {
      if (before !== null) gutter.dataset.beforeLine = before;
      if (after !== null) gutter.dataset.afterLine = after;
      gutter.dataset.lineIndex = state.viewerLines.length;
    }
    return gutter;
  });
  if (after !== null && side !== "before") {
    cell.dataset.line = String(after);
    if (!grid.classList.contains("file") && side === null) cell.dataset.columnOffset = "1";
  }
  const resolvedPath = filePath ?? state.selection?.path ?? null;
  if (resolvedPath) cell.dataset.filePath = resolvedPath;
  if (before !== null || after !== null) {
    state.viewerLines.push({ before, after, side, gutters, cell, grid, filePath: resolvedPath });
  }
  grid.append(...gutters, cell);
}

function selectedViewerLines() {
  const { viewerLines, gutterSelection } = state;
  const selection = document.getSelection();
  const content = $("viewer-content");
  if (viewerLines.length && selection?.rangeCount && !selection.isCollapsed
      && content.contains(selection.anchorNode) && content.contains(selection.focusNode)) {
    const range = selection.getRangeAt(0);
    // The cells follow DOM order in both diff layouts. Find just the intersecting slice.
    function boundary(precedesBoundary) {
      let low = 0;
      let high = viewerLines.length;
      while (low < high) {
        const middle = Math.floor((low + high) / 2);
        if (precedesBoundary(viewerLines[middle].cell)) low = middle + 1;
        else high = middle;
      }
      return low;
    }
    const first = boundary(cell => range.comparePoint(cell, cell.childNodes.length) < 0);
    const limit = boundary(cell => range.comparePoint(cell, 0) <= 0);
    const selected = viewerLines.slice(first, limit);
    // A boundary in a nested syntax span may touch a cell without selecting its text.
    function touchesText({ cell }) {
      if (!cell.textContent) return true;
      const overlap = range.cloneRange();
      if (range.comparePoint(cell, 0) === 0) overlap.setStart(cell, 0);
      const end = cell.childNodes.length;
      if (range.comparePoint(cell, end) === 0) overlap.setEnd(cell, end);
      return overlap.toString().length > 0;
    }
    if (selected.length && !touchesText(selected[0])) selected.shift();
    if (selected.length && !touchesText(selected.at(-1))) selected.pop();
    // A text range in one Split column also intersects the other column in DOM order.
    const side = selected[0]?.side;
    return side && side === selected.at(-1).side ? selected.filter(line => line.side === side) : selected;
  }
  if (!gutterSelection) return [];
  const { anchor, end } = gutterSelection;
  const selected = viewerLines.slice(Math.min(anchor, end), Math.max(anchor, end) + 1);
  const side = viewerLines[anchor].side;
  return side && side === viewerLines[end].side ? selected.filter(line => line.side === side) : selected;
}

function lineLocation(path, diff, selected) {
  let beforeStart = Infinity;
  let beforeEnd = 0;
  let afterStart = Infinity;
  let afterEnd = 0;
  for (const { before, after } of selected) {
    if (before !== null) {
      beforeStart = Math.min(beforeStart, before);
      beforeEnd = Math.max(beforeEnd, before);
    }
    if (after !== null) {
      afterStart = Math.min(afterStart, after);
      afterEnd = Math.max(afterEnd, after);
    }
  }
  if (afterEnd) return { path, start: afterStart, end: afterEnd, sha: diff?.target_commit_sha };
  if (beforeEnd && diff?.base_commit_sha) {
    return { path: diff.summary.old_path ?? path, start: beforeStart, end: beforeEnd, sha: diff.base_commit_sha };
  }
  return null;
}

function formatTerminalLocation({ path, start, end, sha }, worktreePath, tabPath, template) {
  const absolute = worktreePath !== tabPath;
  const fields = {
    path: absolute ? worktreePath.replace(/\/$/, "") + "/" + path : path,
    start,
    end,
    lines: start === end ? start : `${start}-${end}`,
    at: sha ? ` (at ${sha.slice(0, 7)})` : "",
  };
  const text = template.replace(/\{(path|start|end|lines|at)\}/g, (_, field) => fields[field]);
  return { absolute, text: /[\u0000-\u001f\u007f-\u009f]/.test(text) ? null : text };
}

function currentLineLocation(selected = selectedViewerLines()) {
  const { selection, document: result } = state;
  if (!selected.length) return null;
  if (selection?.kind === "diff-all") {
    const filePath = selected[0]?.filePath;
    if (!filePath || !state.worktree?.path) return null;
    const sameFile = selected.filter(line => line.filePath === filePath);
    const diff = state.allDiffs?.results.get(filePath)?.result ?? null;
    return lineLocation(filePath, diff, sameFile);
  }
  if (!selection?.worktreePath || !result) return null;
  return lineLocation(selection.path, selection.kind === "diff" ? result : null, selected);
}

function currentWorktreePromptKey() {
  if (state.worktree?.id) return "wt:" + state.worktree.id;
  if (state.root?.projectId) return "root:" + state.root.projectId;
  return null;
}

function worktreePromptList(create = false) {
  const key = currentWorktreePromptKey();
  if (!key) return [];
  let list = state.inlinePrompts.get(key);
  if (!list && create) {
    list = [];
    state.inlinePrompts.set(key, list);
  }
  return list ?? [];
}

function formatLocationChip(loc) {
  const lines = loc.start === loc.end ? `L${loc.start}` : `L${loc.start}-${loc.end}`;
  return `${loc.path}:${lines}`;
}

function findRowInsertAnchor(lineEntry) {
  if (!lineEntry?.cell || !lineEntry.grid) return null;
  const grid = lineEntry.grid;
  let anchor = lineEntry.cell;
  // In split diff, if the left ("before") cell was selected, advance past the paired right ("after") cell.
  if (grid.classList.contains("split") && lineEntry.side === "before") {
    let cursor = anchor.nextElementSibling;
    while (cursor && !cursor.classList.contains("code") && !cursor.classList.contains("code-meta")
      && !cursor.classList.contains("inline-prompt-composer") && !cursor.classList.contains("inline-prompt-card")) {
      cursor = cursor.nextElementSibling;
    }
    if (cursor?.classList.contains("code")) anchor = cursor;
  }
  return anchor;
}

function findAnchorLineForPrompt(prompt) {
  let fallback = null;
  for (const line of state.viewerLines) {
    if (line.filePath !== prompt.path) continue;
    if (line.after === prompt.end) return line;
    if (line.before === prompt.end && !fallback) fallback = line;
  }
  return fallback;
}

function closeInlinePromptComposer() {
  $("viewer-content")?.querySelector(".inline-prompt-composer")?.remove();
}

function openInlinePromptComposer(location, anchorLine, existingItem = null) {
  if (!location || !anchorLine) return;
  closeInlinePromptComposer();
  hideInlineSelectionPill();
  const anchor = findRowInsertAnchor(anchorLine);
  if (!anchor?.parentElement) return;

  const composer = element("div", null, "inline-prompt-composer");
  const header = element("div", null, "inline-prompt-composer-header");
  header.append(
    element("span", formatLocationChip(location), "inline-prompt-chip"),
    element("span", existingItem ? "Edit inline prompt" : "Inline prompt", "inline-prompt-hint"),
  );
  const textarea = element("textarea", null, "inline-prompt-textarea");
  textarea.placeholder = "Ask or instruct AI about these lines… (Ctrl+Enter to queue)";
  textarea.value = existingItem?.text ?? "";

  const submitQueue = () => {
    const text = textarea.value.trim();
    if (!text) {
      textarea.focus();
      return;
    }
    const list = worktreePromptList(true);
    if (existingItem) {
      existingItem.text = text;
    } else {
      list.push({
        id: "prompt-" + ++state.inlinePromptSeq,
        path: location.path,
        start: location.start,
        end: location.end,
        sha: location.sha ?? null,
        text,
      });
    }
    closeInlinePromptComposer();
    renderInlinePromptCards();
    renderBatchPromptBar();
  };

  const submitNow = () => {
    const text = textarea.value.trim();
    const locText = formatLocationChip(location);
    const payload = text ? `${locText}\n${text}\n` : `${locText} `;
    const sent = terminalApi?.pasteText(payload, layoutApi.showTerminal, {
      worktreeId: state.worktree?.id ?? null,
      worktreePath: state.worktree?.path ?? state.selection?.worktreePath ?? null,
    });
    if (sent) closeInlinePromptComposer();
  };

  textarea.addEventListener("keydown", event => {
    if (event.key === "Escape") {
      event.preventDefault();
      closeInlinePromptComposer();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
      event.preventDefault();
      if (event.shiftKey) submitNow();
      else submitQueue();
    }
  });

  const actions = element("div", null, "inline-prompt-composer-actions");
  actions.append(
    element("span", "Ctrl+Enter: queue · Ctrl+Shift+Enter: send now", "inline-prompt-hint"),
    button("Cancel", closeInlinePromptComposer),
    button("Send now", submitNow),
    button(existingItem ? "Update" : "Add to batch", submitQueue, "inline-pill-primary"),
  );

  composer.append(header, textarea, actions);
  anchor.after(composer);
  textarea.focus();
  composer.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function renderInlinePromptCards() {
  const content = $("viewer-content");
  if (!content) return;
  for (const card of content.querySelectorAll(".inline-prompt-card")) card.remove();
  const list = worktreePromptList(false);
  if (!list.length) return;
  for (const item of list) {
    const line = findAnchorLineForPrompt(item);
    const anchor = findRowInsertAnchor(line);
    if (!anchor?.parentElement) continue;
    const card = element("div", null, "inline-prompt-card");
    const header = element("div", null, "inline-prompt-card-header");
    header.append(element("span", formatLocationChip(item), "inline-prompt-chip"));
    const actions = element("div", null, "inline-prompt-card-actions");
    actions.append(
      button("Edit", () => openInlinePromptComposer(item, line, item)),
      button("×", () => {
        const idx = list.indexOf(item);
        if (idx !== -1) list.splice(idx, 1);
        renderInlinePromptCards();
        renderBatchPromptBar();
      }),
    );
    header.append(actions);
    card.append(header, element("div", item.text, "inline-prompt-card-body"));
    anchor.after(card);
  }
}

function renderBatchPromptBar() {
  const bar = $("batch-prompt-bar");
  if (!bar) return;
  const list = worktreePromptList(false);
  bar.hidden = list.length === 0;
  if (!list.length) {
    state.batchListOpen = false;
    $("batch-prompt-list").hidden = true;
    return;
  }
  const toggle = $("batch-prompt-toggle");
  toggle.textContent = `${list.length} inline prompt${list.length > 1 ? "s" : ""}`;
  toggle.setAttribute("aria-expanded", String(state.batchListOpen));
  $("batch-prompt-send").textContent = `Send batch (${list.length}) → Terminal`;

  const listEl = $("batch-prompt-list");
  listEl.hidden = !state.batchListOpen;
  if (state.batchListOpen) {
    listEl.replaceChildren(...list.map(item => {
      const row = element("div", null, "batch-prompt-item");
      const jump = button(null, () => {
        if (state.allDiffs) {
          scrollToDiff(item.path);
          return;
        }
        const isChanged = state.changes.some(file => file.path === item.path);
        void openFile(isChanged ? "diff" : "file", item.path, null, true, null, { jump: { line: item.start } });
      }, "batch-prompt-jump");
      jump.append(
        element("span", formatLocationChip(item), "inline-prompt-chip"),
        element("span", item.text, "batch-prompt-preview"),
      );
      const remove = button("×", () => {
        const idx = list.indexOf(item);
        if (idx !== -1) list.splice(idx, 1);
        renderInlinePromptCards();
        renderBatchPromptBar();
      }, "batch-prompt-remove");
      remove.title = "Remove prompt";
      remove.setAttribute("aria-label", "Remove prompt");
      row.append(jump, remove);
      return row;
    }));
  }
}

function sendBatchPromptsToTerminal() {
  const list = worktreePromptList(false);
  if (!list.length) return;
  const summary = $("batch-prompt-summary")?.value.trim() ?? "";
  const linesOut = ["Please review and address the following items:", ""];
  list.forEach((item, idx) => {
    const shaSuffix = item.sha ? ` (at ${item.sha.slice(0, 7)})` : "";
    linesOut.push(`${idx + 1}. \`${formatLocationChip(item)}\`${shaSuffix}`);
    for (const noteLine of item.text.split("\n")) linesOut.push(`   ${noteLine}`);
    linesOut.push("");
  });
  if (summary) linesOut.push(summary, "");
  const payload = linesOut.join("\n");
  const target = state.worktree
    ? { worktreeId: state.worktree.id, worktreePath: state.worktree.path }
    : state.root ? { worktreeId: state.root.projectId } : null;
  const sent = terminalApi?.pasteText(payload, layoutApi.showTerminal, target);
  if (sent) {
    list.length = 0;
    if ($("batch-prompt-summary")) $("batch-prompt-summary").value = "";
    renderInlinePromptCards();
    renderBatchPromptBar();
    status("Sent inline prompt batch to this worktree's terminal.");
  }
}

let inlineSelectionPill = null;
let inlineSelectionSendHandler = null;

function hideInlineSelectionPill() {
  if (inlineSelectionPill) inlineSelectionPill.hidden = true;
}

function positionInlineSelectionPill(selected, location) {
  if (!inlineSelectionPill) return;
  const content = $("viewer-content");
  if (!selected.length || !location || !content) {
    inlineSelectionPill.hidden = true;
    return;
  }
  const anchorLine = selected.at(-1);
  const lineRect = anchorLine.cell.getBoundingClientRect();
  const viewRect = content.getBoundingClientRect();
  if (lineRect.bottom < viewRect.top || lineRect.top > viewRect.bottom) {
    inlineSelectionPill.hidden = true;
    return;
  }
  const label = location.start === location.end ? `L${location.start}` : `L${location.start}-${location.end}`;
  inlineSelectionPill.querySelector(".inline-selection-loc").textContent = label;
  inlineSelectionPill.hidden = false;
  const pillWidth = inlineSelectionPill.offsetWidth || 210;
  const left = Math.min(viewRect.right - pillWidth - 14, Math.max(viewRect.left + 8, lineRect.left + 12));
  const top = Math.max(viewRect.top + 6, Math.min(viewRect.bottom - 34, lineRect.top - 32));
  inlineSelectionPill.style.left = left + "px";
  inlineSelectionPill.style.top = top + "px";
}

function updateLineSelection() {
  const selected = selectedViewerLines();
  const next = new Set(selected);
  function highlight(line, on) {
    line.cell.classList.toggle("selected-line", on);
    for (const gutter of line.gutters) gutter.classList.toggle("selected-line", on);
  }
  for (const line of state.highlightedLines) {
    if (!next.has(line)) highlight(line, false);
  }
  for (const line of selected) highlight(line, true);
  state.highlightedLines = selected;
  const location = currentLineLocation(selected);
  positionInlineSelectionPill(selected, location);
}

function triggerSendSelectedToTerminal() {
  const selected = selectedViewerLines();
  const location = currentLineLocation(selected);
  const worktreePath = state.selection?.worktreePath ?? state.worktree?.path;
  if (location && worktreePath && inlineSelectionSendHandler) {
    inlineSelectionSendHandler(location, worktreePath);
    return true;
  }
  return false;
}

function setupViewerSelection(sendLocation) {
  inlineSelectionSendHandler = sendLocation;
  const content = $("viewer-content");

  inlineSelectionPill = element("div", null, "inline-selection-pill");
  inlineSelectionPill.hidden = true;
  const locSpan = element("span", "", "inline-selection-loc");
  const addPromptBtn = button("+ Prompt", () => {
    const selected = selectedViewerLines();
    const location = currentLineLocation(selected);
    if (location && selected.length) openInlinePromptComposer(location, selected.at(-1));
  }, "inline-pill-primary");
  addPromptBtn.title = "Add inline prompt for batch send";
  const sendNowBtn = button("→ Terminal", () => {
    triggerSendSelectedToTerminal();
  });
  sendNowBtn.title = "Send line location to this worktree's terminal";
  inlineSelectionPill.append(locSpan, addPromptBtn, sendNowBtn);
  inlineSelectionPill.addEventListener("mousedown", event => event.preventDefault());
  document.body.append(inlineSelectionPill);

  $("batch-prompt-toggle")?.addEventListener("click", () => {
    state.batchListOpen = !state.batchListOpen;
    renderBatchPromptBar();
  });
  $("batch-prompt-clear")?.addEventListener("click", () => {
    const list = worktreePromptList(false);
    list.length = 0;
    renderInlinePromptCards();
    renderBatchPromptBar();
  });
  $("batch-prompt-send")?.addEventListener("click", sendBatchPromptsToTerminal);
  $("batch-prompt-summary")?.addEventListener("keydown", event => {
    if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
      event.preventDefault();
      sendBatchPromptsToTerminal();
    }
  });

  document.addEventListener("selectionchange", updateLineSelection);
  content.addEventListener("scroll", () => {
    if (state.highlightedLines.length) {
      positionInlineSelectionPill(state.highlightedLines, currentLineLocation(state.highlightedLines));
    }
  });
  content.addEventListener("mousedown", event => {
    if (event.button !== 0) return;
    if (event.target.closest(".inline-prompt-composer, .inline-prompt-card")) return;
    if (event.target.closest("[data-line-index]")) {
      event.preventDefault();
    } else if (state.gutterSelection) {
      state.gutterSelection = null;
      updateLineSelection();
    }
  });
  content.addEventListener("click", event => {
    const gutter = event.target.closest("[data-line-index]");
    if (!gutter) return;
    document.getSelection()?.removeAllRanges();
    content.focus({ preventScroll: true });
    const end = Number(gutter.dataset.lineIndex);
    const anchor = event.shiftKey ? state.gutterSelection?.anchor ?? end : end;
    state.gutterSelection = { anchor, end };
    updateLineSelection();
  });
  content.addEventListener("dblclick", event => {
    const gutter = event.target.closest("[data-line-index]");
    if (!gutter) return;
    const idx = Number(gutter.dataset.lineIndex);
    const line = state.viewerLines[idx];
    if (!line) return;
    state.gutterSelection = { anchor: idx, end: idx };
    updateLineSelection();
    const location = currentLineLocation([line]);
    if (location) openInlinePromptComposer(location, line);
  });
  window.addEventListener("nod:worktree-changed", () => {
    hideInlineSelectionPill();
    renderBatchPromptBar();
  });
}

function renderPatch(grid, patch, split, blame, filePath = null) {
  let oldLine = 0;
  let newLine = 0;
  let oldRemaining = 0;
  let newRemaining = 0;
  const deletions = [];
  const additions = [];
  const notes = [];
  if (split) {
    grid.append(element("span", "Before", "split-heading"), element("span", "After", "split-heading split-after"));
  }
  function splitCell(entry, style, after = false) {
    if (after && blame) grid.append(blameGutter(blame.get(entry?.after)));
    appendViewerLine(grid, code(entry?.text ?? "", entry ? style : ""), {
      ...entry, side: after ? "after" : "before", filePath,
    });
  }
  function flushSplit() {
    for (let index = 0; index < Math.max(deletions.length, additions.length); index++) {
      splitCell(deletions[index], "remove");
      splitCell(additions[index], "add", true);
    }
    for (const note of notes) grid.append(element("span", note, "code-meta"));
    deletions.length = 0;
    additions.length = 0;
    notes.length = 0;
  }
  for (const line of lines(patch)) {
    const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
    const prefix = line[0];
    if (hunk) {
      [, oldLine, oldRemaining, newLine, newRemaining] = hunk;
      oldRemaining = Number(oldRemaining ?? 1);
      newRemaining = Number(newRemaining ?? 1);
    } else if ((oldRemaining || newRemaining) && [" ", "+", "-"].includes(prefix)) {
      const before = prefix === "+" ? null : oldLine++;
      const after = prefix === "-" ? null : newLine++;
      if (before !== null) oldRemaining--;
      if (after !== null) newRemaining--;
      const text = line.slice(1);
      if (!split) {
        if (blame) grid.append(blameGutter(blame.get(after)));
        appendViewerLine(grid, code(line, prefix === "+" ? "add" : prefix === "-" ? "remove" : ""), { before, after, filePath });
      } else if (prefix === "-") {
        deletions.push({ before, text });
      } else if (prefix === "+") {
        additions.push({ after, text });
      } else {
        flushSplit();
        splitCell({ before, after, text }, "");
        splitCell({ before, after, text }, "", true);
      }
      continue;
    }
    if (split && prefix === "\\" && (deletions.length || additions.length)) {
      // Git inserts the no-newline marker between the two halves of a replacement.
      notes.push(line);
      continue;
    }
    if (split) flushSplit();
    grid.append(element("span", line, "code-meta"));
  }
  if (split) flushSplit();
}

const mdHeading = /^ {0,3}(#{1,6})[ \t]+(.*)$/;
const mdQuote = /^ {0,3}>[ \t]?/;
const mdList = /^ {0,3}([-+*]|\d+[.)])[ \t]+/;
const mdRule = /^ {0,3}(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$/;
const mdFence = /^ {0,3}(`{3,}|~{3,})(.*)$/;

function closesFence(line, fence) {
  const marker = mdFence.exec(line);
  return marker && marker[1][0] === fence[0] && marker[1].length >= fence.length && !marker[2].trim();
}

function* markdownInline(text) {
  const pattern = /\\(?<escaped>[\\`*_[\]~])|(?<!`)(?<ticks>`+)(?!`)(?<literal>.+?)\k<ticks>(?!`)|\[(?<label>[^[\]]+)\]\((?<url>(?:[^()\s]|\([^()\s]*\))+)\)|(?<double>\*\*|__|~~)(?=\S)(?<emphasis>.*?\S)\k<double>|(?<single>\*|_)(?=\S)(?<italic>.*?\S)\k<single>/g;
  let offset = 0;
  for (const match of text.matchAll(pattern)) {
    if (offset < match.index) yield { raw: text.slice(offset, match.index) };
    const raw = match[0];
    const { escaped, ticks, literal, label, url, double, emphasis, italic } = match.groups;
    if (escaped) yield { raw, text: escaped };
    else if (ticks) yield { kind: "code", raw, text: literal };
    else if (label) yield { kind: "link", raw, text: label, url };
    else if (double) yield { kind: double === "~~" ? "strike" : "bold", raw, text: emphasis };
    else yield { kind: "italic", raw, text: italic };
    offset = match.index + raw.length;
  }
  if (offset < text.length) yield { raw: text.slice(offset) };
}

function appendMarkdownInline(node, text) {
  const tags = { bold: "strong", italic: "em", strike: "del" };
  for (const token of markdownInline(text)) {
    if (token.kind === "link" && /^https?:\/\//i.test(token.url)) {
      let url;
      try {
        url = new URL(token.url);
      } catch {
        // Leave malformed addresses as source text.
      }
      if (url && ["http:", "https:"].includes(url.protocol)) {
        const link = element("a", token.text);
        link.href = url.href;
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        node.append(link);
        continue;
      }
    }
    if (token.kind === "code") node.append(element("code", token.text));
    else if (tags[token.kind]) {
      const inline = element(tags[token.kind]);
      appendMarkdownInline(inline, token.text);
      node.append(inline);
    } else node.append(element("span", token.kind === "link" ? token.raw : token.text ?? token.raw));
  }
}

function* markdownSource(source) {
  let fence = null;
  for (const text of source) {
    const opening = !fence && mdFence.exec(text);
    if (opening || (fence && closesFence(text, fence))) {
      fence = opening ? opening[1] : null;
      yield [{ raw: text, kind: "fence" }];
    } else if (fence) {
      yield [{ raw: text, kind: "block-code" }];
    } else {
      const heading = mdHeading.exec(text);
      const quote = mdQuote.exec(text);
      const kind = heading ? "heading" : quote ? "quote" : "list";
      const prefix = heading ? heading[0].slice(0, heading[0].length - heading[2].length)
        : quote?.[0] ?? mdList.exec(text)?.[0] ?? "";
      yield [
        ...(prefix ? [{ raw: prefix, kind }] : []),
        ...markdownInline(text.slice(prefix.length)),
      ];
    }
  }
}

function appendMarkdownSource(cell, syntax, ranges) {
  if (syntax[0]?.kind === "heading") cell.classList.add("md-heading");
  if (syntax[0]?.kind === "block-code") cell.classList.add("md-block-code");
  let offset = 0;
  for (const { raw, kind } of syntax) {
    const token = element("span", null, kind ? "md-" + kind : "");
    const end = offset + raw.length;
    const matches = ranges.filter(([start, stop]) => start < end && stop > offset)
      .map(([start, stop]) => [Math.max(0, start - offset), Math.min(raw.length, stop - offset)]);
    if (matches.length) appendSearchHighlights(token, raw, matches);
    else token.textContent = raw;
    cell.append(token);
    offset = end;
  }
}

function tableCells(line) {
  return line.trim().replace(/^\||(?<!\\)\|$/g, "").split(/(?<!\\)\|/).map(cell => cell.trim().replace(/\\\|/g, "|"));
}

function markdownTableHeader(source, start) {
  if (!source[start].includes("|")) return null;
  const header = tableCells(source[start]);
  const alignments = tableCells(source[start + 1] ?? "");
  return header.length === alignments.length && alignments.every(cell => /^:?-+:?$/.test(cell))
    ? { header, alignments } : null;
}

function markdownTable(source, start, { header, alignments }) {
  const table = element("table");
  const head = element("thead");
  const body = element("tbody");
  table.append(head, body);
  function appendRow(parent, cells, tag) {
    const row = element("tr");
    alignments.forEach((alignment, index) => {
      const cell = element(tag);
      cell.style.textAlign = alignment.endsWith(":")
        ? (alignment.startsWith(":") ? "center" : "right") : "left";
      appendMarkdownInline(cell, cells[index] ?? "");
      row.append(cell);
    });
    parent.append(row);
  }
  appendRow(head, header, "th");
  let end = start + 2;
  while (source[end]?.includes("|")) appendRow(body, tableCells(source[end++]), "td");
  return { table, end };
}

function renderMarkdown(source, blame) {
  const article = element("article", null, "markdown-preview");
  const startsBlock = text => mdHeading.test(text) || mdQuote.test(text) ||
    mdList.test(text) || mdRule.test(text) || mdFence.test(text);
  for (let index = 0; index < source.length;) {
    const start = index;
    const text = source[index++];
    const heading = mdHeading.exec(text);
    const fence = mdFence.exec(text);
    const list = mdList.exec(text);
    let block;
    if (!text.trim()) {
      if (!blame) continue;
      block = element("div");
    } else if (heading) {
      block = element("h" + heading[1].length);
      appendMarkdownInline(block, heading[2].replace(/[ \t]+#+[ \t]*$/, ""));
    } else if (fence) {
      const bodyStart = index;
      while (index < source.length && !closesFence(source[index], fence[1])) index++;
      block = element("pre");
      block.append(element("code", source.slice(bodyStart, index).join("\n")));
      if (index < source.length) index++;
    } else if (mdRule.test(text)) {
      block = element("hr");
    } else if (mdQuote.test(text)) {
      block = element("blockquote");
      do {
        const line = element("p");
        appendMarkdownInline(line, source[index - 1].replace(mdQuote, ""));
        block.append(line);
        if (!mdQuote.test(source[index] ?? "")) break;
        index++;
      } while (index <= source.length);
    } else if (list) {
      const ordered = /^\d/.test(list[1]);
      block = element(ordered ? "ol" : "ul");
      if (ordered) block.start = Number.parseInt(list[1], 10);
      let marker = list;
      do {
        const item = element("li");
        appendMarkdownInline(item, source[index - 1].slice(marker[0].length));
        block.append(item);
        marker = mdList.exec(source[index] ?? "");
        if (!marker || /^\d/.test(marker[1]) !== ordered || mdRule.test(source[index])) break;
        index++;
      } while (marker);
    } else {
      const header = markdownTableHeader(source, start);
      if (header) {
        const table = markdownTable(source, start, header);
        block = table.table;
        index = table.end;
      } else {
        while (source[index]?.trim() && !startsBlock(source[index]) && !markdownTableHeader(source, index)) index++;
        block = element("p");
        appendMarkdownInline(block, source.slice(start, index).join(" "));
      }
    }
    if (blame) {
      const row = element("div", null, "markdown-annotated");
      const gutter = element("div", null, "markdown-blame");
      for (let line = start + 1; line <= index; line++) gutter.append(blameGutter(blame.get(line)));
      row.append(gutter, block);
      article.append(row);
    } else article.append(block);
  }
  return article;
}

function renderImage(result, path) {
  const preview = element("figure", null, "image-preview");
  const image = element("img");
  image.alt = path.split("/").at(-1);
  const toggle = button(null, () => {
    const actual = toggle.classList.toggle("actual-size");
    toggle.setAttribute("aria-pressed", String(actual));
  }, "image-zoom");
  toggle.setAttribute("aria-label", "Show image at actual size");
  toggle.setAttribute("aria-pressed", "false");
  toggle.disabled = true;
  toggle.append(image);
  const size = result.size_bytes >= 1024
    ? (result.size_bytes >= 1024 ** 2
      ? (result.size_bytes / 1024 ** 2).toFixed(1) + " MiB"
      : (result.size_bytes / 1024).toFixed(1) + " KiB")
    : result.size_bytes + " B";
  const caption = element("figcaption", size);
  image.addEventListener("load", () => {
    caption.textContent = image.naturalWidth + " × " + image.naturalHeight + " · " + size;
    toggle.disabled = false;
  });
  image.addEventListener("error", () => {
    caption.textContent = "Image could not be decoded · " + size;
  });
  image.src = result.image_data_url;
  preview.append(toggle, caption);
  return preview;
}

function renderViewer(keepScroll = false) {
  const selection = state.selection;
  const result = state.document;
  const content = $("viewer-content");
  const gutterSelection = keepScroll ? state.gutterSelection : null;
  state.viewerLines = [];
  state.gutterSelection = null;
  state.highlightedLines = [];
  hideInlineSelectionPill();
  const isDiff = selection?.kind === "diff";
  const split = isDiff && state.diffMode === "split";
  const markdown = !isDiff && result?.language === "markdown" && !result.is_binary;
  const preview = markdown && state.markdownMode === "preview";
  const annotate = $("toggle-blame");
  annotate.disabled = !canAnnotate();
  annotate.setAttribute("aria-pressed", String(state.annotate));
  $("md-modes").hidden = !markdown;
  $("md-source").setAttribute("aria-pressed", String(!preview));
  $("md-preview").setAttribute("aria-pressed", String(preview));
  const readOnlyLabels = { "project-file": "Project file", "root-file": "Repository Root" };
  const readOnly = readOnlyLabels[selection?.kind];
  const editing = state.editMode && canEditCurrentFile();
  const dirty = isCurrentFileDirty();
  $("viewer-path").textContent = readOnly
    ? `${readOnly} (read-only) · ${selection.path}`
    : selection?.path ? `${dirty ? "● " : ""}${selection.path}` : "Review";
  $("viewer-path").title = selection?.path ?? "";
  updateEditToolbar();
  updateEditorButtons();
  $("diff-modes").hidden = !isDiff;
  $("split").setAttribute("aria-pressed", String(split));
  $("unified").setAttribute("aria-pressed", String(!split));
  const warning = $("warning");
  warning.hidden = true;
  const allDiffs = selection?.kind === "diff-all";
  $("collapse-all-diffs").hidden = !allDiffs;
  $("expand-all-diffs").hidden = !allDiffs;
  if (allDiffs) {
    state.editorElements = null;
    const splitAll = state.diffMode === "split";
    $("diff-modes").hidden = false;
    $("split").setAttribute("aria-pressed", String(splitAll));
    $("unified").setAttribute("aria-pressed", String(!splitAll));
    $("viewer-path").textContent = `All changes · ${state.changes.length} files`;
    renderAllDiffs(content, keepScroll);
    return;
  }
  if (!result) {
    state.editorElements = null;
    note(content, selection ? "Loading preview…" : "Select a file to review.");
    return;
  }
  if (!isDiff && result.image_data_url) {
    state.editorElements = null;
    content.replaceChildren(renderImage(result, selection.path));
    content.scrollTo(0, 0);
    return;
  }
  if (!isDiff && result.truncated && /\.(?:jpe?g|png|gif|webp)$/i.test(selection.path)) {
    state.editorElements = null;
    warning.textContent = "Image preview omitted · file exceeds the 5 MiB limit.";
    warning.hidden = false;
    content.replaceChildren();
    return;
  }
  if (isDiff ? result.summary.is_binary : result.is_binary) {
    state.editorElements = null;
    warning.textContent = "Binary file · text preview unavailable.";
    warning.hidden = false;
    content.replaceChildren();
    return;
  }

  if (editing) {
    if (dirty) {
      warning.textContent = "Unsaved changes — persisted as draft automatically until saved (Ctrl+S / ⌘S).";
      warning.hidden = false;
    }
    renderCodeEditor(content, selection, result);
    return;
  }
  state.editorElements = null;

  const { patch, splitTruncated } = previewPatch(result.unified_diff, split);
  if (result.truncated || splitTruncated) {
    warning.textContent = isDiff
      ? "Preview truncated · 2 MB unified diff limit, 1 MB split preview limit."
      : "Preview truncated · 2 MB file limit.";
    warning.hidden = false;
  }

  if (state.annotate && selection.blameError) {
    const message = "Annotate unavailable · " + selection.blameError;
    warning.textContent = warning.hidden ? message : warning.textContent + " / " + message;
    warning.hidden = false;
  }

  const activeText = !isDiff && selection.args.worktreeId
    ? (state.drafts.get(draftKey(selection.args.worktreeId, selection.path))?.content ?? result.content)
    : result.content;
  if (!isDiff && dirty) {
    warning.textContent = "Unsaved draft active — click Edit to continue or Save (Ctrl+S / ⌘S) to write to disk.";
    warning.hidden = false;
  }

  const blame = state.annotate && !readOnly ? selection.blame ?? new Map() : null;
  const scroll = keepScroll ? [content.scrollLeft, content.scrollTop] : [0, 0];
  if (preview) {
    content.replaceChildren(renderMarkdown(lines(activeText.replace(/\r\n/g, "\n")), blame));
    content.scrollTo(...scroll);
    return;
  }
  const fileDiags = !isDiff && selection.args.worktreeId
    ? diagnosticsByLine(selection.args.worktreeId, selection.path)
    : null;
  const grid = element("div", null, `code-grid ${isDiff ? state.diffMode : "file"}`);
  grid.classList.toggle("annotated", Boolean(blame));
  let matchLine;
  if (isDiff) {
    renderPatch(grid, patch, split, blame);
  } else {
    const source = lines(markdown ? activeText.replace(/\r\n/g, "\n") : activeText);
    const tokens = markdown ? markdownSource(source) : null;
    const jumpLine = state.pendingJump?.line ?? null;
    state.pendingJump = null;
    source.forEach((text, index) => {
      const number = index + 1;
      const matched = number === selection.search?.line || number === jumpLine;
      const ranges = number === selection.search?.line && text.startsWith(selection.search.snippet)
        ? selection.search.ranges : [];
      const syntax = tokens?.next().value;
      const diagSeverity = fileDiags?.get(number)?.severity ?? null;
      const diagClass = diagSeverity === "error" ? " diag-line-error"
        : diagSeverity === "warning" ? " diag-line-warning" : "";
      const cell = code(
        ranges.length || syntax ? "" : text,
        (matched ? "match-line" : "") + diagClass,
        result.language !== "text",
      );
      if (diagSeverity) {
        cell.title = fileDiags.get(number).messages.join("\n");
      }
      if (syntax) appendMarkdownSource(cell, syntax, ranges);
      else if (ranges.length) appendSearchHighlights(cell, text, ranges);
      if (blame) grid.append(blameGutter(blame.get(number)));
      appendViewerLine(grid, cell, { after: number });
      if (matched) matchLine = cell;
    });
  }
  content.replaceChildren(grid);
  renderInlinePromptCards();
  renderBatchPromptBar();
  if (gutterSelection && Math.max(gutterSelection.anchor, gutterSelection.end) < state.viewerLines.length) {
    state.gutterSelection = gutterSelection;
    updateLineSelection();
  }
  content.scrollTo(...scroll);
  if (!keepScroll) matchLine?.scrollIntoView({ block: "center", inline: "nearest" });
}

function previewPatch(patch, split) {
  if (!split) return { patch, splitTruncated: false };
  const bytes = new TextEncoder().encode(patch);
  if (bytes.length <= SPLIT_PREVIEW_LIMIT_BYTES) return { patch, splitTruncated: false };
  const head = new TextDecoder().decode(bytes.subarray(0, SPLIT_PREVIEW_LIMIT_BYTES), { stream: true });
  return { patch: head, splitTruncated: true };
}

function updateAllDiffsButton() {
  const control = $("view-all-diffs");
  control.setAttribute("aria-pressed", String(Boolean(state.allDiffs)));
  control.disabled = !state.allDiffs && !state.changes.length;
}

function toggleAllDiffs() {
  if (!state.allDiffs) {
    openAllDiffs();
    return;
  }
  state.allDiffs = null;
  updateAllDiffsButton();
  clearViewer();
}

// Shows every file of state.changes in the viewer; diffs fill in as they load.
function openAllDiffs() {
  layoutApi?.showViewer();
  const args = diffArgs();
  const request = ++state.viewRequest;
  const collapsed = new Set(state.changes.filter(file => file.viewed).map(file => file.path));
  state.allDiffs = { request, results: new Map(), collapsed, current: null };
  state.selection = { kind: "diff-all", path: null, search: null, args: args ?? {}, source: null };
  state.document = null;
  updateAllDiffsButton();
  renderViewer();
  updateFileSelection();
  if (args) void loadAllDiffs(request, args, state.changes.slice());
}

async function loadAllDiffs(request, args, files) {
  let next = 0;
  const active = () => state.allDiffs?.request === request && state.viewRequest === request;
  async function worker() {
    while (next < files.length) {
      const { path } = files[next++];
      let entry;
      try {
        entry = { result: await readAfterViewedWrite(() => invoke("get_diff_file_detail", { ...args, path })) };
      } catch (error) {
        entry = { error: errorMessage(error) };
      }
      if (!active()) return;
      state.allDiffs.results.set(path, entry);
      diffSection(path)?.querySelector(".diff-file-body").replaceWith(diffSectionBody(path));
      renderInlinePromptCards();
    }
  }
  await Promise.all(Array.from({ length: Math.min(ALL_DIFFS_CONCURRENCY, files.length) }, worker));
}

function renderAllDiffs(content, keepScroll) {
  const scroll = keepScroll ? [content.scrollLeft, content.scrollTop] : [0, 0];
  if (!state.changes.length) {
    note(content, "No changed files in this scope.");
    return;
  }
  const { collapsed } = state.allDiffs;
  const fragment = document.createDocumentFragment();
  for (const file of state.changes) {
    const section = element("details", null, "diff-file");
    section.dataset.path = file.path;
    section.open = !collapsed.has(file.path);
    section.addEventListener("toggle", () => {
      if (section.open) collapsed.delete(file.path);
      else collapsed.add(file.path);
    });
    const summary = element("summary", null, "diff-file-header");
    summary.title = file.old_path ? `${file.old_path} → ${file.path}` : file.path;
    summary.append(
      element("span", file.status, "badge"),
      element("span", summary.title, "diff-file-path"),
      element("small", file.is_binary ? "binary" : `+${file.additions} −${file.deletions}`),
    );
    section.append(summary, diffSectionBody(file.path));
    fragment.append(section);
  }
  content.replaceChildren(fragment);
  renderInlinePromptCards();
  renderBatchPromptBar();
  content.scrollTo(...scroll);
}

function diffSectionBody(path) {
  const body = element("div", null, "diff-file-body");
  const entry = state.allDiffs.results.get(path);
  const message = !entry ? "Loading diff…"
    : entry.error ?? (entry.result.summary.is_binary ? "Binary file · text preview unavailable." : null);
  if (message) {
    body.append(element("p", message, "empty"));
    return body;
  }
  const split = state.diffMode === "split";
  const { patch, splitTruncated } = previewPatch(entry.result.unified_diff, split);
  if (entry.result.truncated || splitTruncated) {
    body.append(element("p", "Preview truncated · 2 MB unified diff limit, 1 MB split preview limit.", "empty"));
  }
  const grid = element("div", null, `code-grid ${state.diffMode}`);
  renderPatch(grid, patch, split, null, path);
  body.append(grid);
  return body;
}

function diffSection(path) {
  return $("viewer-content").querySelector(`details.diff-file[data-path="${CSS.escape(path)}"]`);
}

function scrollToDiff(path) {
  if (!state.allDiffs) return;
  state.allDiffs.current = path;
  updateFileSelection();
  const section = diffSection(path);
  if (!section) return;
  section.open = true;
  section.scrollIntoView({ block: "start" });
}

function setAllDiffsOpen(open) {
  for (const section of $("viewer-content").querySelectorAll("details.diff-file")) section.open = open;
}

function updateEditorButtons() {
  const { selection, document: result } = state;
  const nod = $("editor").value === "nod";
  const openFile = $("open-editor");
  openFile.disabled = !selection?.args.worktreeId || !result || (nod && selection.kind === "file");
  labelControl(openFile, nod ? "Open current file in nod" : "Open current file in external editor");
  updateOpenDirButton();
  const root = $("root-editor");
  root.disabled = nod;
  root.title = nod
    ? "Choose an external editor in the viewer to open the Repository Root"
    : "Open the Repository Root in the external editor selected in the viewer";
}

function updateOpenDirButton() {
  const control = $("open-dir-editor");
  if ($("editor").value === "nod") {
    control.disabled = true;
    labelControl(control, "Open dir", "Choose an external editor to open the directory");
    return;
  }
  if (state.root) {
    const project = state.projects.find(item => item.id === state.root.projectId);
    const path = project?.repo.root_dir ?? "";
    control.disabled = !project;
    labelControl(
      control,
      "Open Repository Root in editor",
      path ? `Open Repository Root in editor (${path})` : "Open Repository Root in editor",
    );
    return;
  }
  if (state.worktree) {
    control.disabled = false;
    labelControl(
      control,
      "Open worktree directory in editor",
      `Open worktree directory in editor (${state.worktree.path})`,
    );
    return;
  }
  control.disabled = true;
  labelControl(control, "Open selected directory in editor");
}

async function openEditor() {
  const { selection } = state;
  const worktreeId = selection?.args.worktreeId;
  if (!worktreeId || !state.document) return;
  if ($("editor").value === "nod") {
    void openFile("file", selection.path);
    return;
  }
  try {
    await invoke("open_in_external_editor", {
      worktreeId,
      path: selection.path,
      editor: $("editor").value,
    });
    status("");
  } catch (error) {
    status(errorMessage(error), true);
  }
}

async function openDirInEditor() {
  const editor = $("editor").value;
  if (state.root) {
    await openRepositoryRoot({ editor });
    return;
  }
  const worktreeId = state.worktree?.id;
  if (!worktreeId) return;
  try {
    await invoke("open_in_external_editor", {
      worktreeId,
      path: null,
      editor,
    });
    status("");
  } catch (error) {
    status(errorMessage(error), true);
  }
}

let searchMode = "file";

function openSearch(mode) {
  if (!state.worktree && !state.root) return;
  ++state.searchRequest;
  searchMode = mode;
  $("search-title").textContent = mode === "file" ? "Find file" : "Find in files";
  // The Repository Root is not a worktree: "Current worktree" is unavailable there.
  const current = state.worktree
    ? option(`Current worktree · ${state.worktree.branch}`, state.worktree.id)
    : option("Current worktree · (Repository Root selected)", "");
  current.disabled = !state.worktree;
  const scope = $("search-worktree");
  scope.replaceChildren(
    current,
    option("Current project · All worktrees", "project:" + state.project.id),
    option("All projects · All worktrees", "all"),
  );
  if (!state.worktree) scope.value = "project:" + state.project.id;
  $("search-results").replaceChildren();
  status("", false, $("search-status"));
  if (!$("search").open) $("search").showModal();
  $("pattern").select();
}

async function search(event) {
  event.preventDefault();
  const request = ++state.searchRequest;
  const results = $("search-results");
  const feedback = $("search-status");
  results.replaceChildren();
  status("Searching…", false, feedback);
  const query = {
    worktree_id: $("search-worktree").value,
    pattern: $("pattern").value,
    mode: searchMode,
    case_sensitive: $("case-sensitive").checked,
    regex: $("regex").checked,
    max_results: 200,
    extensions: $("search-extensions").value.split(/[\s,]+/).filter(Boolean),
    include_tests: $("include-tests").checked,
  };
  try {
    const matches = await invoke("search_worktrees", { query });
    if (request !== state.searchRequest || !$("search").open) return;
    status(matches.length ? `${matches.length} results` : "No results.", false, feedback);
    results.replaceChildren(...matches.map(match => {
      const line = match.line == null ? "" : `:${match.line}:${match.column}`;
      const hit = button(null, () => {
        const alreadySelected = state.worktree?.id === match.worktree_id
          && (!match.project_id || state.project?.id === match.project_id);
        if (!alreadySelected && state.cleanup) {
          status("Close Clean up to switch worktrees.", true, feedback);
          return;
        }
        if (!alreadySelected && !selectWorktree(match.worktree_id, null, match.project_id)) {
          status("The worktree is unavailable. Refresh the workspace and try again.", true, feedback);
          return;
        }
        $("search").close();
        const search = match.line == null ? null : {
          line: match.line, snippet: match.line_text, ranges: match.match_ranges,
        };
        void openFile("file", match.path, search);
      }, "search-hit");
      const names = match.project_name
        ? [match.project_name, match.worktree_name]
        : [match.worktree_name];
      const label = element("span", names.join(" / ") + " / ");
      appendSearchHighlights(label, match.path, query.mode === "file" ? match.match_ranges : []);
      label.append(line);
      hit.append(label);
      if (match.line_text != null) {
        const snippet = element("small");
        appendSearchHighlights(snippet, match.line_text, match.match_ranges);
        hit.append(snippet);
      }
      return hit;
    }));
  } catch (error) {
    if (request === state.searchRequest) status(errorMessage(error), true, feedback);
  }
}

const AI_AGENTS = {
  claude: {
    id: "claude",
    label: "Claude",
    badgeClass: "ai-badge-claude",
    resumeCommand: id => (id ? `claude --resume ${id}` : "claude --continue"),
  },
  codex: {
    id: "codex",
    label: "Codex",
    badgeClass: "ai-badge-codex",
    resumeCommand: id => (id ? `codex resume ${id}` : "codex resume --last"),
  },
  gemini: {
    id: "gemini",
    label: "Gemini",
    badgeClass: "ai-badge-gemini",
    resumeCommand: id => (id ? `gemini --resume ${id}` : "gemini --resume latest"),
  },
  agy: {
    id: "agy",
    label: "AGY",
    badgeClass: "ai-badge-agy",
    resumeCommand: id => (id ? `agy --resume ${id}` : "agy --resume"),
  },
  aider: {
    id: "aider",
    label: "Aider",
    badgeClass: "ai-badge-aider",
    resumeCommand: () => "aider --restore-chat-history",
  },
  opencode: {
    id: "opencode",
    label: "OpenCode",
    badgeClass: "ai-badge-opencode",
    resumeCommand: () => "opencode --continue",
  },
};
const SAFE_SESSION_ID_RE = /^[A-Za-z0-9_-]{1,128}$/;
const AI_AUTO_RESUME_DELAY_MS = 700;

function createAiBadge(agentId) {
  const info = AI_AGENTS[agentId];
  if (!info) return null;
  const badge = element("span", info.label, `ai-badge ${info.badgeClass}`);
  badge.title = info.label + " AI session";
  return badge;
}

function buildAiResumeCommand(agentId, sessionId) {
  const info = AI_AGENTS[agentId];
  if (!info) return null;
  const safeId = sessionId && SAFE_SESSION_ID_RE.test(sessionId) ? sessionId : null;
  return info.resumeCommand(safeId);
}

function parseAiLaunchCommand(line) {
  const trimmed = line.trim();
  if (!trimmed) return null;
  const tokens = trimmed.split(/\s+/);
  let idx = 0;
  // Skip common env/wrapper prefixes like npx, pnpm dlx, env, etc.
  if (tokens[idx] === "npx" || tokens[idx] === "bunx" || tokens[idx] === "pnpx") idx += 1;
  else if (tokens[idx] === "pnpm" && tokens[idx + 1] === "dlx") idx += 2;
  const rawCmd = (tokens[idx] ?? "").split(/[\\/]/).pop().toLowerCase().replace(/\.(exe|cmd|bat|ps1)$/i, "");
  let agent = null;
  if (rawCmd === "claude") agent = "claude";
  else if (rawCmd === "codex") agent = "codex";
  else if (rawCmd === "gemini") agent = "gemini";
  else if (rawCmd === "agy" || rawCmd === "antigravity") agent = "agy";
  else if (rawCmd === "aider") agent = "aider";
  else if (rawCmd === "opencode") agent = "opencode";
  if (!agent) return null;

  let sessionId = null;
  const rest = tokens.slice(idx + 1);
  for (let i = 0; i < rest.length; i += 1) {
    const arg = rest[i];
    if ((arg === "--resume" || arg === "-r" || arg === "resume") && rest[i + 1] && !rest[i + 1].startsWith("-")) {
      const candidate = rest[i + 1];
      if (candidate !== "latest" && candidate !== "last" && SAFE_SESSION_ID_RE.test(candidate)) {
        sessionId = candidate;
      }
      break;
    }
    const eq = /^--resume=([A-Za-z0-9_-]{1,128})$/.exec(arg);
    if (eq && eq[1] !== "latest" && eq[1] !== "last") {
      sessionId = eq[1];
      break;
    }
  }
  return { agent, sessionId };
}

function parseAiTerminalTitle(rawTitle, currentAgent) {
  if (typeof rawTitle !== "string") return null;
  const raw = rawTitle.trim();
  if (!raw) return null;
  // Ignore typical OS shell executable/path titles.
  if (/^(administrator:\s*)?(windows\s+powershell|powershell(\s+\d+)?|pwsh|command\s+prompt|cmd(\.exe)?|bash|zsh|fish|sh|git\s+bash)$/i.test(raw)) {
    return null;
  }
  if (/^([a-z]:[\\/]|\/|~\/|\\\\)/i.test(raw) && !/\b(claude|codex|gemini|agy|antigravity|aider|opencode)\b/i.test(raw)) {
    return null;
  }
  const hasClaudeGlyph = /^[✳✶✻✽✢⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏⠂⠐⠁⠄⡀⢀⠠⠈]/.test(raw);
  const hasGeminiGlyph = /^[◇✦◆]/.test(raw);
  const cleaned = raw.replace(/^[✳✶✻✽✢⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏⠂⠐⠁⠄⡀⢀⠠⠈◇✦◆●○\s]+/, "").trim();
  if (!cleaned) return null;

  let detectedAgent = currentAgent ?? null;
  if (/\bclaude(\s+code)?\b/i.test(cleaned)) detectedAgent = "claude";
  else if (/\bcodex\b/i.test(cleaned)) detectedAgent = "codex";
  else if (/\bgemini\b/i.test(cleaned)) detectedAgent = "gemini";
  else if (/\b(antigravity|agy)\b/i.test(cleaned)) detectedAgent = "agy";
  else if (/\baider\b/i.test(cleaned)) detectedAgent = "aider";
  else if (/\bopencode\b/i.test(cleaned)) detectedAgent = "opencode";
  else if (hasClaudeGlyph && !detectedAgent) detectedAgent = "claude";
  else if (hasGeminiGlyph && !detectedAgent) detectedAgent = "gemini";

  if (!detectedAgent) return null;

  // Strip redundant leading agent prefix like "Claude Code - " or "Gemini: " when a real conversation title follows.
  const stripped = cleaned
    .replace(/^(claude\s*code|claude|codex|gemini|antigravity|agy|aider|opencode)\s*[-–—:|·]\s*/i, "")
    .trim();
  const title = stripped || cleaned;
  // Ignore bare agent name alone if we already have a richer title.
  const isBareAgentName = /^(claude(\s+code)?|codex|gemini|antigravity|agy|aider|opencode)$/i.test(title);
  return { agent: detectedAgent, title: isBareAgentName ? null : title };
}

function setupTerminalPane() {
  const renameDialog = $("terminal-rename");
  const titleInput = $("terminal-title-input");
  const encoder = new TextEncoder();
  const palette = [
    ["#9bd4ff", "#152231"],
    ["#ffd092", "#30241b"],
    ["#b8eaa5", "#1d2b21"],
    ["#e2bcff", "#292033"],
    ["#ffa9bc", "#301f28"],
    ["#8be6dd", "#162c2e"],
    ["#f0de93", "#2b281b"],
    ["#c0c7fe", "#20243a"],
  ];
  const panes = new Map();
  const pendingRestores = new Map(); // paneId -> savedTabs[]
  let focusedPane = null;
  let renaming = null;
  let nextTab = 0;
  let nextTabId = 0;
  let nextPaneId = 0;
  let sentMessageTimer;

  const isWindows = /Win/.test(navigator.platform) || /Windows/.test(navigator.userAgent);

  function notifyTerminalsChanged() {
    window.dispatchEvent(new Event("nod:terminals-changed"));
  }

  function isPaneVisible(pane) {
    return Boolean(pane && !pane.element.hidden && pane.element.isConnected);
  }

  function setTabVisibility(tab, isActive) {
    tab.output.classList.toggle("is-inactive", !isActive);
    tab.output.inert = !isActive;
    tab.output.setAttribute("aria-hidden", String(!isActive));
  }

  function renderTabButton(tab) {
    const badge = tab.aiAgent ? createAiBadge(tab.aiAgent) : null;
    const text = element("span", tab.title);
    if (badge) tab.select.replaceChildren(badge, text);
    else tab.select.replaceChildren(text);
  }

  function updatePaneControls(pane, focus = false) {
    pane.newTab.disabled = !invoke || !terminalTarget();
    pane.body.style.backgroundColor = pane.active?.background ?? "";
    for (const tab of pane.tabs) {
      tab.select.setAttribute("aria-pressed", String(tab === pane.active));
      setTabVisibility(tab, tab === pane.active);
      tab.close.disabled = tab.phase === "closing";
    }
    const active = pane.active;
    const aiInfo = active?.aiAgent ? AI_AGENTS[active.aiAgent] : null;
    const paneTitle = active?.aiTitle
      ? `${aiInfo ? aiInfo.label + ": " : ""}${active.aiTitle}`
      : (active?.title ?? "Terminal");
    pane.element.setAttribute("aria-label", paneTitle);
    const defaultHint = active?.aiTitle
      ? `${aiInfo ? "[" + aiInfo.label + "] " : ""}${active.aiTitle}`
      : "";
    const message = active?.message || (!active
      ? (state.root ? "Open a terminal tab in the Repository Root."
        : state.worktree ? "Open a terminal tab for the selected worktree." : "Select a worktree to open a terminal.")
      : defaultHint);
    status(message, active?.isError ?? false, pane.feedback);
    if (pane.resumeBtn) {
      const canResume = Boolean(active?.pendingResume && active?.aiAgent && active?.phase === "running");
      pane.resumeBtn.hidden = !canResume;
      if (canResume) {
        const label = AI_AGENTS[active.aiAgent]?.label ?? "AI";
        pane.resumeBtn.textContent = `↺ Resume ${label}`;
        pane.resumeBtn.title = buildAiResumeCommand(active.aiAgent, active.aiSessionId) ?? "";
      }
    }
    if (focus && isPaneVisible(pane)) {
      if (pane.active?.phase === "starting" || pane.active?.phase === "running") pane.active.term.focus();
      else if (pane.active) pane.active.select.focus({ preventScroll: true });
      else if (!pane.newTab.disabled) pane.newTab.focus({ preventScroll: true });
    }
  }

  function updateAllPanes() {
    tryRestorePendingTabs();
    for (const pane of panes.values()) updatePaneControls(pane);
  }

  function selectTab(pane, tab, focus = true) {
    pane.active = tab;
    if (focus) focusedPane = pane;
    updatePaneControls(pane, focus);
    if (tab) {
      void resizeTab(pane, tab);
      if (isPaneVisible(pane)) tab.term.refresh(0, tab.term.rows - 1);
    }
    notifyTerminalsChanged();
  }

  function setTitle(tab, title, { isCustom = false } = {}) {
    tab.title = title;
    if (isCustom) tab.customTitle = true;
    renderTabButton(tab);
    const agentPrefix = tab.aiAgent && AI_AGENTS[tab.aiAgent] ? `[${AI_AGENTS[tab.aiAgent].label}] ` : "";
    tab.select.title = agentPrefix + title + " · " + tab.worktreePath;
    tab.rename.setAttribute("aria-label", "Rename " + title);
    tab.close.setAttribute("aria-label", "Close " + title);
    tab.term.textarea?.setAttribute("aria-label", title + " terminal input");
    tab.output.setAttribute("aria-label", title + " shell output");
    if (tab.pane && tab === tab.pane.active) updatePaneControls(tab.pane);
    notifyTerminalsChanged();
  }

  function setTabAiAgent(tab, agentId, sessionId = null) {
    if (!AI_AGENTS[agentId]) return;
    let changed = false;
    if (tab.aiAgent !== agentId) {
      tab.aiAgent = agentId;
      changed = true;
    }
    if (sessionId && SAFE_SESSION_ID_RE.test(sessionId) && tab.aiSessionId !== sessionId) {
      tab.aiSessionId = sessionId;
      changed = true;
    }
    if (changed) {
      renderTabButton(tab);
      if (tab.pane && tab === tab.pane.active) updatePaneControls(tab.pane);
      notifyTerminalsChanged();
    }
  }

  function openRenameDialog(tab) {
    renaming = tab;
    titleInput.value = tab.title || tab.select.textContent;
    renameDialog.showModal();
    titleInput.select();
  }

  $("terminal-rename-form").addEventListener("submit", event => {
    event.preventDefault();
    const title = titleInput.value.trim();
    if (!title || !renaming) return;
    setTitle(renaming, title, { isCustom: true });
    renameDialog.close();
  });
  $("terminal-rename-cancel").addEventListener("click", () => renameDialog.close());
  renameDialog.addEventListener("close", () => { renaming = null; });

  function tabStatus(tab, message, isError = false) {
    tab.message = message;
    tab.isError = isError;
    if (tab.pane && tab === tab.pane.active) updatePaneControls(tab.pane);
  }

  function endTab(tab) {
    if (tab.phase === "closing" || tab.phase === "ended") return;
    tab.phase = "ended";
    tab.term.options.disableStdin = true;
    tabStatus(tab, "Shell exited.");
    notifyTerminalsChanged();
  }

  function reportOperationError(tab, error) {
    if (tab.phase !== "running") return;
    if (error?.kind === "NotFound") endTab(tab);
    else tabStatus(tab, errorMessage(error), true);
  }

  function dimensions(tab) {
    const size = tab.fit.proposeDimensions();
    if (!Number.isFinite(size?.cols) || !Number.isFinite(size?.rows)) {
      return { cols: tab.term.cols, rows: tab.term.rows };
    }
    return { cols: Math.min(1000, size.cols), rows: Math.min(1000, size.rows) };
  }

  // pty_spawn target for the current selection: a worktree, or a project's Repository Root.
  function terminalTarget() {
    if (state.root) {
      const project = state.projects.find(item => item.id === state.root.projectId);
      return project && {
        kind: "repository_root", id: project.id, path: project.repo.root_dir,
        label: project.name + ": Repository Root",
      };
    }
    const worktree = state.worktree;
    if (!worktree) return null;
    // Same "project: branch" naming as the Worktrees list.
    const project = projectForWorktree(worktree.id)?.name;
    return {
      kind: "worktree", id: worktree.id, path: worktree.path,
      label: (project ? project + ": " : "") + worktree.branch,
    };
  }

  async function startTab(tab, target) {
    try {
      const events = new window.__TAURI__.core.Channel(message => {
        if (tab.phase === "closing") return;
        if (message.type === "output") tab.term.write(Uint8Array.from(message.data));
        else if (message.type === "exit") endTab(tab);
      });
      tab.sessionId = await invoke("pty_spawn", {
        targetKind: target.kind,
        targetId: target.id,
        ...tab.size,
        events,
      });
      if (tab.phase !== "starting") return;
      tab.phase = "running";
      tabStatus(tab, "");
      if (tab.pane) void resizeTab(tab.pane, tab);
      if (tab.pendingResume && tab.aiAgent && state.autoResumeAi) {
        setTimeout(() => {
          if (tab.phase === "running" && tab.pendingResume) runResumeOnTab(tab);
        }, AI_AUTO_RESUME_DELAY_MS);
      }
      notifyTerminalsChanged();
    } catch (error) {
      if (tab.phase === "closing") return;
      tab.phase = "ended";
      tab.term.options.disableStdin = true;
      tabStatus(tab, errorMessage(error), true);
      notifyTerminalsChanged();
    }
  }

  function closeTab(tab) {
    tab.closing ??= finishClosingTab(tab);
    return tab.closing;
  }

  async function finishClosingTab(tab) {
    tab.phase = "closing";
    tab.term.options.disableStdin = true;
    tabStatus(tab, "Closing shell…");
    await tab.starting;
    try {
      if (tab.sessionId) await invoke("pty_close", { sessionId: tab.sessionId });
    } catch (error) {
      tab.phase = "ended";
      tab.closing = null;
      tabStatus(tab, errorMessage(error), true);
      notifyTerminalsChanged();
      return false;
    }
    const pane = tab.pane;
    const index = pane ? pane.tabs.indexOf(tab) : -1;
    if (pane && index !== -1) pane.tabs.splice(index, 1);
    tab.controls.remove();
    pane?.observer.unobserve(tab.output);
    tab.term.dispose();
    tab.output.remove();
    if (pane) {
      if (pane.active === tab) selectTab(pane, pane.tabs[index] ?? pane.tabs.at(-1) ?? null, false);
      else updatePaneControls(pane);
    }
    notifyTerminalsChanged();
    return true;
  }

  function runResumeOnTab(tab) {
    if (!tab || tab.phase !== "running" || !tab.aiAgent) return false;
    const cmd = buildAiResumeCommand(tab.aiAgent, tab.aiSessionId);
    if (!cmd) return false;
    tab.pendingResume = false;
    if (tab.pane) updatePaneControls(tab.pane, true);
    sendInput(tab, Array.from(encoder.encode(cmd + "\r")));
    notifyTerminalsChanged();
    return true;
  }

  function resolveSavedTarget(saved) {
    if (!saved) return null;
    const norm = p => String(p ?? "").replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
    const wantedPath = norm(saved.worktreePath);
    if (saved.targetKind === "repository_root") {
      const project = state.projects.find(p => p.id === saved.targetId)
        ?? (wantedPath ? state.projects.find(p => norm(p.repo.root_dir) === wantedPath) : null);
      if (project) {
        return {
          kind: "repository_root",
          id: project.id,
          path: project.repo.root_dir,
          label: project.name + ": Repository Root",
        };
      }
    } else {
      for (const project of state.projects) {
        const tree = project.repo.worktrees.find(t => t.id === saved.targetId)
          ?? (wantedPath ? project.repo.worktrees.find(t => norm(t.path) === wantedPath) : null);
        if (tree) {
          return {
            kind: "worktree",
            id: tree.id,
            path: tree.path,
            label: project.name + ": " + tree.branch,
          };
        }
      }
    }
    return null;
  }

  function openTab(pane = focusedPane ?? primaryPane, restoreOptions = null) {
    if (!pane) return null;
    const target = restoreOptions?.target ?? terminalTarget();
    if (!invoke || !target
      || (target.kind === "worktree" && state.cleanup?.deletingWorktreeIds?.has(target.id))) return null;
    const [accent, background] = palette[nextTab % palette.length];
    const worktreeLabel = target.label;
    const defaultLabel = worktreeLabel + " · " + ++nextTab;
    const label = restoreOptions?.title || defaultLabel;
    const output = element("div", null, "terminal-output");
    output.setAttribute("role", "region");
    const term = new window.Terminal({
      fontFamily: '"Cascadia Code", Consolas, monospace',
      fontSize: 13,
      cursorBlink: true,
      scrollback: 3000,
      theme: { foreground: "#e5ebf4", background, cursor: accent },
      ...(isWindows ? { windowsPty: { backend: "conpty", buildNumber: 22000 } } : {}),
    });
    const fit = new window.FitAddon.FitAddon();
    term.loadAddon(fit);
    const tab = {
      id: "term-tab-" + ++nextTabId,
      pane,
      output, term, fit, accent, background,
      title: label,
      customTitle: Boolean(restoreOptions?.customTitle),
      aiAgent: restoreOptions?.aiAgent && AI_AGENTS[restoreOptions.aiAgent] ? restoreOptions.aiAgent : null,
      aiSessionId: restoreOptions?.aiSessionId && SAFE_SESSION_ID_RE.test(restoreOptions.aiSessionId) ? restoreOptions.aiSessionId : null,
      aiTitle: restoreOptions?.aiTitle ?? null,
      pendingResume: Boolean(restoreOptions?.aiAgent && AI_AGENTS[restoreOptions.aiAgent]),
      cmdBuffer: "",
      targetKind: target.kind,
      targetId: target.id,
      worktreeId: target.kind === "worktree" ? target.id : null,
      worktreePath: target.path, worktreeLabel,
      phase: "starting",
      message: "Starting shell…",
      writes: Promise.resolve(),
    };
    tab.select = button(null, () => selectTab(tab.pane, tab, true), "terminal-tab-title");
    tab.rename = button("✎", () => openRenameDialog(tab), "terminal-tab-rename");
    tab.rename.title = "Rename terminal";
    tab.close = button("×", () => void closeTab(tab), "terminal-tab-close");
    tab.close.title = "Close terminal";
    const controls = element("div", null, "terminal-tab");
    controls.style.setProperty("--tab-accent", accent);
    controls.style.setProperty("--tab-background", background);
    controls.append(tab.select, tab.rename, tab.close);
    tab.controls = controls;
    setupTabReorder(tab);
    pane.tabList.append(controls);
    pane.viewport.append(output);
    if (pane.active) setTabVisibility(pane.active, false);
    term.open(output);
    term.onData(text => sendText(tab, text));
    term.onTitleChange(rawTitle => {
      const parsed = parseAiTerminalTitle(rawTitle, tab.aiAgent);
      if (!parsed) return;
      setTabAiAgent(tab, parsed.agent);
      if (parsed.title) {
        tab.aiTitle = parsed.title;
        tab.pendingResume = false;
        if (!tab.customTitle) setTitle(tab, parsed.title);
        else if (tab.pane && tab === tab.pane.active) updatePaneControls(tab.pane);
      }
    });
    setupClipboard(tab);
    term.onBinary(text => sendInput(tab, Array.from(text, char => char.charCodeAt(0))));
    pane.tabs.push(tab);
    setTitle(tab, label, { isCustom: tab.customTitle });
    tab.size = dimensions(tab);
    term.resize(tab.size.cols, tab.size.rows);
    tab.starting = startTab(tab, target);
    selectTab(pane, tab, !restoreOptions?.background);
    pane.observer.observe(output);
    controls.scrollIntoView({ block: "nearest", inline: "nearest" });
    return tab;
  }

  function tryRestorePendingTabs() {
    if (!pendingRestores.size || !state.projects.length) return;
    for (const [paneId, savedTabs] of [...pendingRestores.entries()]) {
      const pane = panes.get(paneId);
      pendingRestores.delete(paneId);
      if (!pane || pane.tabs.length) continue;
      let activeRestored = null;
      for (const saved of savedTabs) {
        const target = resolveSavedTarget(saved);
        if (!target) continue;
        const tab = openTab(pane, {
          target,
          title: saved.title,
          customTitle: saved.customTitle,
          aiAgent: saved.aiAgent,
          aiSessionId: saved.aiSessionId,
          aiTitle: saved.aiTitle,
          background: true,
        });
        if (tab && saved.isActive) activeRestored = tab;
      }
      if (activeRestored) selectTab(pane, activeRestored, false);
      else if (pane.tabs.length) selectTab(pane, pane.tabs[0], false);
    }
  }

  async function resizeTab(pane, tab) {
    if (tab.resizing || tab !== pane.active || tab.phase !== "running" || !isPaneVisible(pane)) return;
    tab.resizing = true;
    try {
      while (tab === pane.active && tab.phase === "running" && isPaneVisible(pane)) {
        const size = dimensions(tab);
        if (size.cols === tab.size.cols && size.rows === tab.size.rows) break;
        tab.size = size;
        tab.term.resize(size.cols, size.rows);
        await invoke("pty_resize", { sessionId: tab.sessionId, ...size });
      }
    } catch (error) {
      reportOperationError(tab, error);
    } finally {
      tab.resizing = false;
    }
  }

  const PTY_WRITE_CHUNK_BYTES = 512;
  const PTY_WRITE_CHUNK_DELAY_MS = 10;

  function nextWriteChunkEnd(data, offset) {
    const limit = Math.min(offset + PTY_WRITE_CHUNK_BYTES, data.length);
    if (limit >= data.length) return limit;
    let end = limit;
    while (end > offset && (data[end] & 0xC0) === 0x80) end -= 1;
    return end > offset ? end : limit;
  }

  function sendInput(tab, data) {
    if (tab.phase === "closing" || tab.phase === "ended" || !data.length) return;
    tab.writes = tab.writes.then(async () => {
      await tab.starting;
      if (tab.phase !== "running") return;
      if (data.length <= PTY_WRITE_CHUNK_BYTES) {
        await invoke("pty_write", { sessionId: tab.sessionId, data });
        return;
      }
      for (let offset = 0; offset < data.length;) {
        if (tab.phase !== "running") break;
        const end = nextWriteChunkEnd(data, offset);
        await invoke("pty_write", { sessionId: tab.sessionId, data: data.slice(offset, end) });
        offset = end;
        if (offset < data.length) {
          await new Promise(resolve => setTimeout(resolve, PTY_WRITE_CHUNK_DELAY_MS));
        }
      }
    }).catch(error => reportOperationError(tab, error));
  }

  function setupTabReorder(tab) {
    const { controls } = tab;
    let drag = null;
    let suppressClick = false;

    controls.addEventListener("pointerdown", event => {
      if (event.button !== 0) return;
      if (event.target.closest(".terminal-tab-rename, .terminal-tab-close")) return;
      drag = { pointerId: event.pointerId, startX: event.clientX, active: false };
    });

    controls.addEventListener("pointermove", event => {
      if (!drag || event.pointerId !== drag.pointerId) return;
      const pane = tab.pane;
      if (!pane) return;
      if (!drag.active) {
        if (Math.abs(event.clientX - drag.startX) < 6) return;
        drag.active = true;
        controls.setPointerCapture(event.pointerId);
        controls.classList.add("is-dragging");
        pane.tabList.classList.add("is-reordering");
      }
      const currentIndex = pane.tabs.indexOf(tab);
      if (currentIndex === -1) return;
      let targetIndex = 0;
      for (const other of pane.tabs) {
        if (other === tab) continue;
        const rect = other.controls.getBoundingClientRect();
        if (event.clientX > rect.left + rect.width / 2) targetIndex += 1;
      }
      if (targetIndex !== currentIndex) {
        pane.tabs.splice(currentIndex, 1);
        pane.tabs.splice(targetIndex, 0, tab);
        const nextSibling = pane.tabs[targetIndex + 1]?.controls ?? null;
        pane.tabList.insertBefore(controls, nextSibling);
        notifyTerminalsChanged();
      }
    });

    function finishDrag(event) {
      if (!drag || event.pointerId !== drag.pointerId) return;
      const wasActive = drag.active;
      drag = null;
      if (wasActive) {
        if (controls.hasPointerCapture(event.pointerId)) {
          controls.releasePointerCapture(event.pointerId);
        }
        controls.classList.remove("is-dragging");
        tab.pane?.tabList.classList.remove("is-reordering");
        suppressClick = true;
        setTimeout(() => { suppressClick = false; }, 0);
      }
    }

    controls.addEventListener("pointerup", finishDrag);
    controls.addEventListener("pointercancel", finishDrag);
    controls.addEventListener("click", event => {
      if (!suppressClick) return;
      suppressClick = false;
      event.preventDefault();
      event.stopPropagation();
    }, { capture: true });
  }

  function registerPane({ element: paneEl, bar, newTab, tabList, viewport, feedback, resumeBtn, isPrimary }) {
    const id = "terminal-" + ++nextPaneId;
    const body = viewport.parentElement;
    const pane = {
      id,
      isPrimary,
      element: paneEl,
      bar,
      newTab,
      tabList,
      viewport,
      body,
      feedback,
      resumeBtn,
      tabs: [],
      active: null,
      observer: null,
    };
    pane.observer = new ResizeObserver(() => {
      if (pane.active) void resizeTab(pane, pane.active);
    });
    pane.observer.observe(viewport);
    newTab.addEventListener("click", () => openTab(pane));
    resumeBtn?.addEventListener("click", () => {
      if (pane.active) runResumeOnTab(pane.active);
    });
    const markFocused = () => {
      if (focusedPane !== pane) {
        focusedPane = pane;
        notifyTerminalsChanged();
      }
    };
    paneEl.addEventListener("pointerdown", markFocused, { capture: true });
    paneEl.addEventListener("focusin", markFocused);
    paneEl.addEventListener("nod:terminal-shown", () => {
      notifyPaneShown(id, true);
    });
    panes.set(id, pane);
    if (!focusedPane) focusedPane = pane;
    updatePaneControls(pane);
    return pane;
  }

  const primaryPane = registerPane({
    element: $("panel-terminal"),
    bar: $("panel-terminal").querySelector(".terminal-bar"),
    newTab: $("terminal-new"),
    tabList: $("terminal-tabs"),
    viewport: $("terminal-content"),
    feedback: $("terminal-status"),
    resumeBtn: $("terminal-resume"),
    isPrimary: true,
  });

  function createSplitPane() {
    const paneEl = element("section", null, "panel terminal-pane");
    paneEl.setAttribute("aria-label", "Terminal");
    const bar = element("div", null, "terminal-bar");
    const newTab = element("button", null, "icon-button terminal-new");
    newTab.type = "button";
    newTab.setAttribute("aria-label", "New tab");
    newTab.title = "New tab";
    const plusSvg = $("terminal-new").querySelector("svg");
    if (plusSvg) newTab.append(plusSvg.cloneNode(true));
    const tabList = element("div", null, "terminal-tabs");
    tabList.setAttribute("role", "group");
    tabList.setAttribute("aria-label", "Terminal sessions");
    bar.append(newTab, tabList);
    const body = element("div", null, "terminal-body");
    const viewport = element("div", null, "terminal-content");
    body.append(viewport);
    const footer = element("div", null, "terminal-footer");
    const feedback = element("div", null, "terminal-status");
    feedback.setAttribute("role", "status");
    const resumeBtn = element("button", null, "terminal-resume-btn");
    resumeBtn.type = "button";
    resumeBtn.hidden = true;
    footer.append(feedback, resumeBtn);
    paneEl.append(bar, body, footer);
    const pane = registerPane({ element: paneEl, bar, newTab, tabList, viewport, feedback, resumeBtn, isPrimary: false });
    notifyTerminalsChanged();
    return pane.id;
  }

  function transferTabs(sourcePane, targetPane) {
    if (!sourcePane || !targetPane || sourcePane === targetPane) return;
    const moved = sourcePane.tabs.splice(0);
    const previousActive = sourcePane.active;
    sourcePane.active = null;
    for (const tab of moved) {
      sourcePane.observer.unobserve(tab.output);
      tab.pane = targetPane;
      targetPane.tabs.push(tab);
      targetPane.tabList.append(tab.controls);
      targetPane.viewport.append(tab.output);
      targetPane.observer.observe(tab.output);
      setTabVisibility(tab, false);
    }
    if (!targetPane.active && moved.length) {
      targetPane.active = previousActive ?? moved[0];
    }
    updatePaneControls(sourcePane);
    updatePaneControls(targetPane);
    if (targetPane.active && isPaneVisible(targetPane)) {
      void resizeTab(targetPane, targetPane.active);
      targetPane.active.term.refresh(0, targetPane.active.term.rows - 1);
    }
  }

  function removeSplitPane(paneId, fallbackPaneId = primaryPane.id) {
    const pane = panes.get(paneId);
    if (!pane || pane.isPrimary) return;
    const target = panes.get(fallbackPaneId) ?? primaryPane;
    if (pane.tabs.length) transferTabs(pane, target);
    pane.observer.disconnect();
    pane.element.remove();
    panes.delete(paneId);
    if (focusedPane === pane) focusedPane = target;
    notifyTerminalsChanged();
  }

  function notifyPaneShown(paneId, autoOpen = true) {
    const pane = panes.get(paneId);
    if (!pane) return;
    tryRestorePendingTabs();
    updatePaneControls(pane);
    if (autoOpen && !pane.tabs.length && !pendingRestores.has(paneId) && !pane.newTab.disabled) openTab(pane);
    else selectTab(pane, pane.active, true);
  }

  function refreshVisiblePanes() {
    for (const pane of panes.values()) {
      if (!isPaneVisible(pane)) continue;
      updatePaneControls(pane);
      if (pane.active) {
        void resizeTab(pane, pane.active);
        pane.active.term.refresh(0, pane.active.term.rows - 1);
      }
    }
  }

  function findTabById(tabId) {
    for (const pane of panes.values()) {
      const tab = pane.tabs.find(item => item.id === tabId);
      if (tab) return { pane, tab };
    }
    return null;
  }

  function activeTab() {
    if (focusedPane?.active) return focusedPane.active;
    for (const pane of panes.values()) {
      if (isPaneVisible(pane) && pane.active) return pane.active;
    }
    for (const pane of panes.values()) {
      if (pane.active) return pane.active;
    }
    return null;
  }

  function getSnapshot() {
    return [...panes.values()].map(pane => ({
      paneId: pane.id,
      isPrimary: pane.isPrimary,
      visible: isPaneVisible(pane),
      isFocused: pane === focusedPane,
      activeAiTitle: pane.active?.aiTitle ?? null,
      activeAiAgent: pane.active?.aiAgent ?? null,
      tabs: pane.tabs.map(tab => ({
        id: tab.id,
        title: tab.title,
        customTitle: tab.customTitle,
        aiAgent: tab.aiAgent,
        aiSessionId: tab.aiSessionId,
        aiTitle: tab.aiTitle,
        pendingResume: tab.pendingResume,
        accent: tab.accent,
        targetKind: tab.targetKind,
        targetId: tab.targetId,
        worktreeLabel: tab.worktreeLabel,
        worktreePath: tab.worktreePath,
        phase: tab.phase,
        isActive: tab === pane.active,
      })),
    }));
  }

  function serializePaneTabs(paneId) {
    const pending = pendingRestores.get(paneId);
    if (pending?.length) return pending;
    const pane = panes.get(paneId);
    if (!pane) return [];
    return pane.tabs
      .filter(tab => tab.phase !== "closing")
      .map(tab => ({
        title: tab.title,
        customTitle: tab.customTitle,
        aiAgent: tab.aiAgent,
        aiSessionId: tab.aiSessionId,
        aiTitle: tab.aiTitle,
        targetKind: tab.targetKind,
        targetId: tab.targetId,
        worktreePath: tab.worktreePath,
        worktreeLabel: tab.worktreeLabel,
        isActive: tab === pane.active,
      }));
  }

  function queueRestorePaneTabs(paneId, savedTabs) {
    if (!Array.isArray(savedTabs) || !savedTabs.length) return;
    pendingRestores.set(paneId, savedTabs);
    tryRestorePendingTabs();
  }

  window.addEventListener("nod:worktree-changed", updateAllPanes);

  function trackCommandInput(tab, text) {
    for (const ch of text) {
      if (ch === "\r" || ch === "\n") {
        const parsed = parseAiLaunchCommand(tab.cmdBuffer);
        tab.cmdBuffer = "";
        if (parsed) {
          tab.pendingResume = false;
          setTabAiAgent(tab, parsed.agent, parsed.sessionId);
        }
      } else if (ch === "\x03" || ch === "\x15") {
        tab.cmdBuffer = "";
      } else if (ch === "\x7f" || ch === "\b") {
        tab.cmdBuffer = tab.cmdBuffer.slice(0, -1);
      } else if (ch >= " " && tab.cmdBuffer.length < 256) {
        tab.cmdBuffer += ch;
      }
    }
  }

  function sendText(tab, text) {
    if (!text) return;
    trackCommandInput(tab, text);
    sendInput(tab, Array.from(encoder.encode(text)));
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const previous = document.activeElement;
      const field = element("textarea", null, "clipboard-fallback");
      field.value = text;
      field.readOnly = true;
      document.body.append(field);
      try {
        field.select();
        if (!document.execCommand("copy")) throw new Error("Clipboard copy failed.");
      } finally {
        field.remove();
        previous?.focus({ preventScroll: true });
      }
    }
  }

  function setupClipboard(tab) {
    const { term, output } = tab;
    const mac = /Mac/.test(navigator.platform);
    const report = error => tabStatus(tab, errorMessage(error), true);

    async function pasteFromClipboard() {
      try {
        const text = await navigator.clipboard.readText();
        if (text) term.paste(text);
      } catch (error) {
        report(error);
      }
    }

    term.attachCustomKeyEventHandler(event => {
      if (event.isComposing) return true;
      // Shift+Enter inserts a newline in AI CLIs (ESC CR, as Alt+Enter) instead of submitting.
      if (event.key === "Enter" && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey) {
        if (event.type === "keydown") {
          event.preventDefault();
          sendText(tab, "\x1b\r");
        }
        return false;
      }
      if (event.type !== "keydown" || event.altKey) return true;
      const key = event.key.toLowerCase();
      const control = event.ctrlKey && !event.metaKey;
      const command = mac && event.metaKey && !event.ctrlKey;
      if (key === "c" && (command || (control && (!mac || event.shiftKey))) && term.hasSelection()) {
        event.preventDefault();
        void copyText(term.getSelection()).catch(report);
        return false;
      }
      if (key === "v" && control && event.shiftKey) {
        event.preventDefault();
        void pasteFromClipboard();
        return false;
      }
      // The capture listener owns native paste events, including external input.
      if (key === "v" && !event.shiftKey && (command || (!mac && control))) return false;
      return true;
    });

    output.addEventListener("paste", event => {
      event.preventDefault();
      event.stopPropagation();
      const text = event.clipboardData?.getData("text/plain");
      if (text) term.paste(text);
    }, { capture: true });
    output.addEventListener("contextmenu", event => {
      event.preventDefault();
      event.stopPropagation();
      if (term.hasSelection()) {
        const selection = term.getSelection();
        term.clearSelection();
        void copyText(selection).catch(report);
      } else {
        void pasteFromClipboard();
      }
    }, { capture: true });
  }

  // "Terminal here": always a new tab for the current selection, showing the pane first.
  function openHere(showTerminal) {
    const targetPane = (focusedPane && isPaneVisible(focusedPane)) ? focusedPane : primaryPane;
    if (targetPane.newTab.disabled) return;
    if (!isPaneVisible(targetPane)) {
      const count = targetPane.tabs.length;
      showTerminal(); // opens the first tab itself when there was none
      if (targetPane.tabs.length > count) return;
    }
    openTab(targetPane);
  }

  function normalizePathForMatch(value) {
    return String(value ?? "").replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
  }

  function tabMatchesTarget(tab, target) {
    if (!tab || tab.phase !== "running") return false;
    if (!target) return true;
    if (target.worktreeId && (tab.targetId === target.worktreeId || tab.worktreeId === target.worktreeId)) {
      return true;
    }
    if (target.worktreePath && normalizePathForMatch(tab.worktreePath) === normalizePathForMatch(target.worktreePath)) {
      return true;
    }
    return false;
  }

  function findTargetTab(target = null) {
    const hasFilter = Boolean(target?.worktreeId || target?.worktreePath);
    if (!hasFilter) return activeTab();

    // 1. Prefer the active tab of the currently focused pane if it belongs to this worktree.
    if (focusedPane?.active && tabMatchesTarget(focusedPane.active, target)) {
      return focusedPane.active;
    }
    // 2. Prefer an active tab in any visible pane for this worktree.
    for (const pane of panes.values()) {
      if (isPaneVisible(pane) && pane.active && tabMatchesTarget(pane.active, target)) {
        return pane.active;
      }
    }
    // 3. Prefer a running AI CLI tab in this worktree across all panes.
    const matching = [];
    for (const pane of panes.values()) {
      for (const tab of pane.tabs) {
        if (tabMatchesTarget(tab, target)) matching.push(tab);
      }
    }
    return matching.find(tab => tab.aiAgent) ?? matching[0] ?? null;
  }

  function currentSendTarget() {
    if (state.worktree) return { worktreeId: state.worktree.id, worktreePath: state.worktree.path };
    if (state.root) return { worktreeId: state.root.projectId, worktreePath: null };
    return null;
  }

  function sendLocation(location, worktreePath, showTerminal, worktreeId = state.worktree?.id ?? null) {
    const target = (worktreeId || worktreePath) ? { worktreeId, worktreePath } : currentSendTarget();
    const tab = findTargetTab(target);
    clearTimeout(sentMessageTimer);
    if (tab?.phase !== "running") {
      status("Open a terminal tab for this worktree first", true);
      return false;
    }
    const { absolute, text } = formatTerminalLocation(location, worktreePath, tab.worktreePath, state.sendTemplate);
    if (text === null) {
      status("This path contains control characters and cannot be sent", true);
      return false;
    }
    if (!isPaneVisible(tab.pane)) showTerminal(tab.pane.id);
    if (tab.pane.active !== tab) selectTab(tab.pane, tab, true);
    else tab.term.focus();
    tab.term.paste(text);
    const message = absolute ? `Sent as an absolute path to a tab in ${tab.worktreeLabel}` : "";
    status(message);
    if (message) {
      sentMessageTimer = setTimeout(() => {
        if ($("status").textContent === message) status("");
      }, 4000);
    }
    return true;
  }

  function pasteText(text, showTerminal, target = null) {
    const resolvedTarget = target ?? currentSendTarget();
    const tab = findTargetTab(resolvedTarget);
    if (tab?.phase !== "running") {
      status("Open a terminal tab for this worktree first", true);
      return false;
    }
    if (!isPaneVisible(tab.pane)) showTerminal(tab.pane.id);
    if (tab.pane.active !== tab) selectTab(tab.pane, tab, true);
    else tab.term.focus();
    tab.term.paste(text);
    return true;
  }

  function tabMatchesAnyWorktree(tab, ids, paths = null) {
    if (ids?.has(tab.worktreeId)) return true;
    if (paths?.size && tab.targetKind === "worktree" && tab.worktreePath) {
      return paths.has(normalizeWorktreePath(tab.worktreePath));
    }
    return false;
  }

  function getOpenWorktreeTabs(ids, paths = null) {
    return [...panes.values()]
      .flatMap(pane => pane.tabs.filter(tab => tabMatchesAnyWorktree(tab, ids, paths)))
      .map(tab => ({
        id: tab.id,
        worktreeId: tab.worktreeId,
        worktreeLabel: tab.worktreeLabel,
        title: tab.label.textContent || tab.title,
        phase: tab.phase,
      }));
  }

  async function closeWorktreeTabs(ids, paths = null) {
    const matching = [...panes.values()].flatMap(pane =>
      pane.tabs.filter(tab => tabMatchesAnyWorktree(tab, ids, paths)));
    const closed = await Promise.all(matching.map(closeTab));
    return new Set(matching.filter((_, index) => !closed[index]).map(tab => tab.worktreeId));
  }

  return {
    primaryPaneId: primaryPane.id,
    getPaneElement: paneId => panes.get(paneId)?.element ?? null,
    getPaneBar: paneId => panes.get(paneId)?.bar ?? null,
    createSplitPane,
    removeSplitPane,
    transferTabsById: (fromId, toId) => transferTabs(panes.get(fromId), panes.get(toId)),
    notifyPaneShown,
    refreshVisiblePanes,
    getSnapshot,
    serializePaneTabs,
    queueRestorePaneTabs,
    openTabInPane: paneId => openTab(panes.get(paneId) ?? primaryPane),
    resumeTabById: tabId => {
      const found = findTabById(tabId);
      if (found) runResumeOnTab(found.tab);
    },
    focusTab: tabId => {
      const found = findTabById(tabId);
      if (found) selectTab(found.pane, found.tab, true);
    },
    renameTab: tabId => {
      const found = findTabById(tabId);
      if (found) openRenameDialog(found.tab);
    },
    closeTabById: tabId => {
      const found = findTabById(tabId);
      if (found) void closeTab(found.tab);
    },
    sendLocation,
    pasteText,
    openHere,
    getOpenWorktreeTabs,
    closeWorktreeTabs,
  };
}

const historyShortcutDefaults = { back: "Alt+ArrowLeft", forward: "Alt+ArrowRight" };
const shortcutDefaults = {
  ...historyShortcutDefaults,
  send_to_terminal: "Mod+Shift+KeyL",
  save: "Mod+KeyS",
};
const shortcutModifiers = ["Ctrl", "Alt", "Shift", "Meta", "Mod"];

function validShortcut(binding) {
  if (typeof binding !== "string" || binding.length > 64) return false;
  const parts = binding.split("+");
  const code = parts.pop();
  return /^[A-Za-z0-9]{1,32}$/.test(code) && !shortcutModifiers.includes(code)
    && parts.every(part => shortcutModifiers.includes(part))
    && new Set(parts).size === parts.length;
}

async function migrateHistoryShortcuts(save) {
  const key = "nod.historyShortcuts";
  let stored;
  try {
    stored = localStorage.getItem(key);
  } catch {
    return;
  }
  if (stored === null) return;

  let previous;
  try {
    previous = JSON.parse(stored);
  } catch {
    return;
  }
  const changes = {};
  for (const action of Object.keys(historyShortcutDefaults)) {
    const value = previous?.[action];
    // Older releases recorded Ctrl as "Control".
    const binding = typeof value === "string" ? value.replace(/(^|\+)Control\+/g, "$1Ctrl+") : value;
    if (validShortcut(binding)) changes[action] = binding;
  }
  if (Object.keys(changes).length) {
    await save(changes);
    localStorage.removeItem(key);
  }
}

function setupShortcuts(loadShortcuts, saveShortcuts) {
  const dialog = $("shortcuts");
  const feedback = $("shortcut-status");
  const instructions = "Select a shortcut, then press a new key combination.";
  const actionLabels = {
    back: "Back",
    forward: "Forward",
    send_to_terminal: "Send to terminal",
    save: "Save file",
  };
  const actions = Object.keys(actionLabels);
  const mod = /Mac/.test(navigator.platform) ? "Meta" : "Ctrl";
  let shortcuts = shortcutDefaults;
  let recording = null;
  let busy = false;

  function canonicalBinding(binding) {
    const parts = binding.split("+");
    const code = parts.pop();
    const modifiers = new Set(parts.map(part => part === "Mod" ? mod : part));
    return [...shortcutModifiers.filter(part => modifiers.has(part)), code].join("+");
  }

  function render() {
    for (const action of actions) {
      const binding = canonicalBinding(shortcuts[action]);
      const aria = binding.replace(/(^|\+)Ctrl\+/, "$1Control+").replace(/(Key|Digit)([A-Z0-9])$/, "$2");
      const label = binding.replace(/Arrow(Left|Right)$/, (_, key) => key === "Left" ? "←" : "→")
        .replace(/(Key|Digit)([A-Z0-9])$/, "$2");
      const control = action === "send_to_terminal" ? null
        : action === "save" ? $("save-file")
        : $(`history-${action}`);
      if (control) {
        control.title = `${actionLabels[action]} (${label})`;
        control.setAttribute("aria-keyshortcuts", aria);
      }
      $(`bind-${action}`).textContent = recording === action ? "Press keys…" : label;
    }
  }

  function update(value) {
    shortcuts = value;
    render();
  }

  async function run(action) {
    if (busy) return;
    busy = true;
    const controls = [...dialog.querySelectorAll("button")];
    for (const control of controls) control.disabled = true;
    try {
      await action();
      status(instructions, false, feedback);
    } catch (error) {
      status(errorMessage(error), true, feedback);
    } finally {
      for (const control of controls) control.disabled = false;
      busy = false;
      render();
    }
  }

  $("open-shortcuts").disabled = true;
  $("open-shortcuts").addEventListener("click", () => {
    dialog.showModal();
    $("open-shortcuts").setAttribute("aria-expanded", "true");
    void run(loadShortcuts);
  });
  $("close-shortcuts").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    $("open-shortcuts").setAttribute("aria-expanded", "false");
    recording = null;
    status(instructions, false, feedback);
    render();
  });
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
  $("reset-shortcuts").addEventListener("click", () => {
    recording = null;
    void run(() => saveShortcuts(shortcutDefaults));
  });
  for (const [action, step] of [["back", -1], ["forward", 1]]) {
    $(`history-${action}`).addEventListener("click", () => navigateHistory(step));
  }
  for (const action of actions) {
    $(`bind-${action}`).addEventListener("click", () => {
      recording = action;
      status("Press a key with Ctrl, Alt or Meta. Esc cancels.", false, feedback);
      render();
    });
  }

  function handle(event) {
    if (event.isComposing || event.repeat) return false;
    const { ctrlKey, altKey, metaKey, shiftKey, code } = event;
    const combo = [
      ctrlKey && "Ctrl", altKey && "Alt", shiftKey && "Shift", metaKey && "Meta", code,
    ].filter(Boolean).join("+");
    if (dialog.open) {
      if (!recording || busy || code === "Tab") return true;
      event.preventDefault();
      if (code === "Escape") {
        recording = null;
        status(instructions, false, feedback);
        render();
      } else if ((ctrlKey || altKey || metaKey)
        && /^(Key[A-Z]|Digit[0-9]|Arrow(Left|Right|Up|Down)|F([1-9]|1[0-2]))$/.test(code)
        && validShortcut(combo)) {
        const searchConflict = (ctrlKey || metaKey) && !altKey
          && ((!shiftKey && code === "KeyP") || (shiftKey && code === "KeyF"));
        // Alt+1..9 select worktrees and Alt+0 the Repository Root.
        const worktreeConflict = altKey && !ctrlKey && !metaKey && !shiftKey && /^Digit[0-9]$/.test(code);
        const shortcutConflict = actions.some(action => action !== recording
          && canonicalBinding(shortcuts[action]) === combo);
        if (searchConflict || worktreeConflict || shortcutConflict) {
          status("That shortcut is already in use. Press a different combination.", true, feedback);
        } else {
          const action = recording;
          recording = null;
          void run(() => saveShortcuts({ [action]: combo }));
        }
      }
      return true;
    }

    if ($("search").open) return false;
    if (combo === canonicalBinding(shortcuts.save) && canSaveCurrentFile()) {
      event.preventDefault();
      void saveCurrentFile();
      return true;
    }
    if (event.target?.closest?.("input, textarea, select, [contenteditable]")) return false;
    if (combo === canonicalBinding(shortcuts.send_to_terminal) && triggerSendSelectedToTerminal()) {
      event.preventDefault();
      return true;
    }
    const step = combo === canonicalBinding(shortcuts.back) ? -1
      : combo === canonicalBinding(shortcuts.forward) ? 1 : 0;
    if (!step) return false;
    event.preventDefault();
    navigateHistory(step);
    return true;
  }

  render();
  return { update, handle };
}

function setupLayout(updateShortcuts, terminal) {
  const sides = ["left", "right", "top", "bottom"];
  const groupOrder = ["top", "left", "bottom", "right"];
  const sideLabels = { top: "Top", left: "Left", bottom: "Bottom", right: "Right" };
  const MIN_HORIZONTAL_DOCK_SIZE = 120;
  const MIN_VERTICAL_DOCK_SIZE = 80;
  const MAX_DOCK_SIZE = 10000;
  const MAX_SIDE_SLOTS = 4;
  const MAX_EDGE_SLOTS = 2;
  const DOCK_DRAG_MARGIN_PX = 24;
  const DOCK_RESIZE_PADDING_PX = 5;
  const SPLIT_RESIZER_PX = 5;
  const MIN_SPLIT_RATIO = 0.1;
  const MAX_SPLIT_RATIO = 0.9;
  const SPLIT_KEY_STEP = 0.05;
  const WORKSPACE_LAYOUT_KEY = "nod:workspace-layout:v1";
  const maxSlotForSide = side => (side === "left" || side === "right" ? MAX_SIDE_SLOTS : MAX_EDGE_SLOTS);
  const names = {
    projects: "Worktrees",
    diff_files: "Changed Files",
    worktree_files: "Worktree Files",
    terminal: "Terminal",
    pull_requests: "Pull Requests",
    project_tree: "Project Files",
    debug_console: "Debug Console",
    panel_manager: "Panel Manager",
  };
  const defaults = {
    version: 1,
    github: { enabled: true, poll_interval_minutes: DEFAULT_CI_POLL_MINUTES, project_poll_intervals: {} },
    lsp: { enabled: true, servers: {} },
    edit_history: { enabled: true },
    shortcuts: shortcutDefaults,
    terminal: { send_template: defaultSendTemplate, auto_resume_ai: false },
    layout: {
      viewer_visible: true,
      remember_layout: true,
      project_bar: { position: "top", size: 44 },
      docks: { left: { size: 300 }, right: { size: 300 }, top: { size: 240 }, bottom: { size: 260 } },
      panels: {
        projects: { position: "left", slot: 1, visible: true },
        diff_files: { position: "left", slot: 2, visible: true },
        worktree_files: { position: "left", slot: 2, visible: false },
        terminal: { position: "bottom", slot: 1, visible: false },
        pull_requests: { position: "left", slot: 1, visible: false },
        project_tree: { position: "left", slot: 2, visible: false },
        debug_console: { position: "bottom", slot: 2, visible: false },
        panel_manager: { position: "right", slot: 1, visible: false },
      },
    },
  };
  const workspace = $("workspace");
  const dockFrame = $("dock-frame");
  const viewerPane = $("viewer-pane");
  const maximizedHost = $("maximized-host");
  const viewerMaximizeBtn = $("viewer-maximize");
  const viewerCloseBtn = $("viewer-close");
  const viewerToggleBtn = $("activity-viewer");
  const dialog = $("settings-dialog");
  const form = $("settings-form");
  const feedback = $("settings-status");
  const panelIcons = $("panel-icons").content;
  const controlIcons = $("pane-control-icons").content;
  const dockSizes = {};
  const lastAutoCols = { left: 0, right: 0 };
  const dockTrees = { left: null, right: null, top: null, bottom: null };
  const savedPanelSplits = new Map();
  let savedTerminalGroups = [];
  const collapsedPmGroups = new Set();
  let settings;
  let recoveryBackup;
  let busy = false;
  let layoutReady = false;
  let saveLayoutTimer = null;
  let activePanelDrag = null;
  let viewerVisible = true;
  let maximizedTarget = null; // null | { type: "viewer" } | { type: "leaf", side, leafId }
  let nextLeafId = 0;
  let nextSplitId = 0;

  function clonePanelIcon(panelName) {
    const id = panelName.replaceAll("_", "-");
    const svg = panelIcons.querySelector('[data-icon="' + id + '"] svg');
    return svg ? svg.cloneNode(true) : null;
  }

  function cloneControlIcon(iconName) {
    const svg = controlIcons.querySelector('[data-icon="' + iconName + '"] svg');
    return svg ? svg.cloneNode(true) : null;
  }

  const panels = Object.entries(names).map(([name, label]) => {
    const id = name.replaceAll("_", "-");
    const node = $("panel-" + id);
    const control = button(null, () => togglePanel(name), "icon-button");
    const icon = clonePanelIcon(name);
    if (icon) control.append(icon);
    control.title = label;
    control.setAttribute("aria-label", label);
    control.setAttribute("aria-controls", node.id);
    if (name === "pull_requests") control.id = "activity-pull-requests";
    if (name === "debug_console") control.id = "activity-debug-console";
    return {
      name,
      label,
      node,
      control,
      scroll: node.querySelector(".file-list, #worktrees, #pull-requests-list, .debug-console-content"),
    };
  });
  const panelByName = new Map(panels.map(panel => [panel.name, panel]));

  function defaultDirection() {
    return "row";
  }

  function slotDisplayOrder(side) {
    const maxSlot = maxSlotForSide(side);
    return side === "right"
      ? Array.from({ length: maxSlot }, (_, idx) => maxSlot - idx)
      : Array.from({ length: maxSlot }, (_, idx) => idx + 1);
  }

  function horizontalColumnCount(node) {
    if (!node) return 0;
    if (node.type === "leaf") return 1;
    if (node.direction === "row") {
      return horizontalColumnCount(node.first) + horizontalColumnCount(node.second);
    }
    return Math.max(horizontalColumnCount(node.first), horizontalColumnCount(node.second));
  }

  function createLeaf(kind, panelName, slot = null, terminalPaneId = null, pinnedWidth = null) {
    return {
      type: "leaf",
      id: "leaf-" + ++nextLeafId,
      kind,
      panelName,
      slot,
      terminalPaneId,
      pinnedWidth,
    };
  }

  function getEffectivePinnedWidth(node) {
    if (!node) return null;
    if (node.type === "leaf") {
      return Number.isFinite(node.pinnedWidth) && node.pinnedWidth > 0 ? node.pinnedWidth : null;
    }
    const firstPin = getEffectivePinnedWidth(node.first);
    const secondPin = getEffectivePinnedWidth(node.second);
    if (node.direction === "column") {
      if (firstPin != null && secondPin != null) return Math.max(firstPin, secondPin);
      return firstPin ?? secondPin;
    }
    if (firstPin != null && secondPin != null) return firstPin + secondPin + SPLIT_RESIZER_PX;
    return null;
  }

  function sumPinnedColumnWidths(node) {
    if (!node) return { pinnedSum: 0, pinnedCols: 0, unpinnedCols: 0 };
    if (node.type === "leaf") {
      const pin = getEffectivePinnedWidth(node);
      return pin != null
        ? { pinnedSum: pin, pinnedCols: 1, unpinnedCols: 0 }
        : { pinnedSum: 0, pinnedCols: 0, unpinnedCols: 1 };
    }
    if (node.direction === "column") {
      const colPin = getEffectivePinnedWidth(node);
      return colPin != null
        ? { pinnedSum: colPin, pinnedCols: 1, unpinnedCols: 0 }
        : { pinnedSum: 0, pinnedCols: 0, unpinnedCols: 1 };
    }
    const a = sumPinnedColumnWidths(node.first);
    const b = sumPinnedColumnWidths(node.second);
    return {
      pinnedSum: a.pinnedSum + b.pinnedSum + (a.pinnedCols && b.pinnedCols ? SPLIT_RESIZER_PX : 0),
      pinnedCols: a.pinnedCols + b.pinnedCols,
      unpinnedCols: a.unpinnedCols + b.unpinnedCols,
    };
  }

  function setPinnedWidthOnSubtree(node, widthPx) {
    if (!node) return;
    const clamped = Math.max(MIN_HORIZONTAL_DOCK_SIZE, Math.round(widthPx));
    if (node.type === "leaf") {
      if (node.pinnedWidth != null) node.pinnedWidth = clamped;
      return;
    }
    if (node.direction === "column") {
      setPinnedWidthOnSubtree(node.first, clamped);
      setPinnedWidthOnSubtree(node.second, clamped);
    }
  }

  function leafDisplayLabel(leaf) {
    if (!leaf) return "";
    if (leaf.kind === "terminal") return "Terminal";
    if (leaf.kind === "panel") return names[leaf.panelName] ?? leaf.panelName;
    return "Empty split";
  }

  function allLeaves(node, out = []) {
    if (!node) return out;
    if (node.type === "leaf") {
      out.push(node);
    } else {
      allLeaves(node.first, out);
      allLeaves(node.second, out);
    }
    return out;
  }

  function findLeaf(node, predicate) {
    if (!node) return null;
    if (node.type === "leaf") return predicate(node) ? node : null;
    return findLeaf(node.first, predicate) ?? findLeaf(node.second, predicate);
  }

  function findLeafLocation(predicate) {
    for (const side of sides) {
      const leaf = findLeaf(dockTrees[side], predicate);
      if (leaf) return { side, leaf };
    }
    return null;
  }

  function allTerminalLeaves() {
    const out = [];
    for (const side of sides) {
      for (const leaf of allLeaves(dockTrees[side])) {
        if (leaf.kind === "terminal") out.push({ side, leaf });
      }
    }
    return out;
  }

  function isPanelOpen(name) {
    if (name === "terminal") return allTerminalLeaves().length > 0;
    return Boolean(findLeafLocation(leaf => leaf.kind === "panel" && leaf.panelName === name));
  }

  function replaceNode(root, targetId, replacement) {
    if (!root) return null;
    if (root.id === targetId) return replacement;
    if (root.type === "split") {
      const nextFirst = replaceNode(root.first, targetId, replacement);
      const nextSecond = replaceNode(root.second, targetId, replacement);
      if (nextFirst !== root.first || nextSecond !== root.second) {
        return { ...root, first: nextFirst, second: nextSecond };
      }
    }
    return root;
  }

  function removeLeafFromTree(root, leafId) {
    if (!root) return null;
    if (root.type === "leaf") return root.id === leafId ? null : root;
    const nextFirst = removeLeafFromTree(root.first, leafId);
    const nextSecond = removeLeafFromTree(root.second, leafId);
    if (!nextFirst) return nextSecond;
    if (!nextSecond) return nextFirst;
    if (nextFirst !== root.first || nextSecond !== root.second) {
      return { ...root, first: nextFirst, second: nextSecond };
    }
    return root;
  }

  function cloneTree(node) {
    if (!node) return null;
    if (node.type === "leaf") return { ...node };
    return { ...node, first: cloneTree(node.first), second: cloneTree(node.second) };
  }

  function findParentSplit(root, targetId, parent = null, positionInSplit = null) {
    if (!root) return null;
    if (root.id === targetId) return parent ? { parent, positionInSplit } : null;
    if (root.type === "split") {
      return findParentSplit(root.first, targetId, root, "first")
        ?? findParentSplit(root.second, targetId, root, "second");
    }
    return null;
  }

  function hasAnyAnchor(node, anchorSet) {
    if (!node) return false;
    if (node.type === "leaf") return anchorSet.has(node.id);
    return hasAnyAnchor(node.first, anchorSet) || hasAnyAnchor(node.second, anchorSet);
  }

  function findSubtreeForAnchors(root, anchorSet) {
    if (!root || !anchorSet.size || !hasAnyAnchor(root, anchorSet)) return null;
    if (root.type === "leaf") return root;
    const inFirst = hasAnyAnchor(root.first, anchorSet);
    const inSecond = hasAnyAnchor(root.second, anchorSet);
    if (inFirst && inSecond) return root;
    return inFirst ? findSubtreeForAnchors(root.first, anchorSet) : findSubtreeForAnchors(root.second, anchorSet);
  }

  function isPureTerminalTree(node) {
    if (!node) return false;
    if (node.type === "leaf") return node.kind === "terminal";
    return isPureTerminalTree(node.first) && isPureTerminalTree(node.second);
  }

  function collectMaximalTerminalSubtrees(side, node, parent = null, posInParent = null, out = []) {
    if (!node) return out;
    if (isPureTerminalTree(node)) {
      let attachment = null;
      if (parent && posInParent) {
        const sibling = posInParent === "first" ? parent.second : parent.first;
        const anchorIds = allLeaves(sibling).filter(leaf => leaf.kind !== "terminal").map(leaf => leaf.id);
        if (anchorIds.length) {
          attachment = {
            side,
            anchorIds,
            direction: parent.direction,
            ratio: parent.ratio,
            positionInSplit: posInParent,
          };
        }
      }
      out.push({ side, subtree: cloneTree(node), attachment });
      return out;
    }
    if (node.type === "split") {
      collectMaximalTerminalSubtrees(side, node.first, node, "first", out);
      collectMaximalTerminalSubtrees(side, node.second, node, "second", out);
    }
    return out;
  }

  function pruneMissingTerminalLeaves(node) {
    if (!node) return null;
    if (node.type === "leaf") {
      return terminal.getPaneElement(node.terminalPaneId) ? { ...node } : null;
    }
    const first = pruneMissingTerminalLeaves(node.first);
    const second = pruneMissingTerminalLeaves(node.second);
    if (!first) return second;
    if (!second) return first;
    return { ...node, first, second };
  }

  function insertNodeWithAttachment(side, nodeToInsert, attachment, fallbackSlot = null) {
    if (attachment?.anchorIds?.length) {
      const target = findSubtreeForAnchors(dockTrees[attachment.side], new Set(attachment.anchorIds));
      if (target) {
        const isFirst = attachment.positionInSplit === "first";
        dockTrees[attachment.side] = replaceNode(dockTrees[attachment.side], target.id, {
          type: "split",
          id: "split-" + ++nextSplitId,
          direction: attachment.direction,
          ratio: attachment.ratio,
          first: isFirst ? nodeToInsert : target,
          second: isFirst ? target : nodeToInsert,
        });
        return true;
      }
    }
    const root = dockTrees[side];
    if (!root) {
      dockTrees[side] = nodeToInsert;
      return true;
    }
    const existingLeaves = allLeaves(root);
    if (fallbackSlot != null) {
      const order = slotDisplayOrder(side);
      const rank = value => order.indexOf(value);
      const nextAfter = existingLeaves.find(leaf => leaf.slot != null && rank(leaf.slot) > rank(fallbackSlot));
      if (nextAfter) {
        dockTrees[side] = replaceNode(root, nextAfter.id, {
          type: "split",
          id: "split-" + ++nextSplitId,
          direction: defaultDirection(side),
          ratio: 0.5,
          first: nodeToInsert,
          second: nextAfter,
        });
        return true;
      }
    }
    const ratio = Math.min(MAX_SPLIT_RATIO, Math.max(MIN_SPLIT_RATIO, existingLeaves.length / (existingLeaves.length + 1)));
    dockTrees[side] = {
      type: "split",
      id: "split-" + ++nextSplitId,
      direction: defaultDirection(side),
      ratio,
      first: root,
      second: nodeToInsert,
    };
    return true;
  }

  function releaseSplitTerminalsOutsideTrees() {
    const mountedIds = new Set(allTerminalLeaves().map(({ leaf }) => leaf.terminalPaneId));
    for (const pane of terminal.getSnapshot()) {
      if (!pane.isPrimary && !mountedIds.has(pane.paneId)) {
        terminal.removeSplitPane(pane.paneId);
      }
    }
  }

  function buildBalancedSplitTree(leaves, direction) {
    if (!leaves.length) return null;
    if (leaves.length === 1) return leaves[0];
    const mid = Math.floor(leaves.length / 2);
    return {
      type: "split",
      id: "split-" + ++nextSplitId,
      direction,
      ratio: mid / leaves.length,
      first: buildBalancedSplitTree(leaves.slice(0, mid), direction),
      second: buildBalancedSplitTree(leaves.slice(mid), direction),
    };
  }

  function rebuildTreesFromSettings() {
    maximizedTarget = null;
    savedPanelSplits.clear();
    savedTerminalGroups = [];
    const activeBySlot = new Map();
    for (const { name } of panels) {
      if (name === "pull_requests" && !state.githubEnabled) continue;
      const cfg = settings.layout.panels[name];
      if (!cfg) continue;
      const slot = Math.min(maxSlotForSide(cfg.position), Math.max(1, cfg.slot));
      const key = cfg.position + "-" + slot;
      if (cfg.visible && !activeBySlot.has(key)) activeBySlot.set(key, name);
    }
    for (const side of sides) {
      const makePanelLeaf = (name, slot) => name === "terminal"
        ? createLeaf("terminal", "terminal", slot, terminal.primaryPaneId)
        : createLeaf("panel", name, slot, null);
      const leaves = [];
      for (const slot of slotDisplayOrder(side)) {
        const name = activeBySlot.get(side + "-" + slot);
        if (name) leaves.push(makePanelLeaf(name, slot));
      }
      dockTrees[side] = buildBalancedSplitTree(leaves, defaultDirection(side));
    }
    lastAutoCols.left = 0;
    lastAutoCols.right = 0;
    releaseSplitTerminalsOutsideTrees();
  }

  function serializeLayoutNode(node) {
    if (!node) return null;
    if (node.type === "leaf") {
      if (node.kind === "picker") return null;
      return {
        type: "leaf",
        id: node.id,
        kind: node.kind,
        panelName: node.panelName,
        slot: node.slot ?? null,
        pinnedWidth: Number.isFinite(node.pinnedWidth) && node.pinnedWidth > 0 ? Math.round(node.pinnedWidth) : null,
        ...(node.kind === "terminal" ? { tabs: terminal.serializePaneTabs(node.terminalPaneId) } : {}),
      };
    }
    const first = serializeLayoutNode(node.first);
    const second = serializeLayoutNode(node.second);
    if (!first) return second;
    if (!second) return first;
    return {
      type: "split",
      id: node.id,
      direction: node.direction === "column" ? "column" : "row",
      ratio: Math.min(MAX_SPLIT_RATIO, Math.max(MIN_SPLIT_RATIO, Number(node.ratio) || 0.5)),
      first,
      second,
    };
  }

  function saveWorkspaceLayout(immediate = false) {
    if (!layoutReady || !state.rememberLayout) return;
    const write = () => {
      saveLayoutTimer = null;
      try {
        const payload = {
          version: 1,
          viewerVisible,
          dockSizes: Object.fromEntries(sides.map(side => [side, dockSizes[side]])),
          dockTrees: Object.fromEntries(sides.map(side => [side, serializeLayoutNode(dockTrees[side])])),
          savedPanelSplits: [...savedPanelSplits.entries()],
          savedTerminalGroups: savedTerminalGroups
            .map(group => ({
              side: group.side,
              subtree: serializeLayoutNode(group.subtree),
              attachment: group.attachment ?? null,
            }))
            .filter(group => group.subtree),
        };
        localStorage.setItem(WORKSPACE_LAYOUT_KEY, JSON.stringify(payload));
      } catch {
        // Ignore storage quota or restricted storage errors.
      }
    };
    if (saveLayoutTimer) clearTimeout(saveLayoutTimer);
    if (immediate) write();
    else saveLayoutTimer = setTimeout(write, 120);
  }

  function clearSavedWorkspaceLayout() {
    if (saveLayoutTimer) {
      clearTimeout(saveLayoutTimer);
      saveLayoutTimer = null;
    }
    try {
      localStorage.removeItem(WORKSPACE_LAYOUT_KEY);
    } catch {
      // Ignore storage errors.
    }
  }

  function restoreWorkspaceLayout() {
    let raw;
    try {
      raw = localStorage.getItem(WORKSPACE_LAYOUT_KEY);
    } catch {
      return false;
    }
    if (!raw) return false;
    let parsed;
    try {
      parsed = JSON.parse(raw);
    } catch {
      return false;
    }
    if (!parsed || parsed.version !== 1 || typeof parsed.dockTrees !== "object") return false;

    let assignedPrimary = false;
    const seenPanels = new Set();
    const trackId = (id, prefix) => {
      const m = new RegExp(`^${prefix}-(\\d+)$`).exec(String(id ?? ""));
      if (!m) return;
      const num = Number(m[1]);
      if (prefix === "leaf" && num > nextLeafId) nextLeafId = num;
      if (prefix === "split" && num > nextSplitId) nextSplitId = num;
    };

    const hydrateNode = node => {
      if (!node || typeof node !== "object") return null;
      if (node.type === "leaf") {
        const id = typeof node.id === "string" && node.id ? node.id : ("leaf-" + ++nextLeafId);
        trackId(id, "leaf");
        const pinnedWidth = Number.isFinite(node.pinnedWidth) && node.pinnedWidth >= MIN_HORIZONTAL_DOCK_SIZE
          ? Math.min(MAX_DOCK_SIZE, Math.round(node.pinnedWidth))
          : null;
        if (node.kind === "terminal") {
          const paneId = assignedPrimary ? terminal.createSplitPane() : terminal.primaryPaneId;
          assignedPrimary = true;
          if (Array.isArray(node.tabs) && node.tabs.length) {
            terminal.queueRestorePaneTabs(paneId, node.tabs);
          }
          return {
            type: "leaf",
            id,
            kind: "terminal",
            panelName: "terminal",
            slot: node.slot ?? null,
            terminalPaneId: paneId,
            pinnedWidth,
          };
        }
        if (node.kind === "panel" && panelByName.has(node.panelName) && !seenPanels.has(node.panelName)) {
          if (node.panelName === "pull_requests" && !state.githubEnabled) return null;
          seenPanels.add(node.panelName);
          return {
            type: "leaf",
            id,
            kind: "panel",
            panelName: node.panelName,
            slot: node.slot ?? null,
            terminalPaneId: null,
            pinnedWidth,
          };
        }
        return null;
      }
      if (node.type === "split") {
        const id = typeof node.id === "string" && node.id ? node.id : ("split-" + ++nextSplitId);
        trackId(id, "split");
        const first = hydrateNode(node.first);
        const second = hydrateNode(node.second);
        if (!first) return second;
        if (!second) return first;
        const ratio = Number.isFinite(node.ratio)
          ? Math.min(MAX_SPLIT_RATIO, Math.max(MIN_SPLIT_RATIO, node.ratio))
          : 0.5;
        return {
          type: "split",
          id,
          direction: node.direction === "column" ? "column" : "row",
          ratio,
          first,
          second,
        };
      }
      return null;
    };

    maximizedTarget = null;
    savedPanelSplits.clear();
    savedTerminalGroups = [];
    for (const side of sides) {
      dockTrees[side] = hydrateNode(parsed.dockTrees[side]);
    }
    if (typeof parsed.viewerVisible === "boolean") viewerVisible = parsed.viewerVisible;
    if (Array.isArray(parsed.savedPanelSplits)) {
      for (const entry of parsed.savedPanelSplits) {
        if (!Array.isArray(entry) || entry.length !== 2) continue;
        const [name, data] = entry;
        if (!panelByName.has(name) || !data || typeof data !== "object" || !sides.includes(data.side)) continue;
        trackId(data.leafId, "leaf");
        savedPanelSplits.set(name, data);
      }
    }
    if (Array.isArray(parsed.savedTerminalGroups)) {
      for (const group of parsed.savedTerminalGroups) {
        if (!group || !sides.includes(group.side)) continue;
        const subtree = hydrateNode(group.subtree);
        if (subtree) savedTerminalGroups.push({ side: group.side, subtree, attachment: group.attachment ?? null });
      }
    }
    for (const side of sides) {
      const savedSize = parsed.dockSizes?.[side];
      setDockSize(side, Number.isFinite(savedSize) ? savedSize : settings.layout.docks[side].size);
    }
    lastAutoCols.left = horizontalColumnCount(dockTrees.left);
    lastAutoCols.right = horizontalColumnCount(dockTrees.right);
    releaseSplitTerminalsOutsideTrees();
    return true;
  }

  function applySettings(value, githubEnabled = value.github.enabled, options = {}) {
    const { useSavedLayout = false } = options;
    const wasEnabled = state.githubEnabled;
    const wasOpen = isPanelOpen("pull_requests");
    settings = value;
    syncShortcuts(value);
    state.githubEnabled = githubEnabled;
    state.githubPollInterval = value.github.poll_interval_minutes ?? DEFAULT_CI_POLL_MINUTES;
    state.githubProjectPollIntervals = value.github.project_poll_intervals ?? {};
    state.lspEnabled = value.lsp?.enabled ?? true;
    state.editHistoryEnabled = value.edit_history?.enabled ?? true;
    state.rememberLayout = value.layout?.remember_layout ?? true;
    state.autoResumeAi = value.terminal?.auto_resume_ai ?? false;
    viewerVisible = value.layout.viewer_visible ?? true;
    const bar = settings.layout.project_bar;
    workspace.dataset.projectBar = bar.position;
    workspace.style.setProperty("--project-bar-size", bar.size + "px");
    $("project-bar").hidden = bar.position === "hidden";
    const restored = useSavedLayout && state.rememberLayout && restoreWorkspaceLayout();
    if (!restored) {
      rebuildTreesFromSettings();
      for (const side of sides) setDockSize(side, settings.layout.docks[side].size);
    }
    renderLayout();
    if (restored) {
      for (const { leaf } of allTerminalLeaves()) terminal.notifyPaneShown(leaf.terminalPaneId, false);
    }
    if (state.githubEnabled) rescheduleAllPullRequests();
    else stopAllPullRequestPolling();
    renderPullRequests();
    if (wasEnabled !== state.githubEnabled) {
      renderWorktrees();
      if (state.githubEnabled) refreshAllPullRequests();
      else ++state.worktreeNavigation;
    } else if (!wasOpen && isPanelOpen("pull_requests")) {
      void refreshPullRequests();
    }
  }

  function isLeafMaximized(side, leafId) {
    return maximizedTarget?.type === "leaf"
      && maximizedTarget.side === side
      && maximizedTarget.leafId === leafId;
  }

  function clearMaximize() {
    if (!maximizedTarget) return;
    maximizedTarget = null;
    renderLayout();
  }

  function toggleMaximizeLeaf(side, leafId) {
    if (isLeafMaximized(side, leafId)) maximizedTarget = null;
    else maximizedTarget = { type: "leaf", side, leafId };
    renderLayout();
  }

  function toggleMaximizeViewer() {
    if (!viewerVisible) viewerVisible = true;
    if (maximizedTarget?.type === "viewer") maximizedTarget = null;
    else maximizedTarget = { type: "viewer" };
    renderLayout();
  }

  function showViewer() {
    const needsRender = !viewerVisible || (maximizedTarget && maximizedTarget.type !== "viewer");
    viewerVisible = true;
    if (maximizedTarget && maximizedTarget.type !== "viewer") maximizedTarget = null;
    if (needsRender) renderLayout();
  }

  function hideViewer() {
    if (!viewerVisible) return;
    viewerVisible = false;
    if (maximizedTarget?.type === "viewer") maximizedTarget = null;
    renderLayout();
  }

  function toggleViewer() {
    if (viewerVisible) {
      if (maximizedTarget && maximizedTarget.type !== "viewer") {
        maximizedTarget = null;
        renderLayout();
        return;
      }
      hideViewer();
    } else {
      showViewer();
    }
  }

  function togglePinLeafWidth(side, leafId) {
    const leaf = findLeaf(dockTrees[side], item => item.id === leafId);
    if (!leaf) return;
    if (leaf.pinnedWidth != null) {
      leaf.pinnedWidth = null;
    } else {
      const host = dockFrame.querySelector(`.dock-leaf[data-leaf-id="${leafId}"]`);
      const measured = host ? Math.round(host.getBoundingClientRect().width) : 300;
      leaf.pinnedWidth = Math.max(MIN_HORIZONTAL_DOCK_SIZE, measured || 300);
    }
    renderLayout();
    saveWorkspaceLayout(true);
  }

  function swapLeaves(sideA, leafIdA, sideB, leafIdB) {
    if (sideA === sideB && leafIdA === leafIdB) return;
    const leafA = findLeaf(dockTrees[sideA], item => item.id === leafIdA);
    const leafB = findLeaf(dockTrees[sideB], item => item.id === leafIdB);
    if (!leafA || !leafB) return;
    const nextA = { ...leafB, id: leafA.id, slot: leafA.slot };
    const nextB = { ...leafA, id: leafB.id, slot: leafB.slot };
    if (sideA === sideB) {
      const placeholder = { type: "leaf", id: "__swap_tmp__" };
      let tree = replaceNode(dockTrees[sideA], leafIdA, placeholder);
      tree = replaceNode(tree, leafIdB, nextB);
      dockTrees[sideA] = replaceNode(tree, "__swap_tmp__", nextA);
    } else {
      dockTrees[sideA] = replaceNode(dockTrees[sideA], leafIdA, nextA);
      dockTrees[sideB] = replaceNode(dockTrees[sideB], leafIdB, nextB);
    }
  }

  function executeLeafDrop(sourceSide, sourceLeafId, dropTarget) {
    if (!dropTarget) return;
    if (maximizedTarget) maximizedTarget = null;
    if (dropTarget.zone === "swap") {
      swapLeaves(sourceSide, sourceLeafId, dropTarget.side, dropTarget.leafId);
      renderLayout();
      saveWorkspaceLayout(true);
      return;
    }
    const sourceLeaf = findLeaf(dockTrees[sourceSide], item => item.id === sourceLeafId);
    if (!sourceLeaf) return;
    if (dropTarget.zone === "dock") {
      if (dropTarget.side === sourceSide && allLeaves(dockTrees[sourceSide]).length === 1) {
        renderPanelManager();
        return;
      }
      const moved = { ...sourceLeaf, slot: null };
      dockTrees[sourceSide] = removeLeafFromTree(dockTrees[sourceSide], sourceLeafId);
      insertNodeWithAttachment(dropTarget.side, moved, null, null);
      renderLayout();
      saveWorkspaceLayout(true);
      return;
    }
    if (dropTarget.leafId === sourceLeafId) {
      renderPanelManager();
      return;
    }
    const moved = { ...sourceLeaf, slot: null };
    dockTrees[sourceSide] = removeLeafFromTree(dockTrees[sourceSide], sourceLeafId);
    const targetLeaf = findLeaf(dockTrees[dropTarget.side], item => item.id === dropTarget.leafId);
    if (!targetLeaf) {
      insertNodeWithAttachment(dropTarget.side, moved, null, null);
    } else {
      const direction = (dropTarget.zone === "top" || dropTarget.zone === "bottom") ? "column" : "row";
      const isFirst = dropTarget.zone === "top" || dropTarget.zone === "left";
      dockTrees[dropTarget.side] = replaceNode(dockTrees[dropTarget.side], targetLeaf.id, {
        type: "split",
        id: "split-" + ++nextSplitId,
        direction,
        ratio: 0.5,
        first: isFirst ? moved : targetLeaf,
        second: isFirst ? targetLeaf : moved,
      });
    }
    renderLayout();
    saveWorkspaceLayout(true);
  }

  function attachPanelDragSource(handleEl, side, leaf, { ignoreSelector = null, sourceHighlightEl = null } = {}) {
    if (!handleEl) return;
    handleEl.dataset.dragBoundLeaf = leaf.id;
    let pending = null;
    let suppressClick = false;

    handleEl.addEventListener("pointerdown", event => {
      if (event.button !== 0 || activePanelDrag) return;
      if (ignoreSelector && event.target.closest(ignoreSelector)) return;
      pending = {
        pointerId: event.pointerId,
        startX: event.clientX,
        startY: event.clientY,
        active: false,
      };
    });

    const onPointerMove = event => {
      if (!pending || event.pointerId !== pending.pointerId) return;
      if (!pending.active) {
        if (Math.hypot(event.clientX - pending.startX, event.clientY - pending.startY) < 6) return;
        pending.active = true;
        beginActivePanelDrag(side, leaf, event, sourceHighlightEl ?? handleEl);
      }
      updateActivePanelDrag(event.clientX, event.clientY);
    };

    const onPointerEnd = event => {
      if (!pending || event.pointerId !== pending.pointerId) return;
      const wasActive = pending.active;
      pending = null;
      if (wasActive) {
        finishActivePanelDrag(event.type === "pointerup");
        suppressClick = true;
        setTimeout(() => { suppressClick = false; }, 0);
      }
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerEnd);
    window.addEventListener("pointercancel", onPointerEnd);
    handleEl.addEventListener("click", event => {
      if (!suppressClick) return;
      suppressClick = false;
      event.preventDefault();
      event.stopPropagation();
    }, { capture: true });

    // Clean up window listeners automatically when handle is removed or replaced.
    if (!handleEl._dragCleanup) {
      handleEl._dragCleanup = () => {
        window.removeEventListener("pointermove", onPointerMove);
        window.removeEventListener("pointerup", onPointerEnd);
        window.removeEventListener("pointercancel", onPointerEnd);
      };
    }
  }

  const headerDragCleanups = new Set();
  const pmDragCleanups = new Set();

  function trackDragHandle(handleEl, side, leaf, opts, bucket = headerDragCleanups) {
    if (handleEl._dragCleanup) {
      handleEl._dragCleanup();
      headerDragCleanups.delete(handleEl._dragCleanup);
      pmDragCleanups.delete(handleEl._dragCleanup);
      handleEl._dragCleanup = null;
    }
    attachPanelDragSource(handleEl, side, leaf, opts);
    if (handleEl._dragCleanup) bucket.add(handleEl._dragCleanup);
  }

  function clearTrackedDragHandles(bucket = headerDragCleanups) {
    for (const cleanup of bucket) cleanup();
    bucket.clear();
  }

  function clearDropVisuals() {
    if (activePanelDrag?.indicator) activePanelDrag.indicator.hidden = true;
    for (const el of document.querySelectorAll(".is-drop-before, .is-drop-after, .is-drop-swap, .is-drop-target")) {
      el.classList.remove("is-drop-before", "is-drop-after", "is-drop-swap", "is-drop-target");
    }
  }

  function beginActivePanelDrag(side, leaf, event, sourceEl) {
    const ghost = element("div", leafDisplayLabel(leaf), "panel-drag-ghost");
    ghost.style.left = event.clientX + "px";
    ghost.style.top = event.clientY + "px";
    const indicator = element("div", null, "panel-drop-indicator");
    indicator.hidden = true;
    document.body.append(ghost, indicator);
    document.body.classList.add("is-dragging-panel");
    sourceEl?.classList.add("is-drag-source");
    const leafHost = dockFrame.querySelector(`.dock-leaf[data-leaf-id="${leaf.id}"]`);
    leafHost?.classList.add("is-drag-source");
    activePanelDrag = {
      sourceSide: side,
      sourceLeafId: leaf.id,
      ghost,
      indicator,
      sourceEl,
      leafHost,
      target: null,
    };
    renderPanelManager();
  }

  function updateActivePanelDrag(clientX, clientY) {
    if (!activePanelDrag) return;
    activePanelDrag.ghost.style.left = clientX + "px";
    activePanelDrag.ghost.style.top = clientY + "px";
    clearDropVisuals();
    activePanelDrag.target = null;

    const hits = document.elementsFromPoint(clientX, clientY);
    for (const el of hits) {
      if (el === activePanelDrag.ghost || el === activePanelDrag.indicator) continue;

      const pmItem = el.closest?.("[data-pm-drop-leaf]");
      if (pmItem) {
        const targetLeafId = pmItem.dataset.pmDropLeaf;
        const targetSide = pmItem.dataset.pmDropSide;
        if (targetLeafId === activePanelDrag.sourceLeafId) return;
        const rect = pmItem.getBoundingClientRect();
        const ry = rect.height > 0 ? (clientY - rect.top) / rect.height : 0.5;
        let zone = "swap";
        if (ry < 0.28) zone = "top";
        else if (ry > 0.72) zone = "bottom";
        pmItem.classList.add(zone === "top" ? "is-drop-before" : zone === "bottom" ? "is-drop-after" : "is-drop-swap");
        activePanelDrag.target = { side: targetSide, leafId: targetLeafId, zone };
        return;
      }

      const pmGroup = el.closest?.(".pm-group[data-pm-drop-side]");
      if (pmGroup) {
        const targetSide = pmGroup.dataset.pmDropSide;
        pmGroup.classList.add("is-drop-target");
        activePanelDrag.target = { side: targetSide, leafId: null, zone: "dock" };
        return;
      }

      const activityBar = el.closest?.(".activity-bar[id^='activity-']");
      if (activityBar) {
        const barSide = activityBar.id.replace("activity-", "");
        if (sides.includes(barSide)) {
          const rect = activityBar.getBoundingClientRect();
          Object.assign(activePanelDrag.indicator.style, {
            left: rect.left + "px",
            top: rect.top + "px",
            width: rect.width + "px",
            height: rect.height + "px",
          });
          activePanelDrag.indicator.hidden = false;
          activePanelDrag.target = { side: barSide, leafId: null, zone: "dock" };
          return;
        }
      }

      const leafHost = el.closest?.(".dock-leaf[data-leaf-id]");
      if (leafHost) {
        const targetLeafId = leafHost.dataset.leafId;
        const targetSide = leafHost.dataset.side;
        if (targetLeafId === activePanelDrag.sourceLeafId) return;
        const rect = leafHost.getBoundingClientRect();
        const rx = rect.width > 0 ? (clientX - rect.left) / rect.width : 0.5;
        const ry = rect.height > 0 ? (clientY - rect.top) / rect.height : 0.5;
        let zone = "swap";
        let box = { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
        if (ry < 0.25) {
          zone = "top";
          box = { left: rect.left, top: rect.top, width: rect.width, height: rect.height * 0.5 };
        } else if (ry > 0.75) {
          zone = "bottom";
          box = { left: rect.left, top: rect.top + rect.height * 0.5, width: rect.width, height: rect.height * 0.5 };
        } else if (rx < 0.25) {
          zone = "left";
          box = { left: rect.left, top: rect.top, width: rect.width * 0.5, height: rect.height };
        } else if (rx > 0.75) {
          zone = "right";
          box = { left: rect.left + rect.width * 0.5, top: rect.top, width: rect.width * 0.5, height: rect.height };
        }
        Object.assign(activePanelDrag.indicator.style, {
          left: box.left + "px",
          top: box.top + "px",
          width: box.width + "px",
          height: box.height + "px",
        });
        activePanelDrag.indicator.hidden = false;
        activePanelDrag.target = { side: targetSide, leafId: targetLeafId, zone };
        return;
      }
    }
  }

  function finishActivePanelDrag(commit) {
    if (!activePanelDrag) return;
    const { sourceSide, sourceLeafId, ghost, indicator, sourceEl, leafHost, target } = activePanelDrag;
    clearDropVisuals();
    ghost.remove();
    indicator.remove();
    sourceEl?.classList.remove("is-drag-source");
    leafHost?.classList.remove("is-drag-source");
    document.body.classList.remove("is-dragging-panel");
    activePanelDrag = null;
    if (commit && target) executeLeafDrop(sourceSide, sourceLeafId, target);
    else renderPanelManager();
  }

  function mountWindowControls(header, side, leaf) {
    if (!header) return;
    header.querySelector(":scope > .panel-window-controls")?.remove();
    header.querySelector(":scope > .pane-drag-handle")?.remove();
    if (leaf.kind === "terminal") {
      const grip = element("span", null, "pane-drag-handle");
      grip.append(cloneControlIcon("grip"));
      grip.title = "Drag to move or swap terminal pane";
      grip.setAttribute("aria-hidden", "true");
      header.prepend(grip);
    }
    const controls = element("div", null, "panel-window-controls");
    const maximized = isLeafMaximized(side, leaf.id);
    const pinned = leaf.pinnedWidth != null;

    const pinBtn = button(null, () => togglePinLeafWidth(side, leaf.id), "icon-button pane-control-btn");
    pinBtn.append(cloneControlIcon("pin"));
    pinBtn.title = pinned ? `Unpin width (${leaf.pinnedWidth}px)` : "Pin panel width";
    pinBtn.setAttribute("aria-label", pinBtn.title);
    pinBtn.setAttribute("aria-pressed", String(pinned));

    const splitH = button(null, () => splitLeaf(side, leaf.id, "row"), "icon-button pane-control-btn");
    splitH.append(cloneControlIcon("split-h"));
    splitH.title = "Split side by side";
    splitH.setAttribute("aria-label", "Split side by side");

    const splitV = button(null, () => splitLeaf(side, leaf.id, "column"), "icon-button pane-control-btn");
    splitV.append(cloneControlIcon("split-v"));
    splitV.title = "Split top and bottom";
    splitV.setAttribute("aria-label", "Split top and bottom");

    const maxBtn = button(null, () => toggleMaximizeLeaf(side, leaf.id), "icon-button pane-control-btn");
    maxBtn.append(cloneControlIcon(maximized ? "restore" : "maximize"));
    maxBtn.title = maximized ? "Restore panel" : "Maximize panel";
    maxBtn.setAttribute("aria-label", maxBtn.title);
    maxBtn.setAttribute("aria-pressed", String(maximized));

    const closeBtn = button(null, () => closeLeaf(side, leaf.id), "icon-button pane-control-btn");
    closeBtn.append(cloneControlIcon("close"));
    closeBtn.title = "Close panel";
    closeBtn.setAttribute("aria-label", "Close panel");

    controls.append(pinBtn, splitH, splitV, maxBtn, closeBtn);
    header.append(controls);
    trackDragHandle(header, side, leaf, {
      ignoreSelector: "button, input, select, label, .terminal-tab, .panel-window-controls",
    });
  }

  function buildPickerElement(side, leaf) {
    const picker = element("section", null, "panel panel-picker");
    picker.setAttribute("aria-label", "Select panel for split");
    const header = element("header", null, "section-bar");
    header.append(element("h2", "Select panel"));
    const closeBtn = button(null, () => closeLeaf(side, leaf.id), "icon-button pane-control-btn");
    closeBtn.append(cloneControlIcon("close"));
    closeBtn.title = "Close split";
    closeBtn.setAttribute("aria-label", "Close split");
    const controls = element("div", null, "panel-window-controls");
    controls.append(closeBtn);
    header.append(controls);

    const list = element("div", null, "panel-picker-list");
    const closedPanels = [];
    const openPanels = [];
    for (const panel of panels) {
      if (panel.name === "pull_requests" && !state.githubEnabled) continue;
      if (panel.name === "terminal") continue;
      if (isPanelOpen(panel.name)) openPanels.push(panel);
      else closedPanels.push(panel);
    }

    const terminalSection = element("div", null, "panel-picker-section");
    terminalSection.append(element("div", "Terminal", "panel-picker-heading"));
    const terminalGrid = element("div", null, "panel-picker-grid");
    const termBtn = button(null, () => assignPickerLeaf(side, leaf.id, "terminal"), "panel-picker-item");
    const termIcon = clonePanelIcon("terminal");
    if (termIcon) termBtn.append(termIcon);
    termBtn.append(element("span", isPanelOpen("terminal") ? "New Split Terminal" : "Terminal"));
    terminalGrid.append(termBtn);
    terminalSection.append(terminalGrid);
    list.append(terminalSection);

    if (closedPanels.length) {
      const section = element("div", null, "panel-picker-section");
      section.append(element("div", "Open panel", "panel-picker-heading"));
      const grid = element("div", null, "panel-picker-grid");
      for (const panel of closedPanels) {
        const item = button(null, () => assignPickerLeaf(side, leaf.id, panel.name), "panel-picker-item");
        const icon = clonePanelIcon(panel.name);
        if (icon) item.append(icon);
        item.append(element("span", panel.label));
        grid.append(item);
      }
      section.append(grid);
      list.append(section);
    }

    if (openPanels.length) {
      const section = element("div", null, "panel-picker-section");
      section.append(element("div", "Move open panel here", "panel-picker-heading"));
      const grid = element("div", null, "panel-picker-grid");
      for (const panel of openPanels) {
        const item = button(null, () => assignPickerLeaf(side, leaf.id, panel.name), "panel-picker-item");
        const icon = clonePanelIcon(panel.name);
        if (icon) item.append(icon);
        item.append(element("span", panel.label));
        grid.append(item);
      }
      section.append(grid);
      list.append(section);
    }

    picker.append(header, list);
    return picker;
  }

  function renderSplitNode(side, node) {
    if (node.type === "leaf") {
      const leafHost = element("div", null, "dock-leaf");
      if (isLeafMaximized(side, node.id)) return leafHost;
      leafHost.dataset.leafId = node.id;
      leafHost.dataset.side = side;
      mountLeafContent(leafHost, side, node);
      return leafHost;
    }

    const container = element("div", null, "split-container");
    container.dataset.direction = node.direction;
    const isRow = node.direction === "row";
    const firstPin = isRow ? getEffectivePinnedWidth(node.first) : null;
    const secondPin = isRow ? getEffectivePinnedWidth(node.second) : null;

    const firstWrap = element("div", null, "split-child");
    const secondWrap = element("div", null, "split-child");

    const syncSplitFlex = () => {
      const fPin = isRow ? getEffectivePinnedWidth(node.first) : null;
      const sPin = isRow ? getEffectivePinnedWidth(node.second) : null;
      if (fPin != null && sPin == null) {
        firstWrap.style.flex = `0 0 ${fPin}px`;
        secondWrap.style.flex = "1 1 0";
      } else if (sPin != null && fPin == null) {
        firstWrap.style.flex = "1 1 0";
        secondWrap.style.flex = `0 0 ${sPin}px`;
      } else if (fPin != null && sPin != null) {
        firstWrap.style.flex = `0 0 ${fPin}px`;
        secondWrap.style.flex = `0 0 ${sPin}px`;
      } else {
        firstWrap.style.flex = `${node.ratio} 1 0`;
        secondWrap.style.flex = `${1 - node.ratio} 1 0`;
      }
    };
    syncSplitFlex();
    firstWrap.append(renderSplitNode(side, node.first));

    const resizer = element("div", null, "split-resizer");
    resizer.setAttribute("role", "separator");
    resizer.setAttribute("aria-orientation", isRow ? "vertical" : "horizontal");
    resizer.setAttribute("aria-label", isRow ? "Resize horizontal split" : "Resize vertical split");
    resizer.setAttribute("aria-valuemin", String(Math.round(MIN_SPLIT_RATIO * 100)));
    resizer.setAttribute("aria-valuemax", String(Math.round(MAX_SPLIT_RATIO * 100)));
    resizer.setAttribute("aria-valuenow", String(Math.round(node.ratio * 100)));
    resizer.tabIndex = 0;

    secondWrap.append(renderSplitNode(side, node.second));

    const applyRatio = requested => {
      const ratio = Math.min(MAX_SPLIT_RATIO, Math.max(MIN_SPLIT_RATIO, requested));
      node.ratio = ratio;
      syncSplitFlex();
      resizer.setAttribute("aria-valuenow", String(Math.round(ratio * 100)));
    };

    let drag = null;
    resizer.addEventListener("pointerdown", event => {
      if (event.button !== 0) return;
      const rect = container.getBoundingClientRect();
      const total = isRow ? rect.width : rect.height;
      if (total <= 0) return;
      drag = {
        id: event.pointerId,
        start: isRow ? event.clientX : event.clientY,
        startRatio: node.ratio,
        startFirstPx: firstWrap.getBoundingClientRect().width,
        startSecondPx: secondWrap.getBoundingClientRect().width,
        total,
      };
      resizer.setPointerCapture(drag.id);
    });
    resizer.addEventListener("pointermove", event => {
      if (!drag || drag.id !== event.pointerId) return;
      const delta = (isRow ? event.clientX : event.clientY) - drag.start;
      if (isRow && (firstPin != null || secondPin != null)) {
        const maxPx = Math.max(MIN_HORIZONTAL_DOCK_SIZE, drag.total - MIN_HORIZONTAL_DOCK_SIZE - SPLIT_RESIZER_PX);
        if (firstPin != null) {
          setPinnedWidthOnSubtree(node.first, Math.min(maxPx, Math.max(MIN_HORIZONTAL_DOCK_SIZE, drag.startFirstPx + delta)));
        } else {
          setPinnedWidthOnSubtree(node.second, Math.min(maxPx, Math.max(MIN_HORIZONTAL_DOCK_SIZE, drag.startSecondPx - delta)));
        }
        syncSplitFlex();
        return;
      }
      applyRatio(drag.startRatio + delta / drag.total);
    });
    resizer.addEventListener("lostpointercapture", () => {
      if (!drag) return;
      drag = null;
      saveWorkspaceLayout(true);
      requestAnimationFrame(() => terminal.refreshVisiblePanes());
    });
    resizer.addEventListener("keydown", event => {
      const forward = isRow ? "ArrowRight" : "ArrowDown";
      const backward = isRow ? "ArrowLeft" : "ArrowUp";
      if (event.key !== forward && event.key !== backward) return;
      event.preventDefault();
      if (isRow && (firstPin != null || secondPin != null)) {
        const step = event.key === forward ? 16 : -16;
        if (firstPin != null) setPinnedWidthOnSubtree(node.first, getEffectivePinnedWidth(node.first) + step);
        else setPinnedWidthOnSubtree(node.second, getEffectivePinnedWidth(node.second) - step);
        syncSplitFlex();
      } else {
        applyRatio(node.ratio + (event.key === forward ? SPLIT_KEY_STEP : -SPLIT_KEY_STEP));
      }
      saveWorkspaceLayout();
      requestAnimationFrame(() => terminal.refreshVisiblePanes());
    });

    container.append(firstWrap, resizer, secondWrap);
    return container;
  }

  function mountLeafContent(host, side, leaf) {
    if (leaf.kind === "panel") {
      const panel = panelByName.get(leaf.panelName);
      if (!panel) return;
      panel.node.hidden = false;
      host.append(panel.node);
      const header = panel.node.querySelector(":scope > header.section-bar");
      mountWindowControls(header, side, leaf);
    } else if (leaf.kind === "terminal") {
      const paneEl = terminal.getPaneElement(leaf.terminalPaneId);
      if (!paneEl) return;
      paneEl.hidden = false;
      host.append(paneEl);
      mountWindowControls(terminal.getPaneBar(leaf.terminalPaneId), side, leaf);
    } else if (leaf.kind === "picker") {
      host.append(buildPickerElement(side, leaf));
    }
  }

  function renderActivityBars() {
    for (const side of sides) {
      const bar = $("activity-" + side);
      const maxSlot = maxSlotForSide(side);
      const bySlot = new Map();
      for (const panel of panels) {
        const cfg = settings.layout.panels[panel.name];
        panel.control.hidden = panel.name === "pull_requests" && !state.githubEnabled;
        if (panel.control.hidden || cfg.position !== side) continue;
        const slot = Math.min(maxSlot, Math.max(1, cfg.slot));
        const open = isPanelOpen(panel.name);
        panel.control.setAttribute("aria-pressed", String(open));
        if (!(panel.name === "pull_requests" && panel.control.classList.contains("pr-unavailable"))) {
          panel.control.title = `${panel.label} (${sideLabels[side]} · ${slot})`;
        }
        if (!bySlot.has(slot)) bySlot.set(slot, []);
        bySlot.get(slot).push(panel.control);
      }
      const slotOrder = slotDisplayOrder(side);
      const items = [];
      for (const slot of slotOrder) {
        const group = bySlot.get(slot);
        if (!group?.length) continue;
        if (items.length) items.push(element("span", null, "activity-slot-divider"));
        // Bottom-right: keep primary Right slot 1 button at the far right edge.
        if (side === "right" && slot === 1) items.push(...group.slice().reverse());
        else items.push(...group);
      }
      bar.replaceChildren(...items);
      bar.hidden = items.length === 0;
    }
    if (viewerToggleBtn) {
      viewerToggleBtn.setAttribute("aria-pressed", String(viewerVisible));
      viewerToggleBtn.title = viewerVisible ? "Viewer (click to hide)" : "Viewer (click to show)";
    }
  }

  function renderLayout() {
    clearTrackedDragHandles(headerDragCleanups);
    // Save scroll positions before remounting nodes.
    for (const panel of panels) {
      if (panel.name === "project_tree") saveProjectTreeScroll();
      else if (!panel.node.hidden && panel.scroll) panel.scrollTop = panel.scroll.scrollTop;
    }

    // Validate maximizedTarget still exists.
    if (maximizedTarget?.type === "leaf") {
      const found = findLeaf(dockTrees[maximizedTarget.side], leaf => leaf.id === maximizedTarget.leafId);
      if (!found) maximizedTarget = null;
    }

    // Detach singleton panels and terminal panes to staging before rebuilding trees.
    for (const panel of panels) {
      if (panel.name === "terminal") continue;
      panel.node.hidden = true;
      if (panel.node.parentElement !== workspace) workspace.append(panel.node);
    }
    for (const pane of terminal.getSnapshot()) {
      const paneEl = terminal.getPaneElement(pane.paneId);
      if (!paneEl) continue;
      paneEl.hidden = true;
      if (paneEl.parentElement !== workspace) workspace.append(paneEl);
    }

    for (const side of sides) {
      const treeHost = $("dock-tree-" + side);
      const root = dockTrees[side];
      if (root) {
        treeHost.replaceChildren(renderSplitNode(side, root));
        $("dock-" + side).hidden = false;
      } else {
        treeHost.replaceChildren();
        $("dock-" + side).hidden = true;
      }
    }

    // Handle viewer visibility, maximized host, and viewer maximize state.
    if (!viewerVisible && maximizedTarget?.type === "viewer") maximizedTarget = null;
    if (viewerPane) viewerPane.hidden = !viewerVisible;
    dockFrame.classList.toggle("viewer-hidden", !viewerVisible);
    dockFrame.classList.toggle("viewer-maximized", viewerVisible && maximizedTarget?.type === "viewer");
    if (viewerMaximizeBtn) {
      const viewerMax = maximizedTarget?.type === "viewer";
      viewerMaximizeBtn.setAttribute("aria-pressed", String(viewerMax));
      viewerMaximizeBtn.title = viewerMax ? "Restore viewer" : "Maximize viewer";
      viewerMaximizeBtn.setAttribute("aria-label", viewerMaximizeBtn.title);
      viewerMaximizeBtn.replaceChildren(cloneControlIcon(viewerMax ? "restore" : "maximize"));
    }

    if (maximizedTarget?.type === "leaf") {
      const leaf = findLeaf(dockTrees[maximizedTarget.side], item => item.id === maximizedTarget.leafId);
      maximizedHost.replaceChildren();
      if (leaf) {
        const wrap = element("div", null, "dock-leaf");
        wrap.dataset.leafId = leaf.id;
        wrap.dataset.side = maximizedTarget.side;
        mountLeafContent(wrap, maximizedTarget.side, leaf);
        maximizedHost.append(wrap);
        maximizedHost.hidden = false;
      } else {
        maximizedHost.hidden = true;
      }
    } else {
      maximizedHost.replaceChildren();
      maximizedHost.hidden = true;
    }

    for (const side of ["left", "right"]) {
      const root = dockTrees[side];
      const cols = horizontalColumnCount(root);
      const totalPinned = getEffectivePinnedWidth(root);
      if (totalPinned != null) {
        lastAutoCols[side] = cols;
        setDockSize(side, totalPinned + DOCK_RESIZE_PADDING_PX);
      } else if (cols !== lastAutoCols[side]) {
        lastAutoCols[side] = cols;
        if (cols > 0) {
          const base = settings.layout.docks[side].size;
          const { pinnedSum, pinnedCols, unpinnedCols } = sumPinnedColumnWidths(root);
          const perCol = Math.min(base, 260);
          const frameWidth = dockFrame.clientWidth || window.innerWidth || 1280;
          const cap = viewerVisible
            ? Math.max(base, Math.round(frameWidth * 0.72))
            : Math.max(base, frameWidth - DOCK_DRAG_MARGIN_PX);
          if (pinnedCols > 0) {
            const dividerCount = Math.max(0, cols - 1);
            const targetWidth = pinnedSum + unpinnedCols * perCol + dividerCount * SPLIT_RESIZER_PX + DOCK_RESIZE_PADDING_PX;
            setDockSize(side, Math.min(Math.max(targetWidth, pinnedSum + MIN_HORIZONTAL_DOCK_SIZE), cap));
          } else if (cols === 1) {
            setDockSize(side, base);
          } else {
            setDockSize(side, Math.min(cols * perCol, cap));
          }
        }
      }
    }

    renderActivityBars();

    // Restore scroll positions for visible panels.
    for (const { name, node, scroll, scrollTop } of panels) {
      const top = name === "project_tree" ? state.displayedProjectTree?.view.scrollTop : scrollTop;
      if (!node.hidden && scroll && top !== undefined) scroll.scrollTop = top;
    }

    renderPanelManager();
    saveWorkspaceLayout();
    requestAnimationFrame(() => terminal.refreshVisiblePanes());
  }

  function openPanelInConfiguredDock(name, preservedLeafId = null) {
    const { position } = settings.layout.panels[name];
    const slot = Math.min(maxSlotForSide(position), Math.max(1, settings.layout.panels[name].slot));
    const makeLeaf = () => {
      const leaf = name === "terminal"
        ? createLeaf("terminal", "terminal", slot, terminal.primaryPaneId)
        : createLeaf("panel", name, slot, null);
      if (preservedLeafId) leaf.id = preservedLeafId;
      return leaf;
    };
    const root = dockTrees[position];
    if (!root) {
      dockTrees[position] = makeLeaf();
      return;
    }
    const existingSameSlot = findLeaf(root, leaf => leaf.slot === slot);
    if (existingSameSlot) {
      if (existingSameSlot.kind === "terminal" && existingSameSlot.terminalPaneId !== terminal.primaryPaneId) {
        terminal.removeSplitPane(existingSameSlot.terminalPaneId);
      }
      dockTrees[position] = replaceNode(root, existingSameSlot.id, makeLeaf());
      return;
    }
    insertNodeWithAttachment(position, makeLeaf(), null, slot);
  }

  function restoreSavedTerminalGroups() {
    if (!savedTerminalGroups.length) return false;
    const groups = savedTerminalGroups;
    savedTerminalGroups = [];
    let restoredAny = false;
    const configuredSlot = Math.min(
      maxSlotForSide(settings.layout.panels.terminal.position),
      Math.max(1, settings.layout.panels.terminal.slot),
    );
    for (const group of groups) {
      const subtree = pruneMissingTerminalLeaves(group.subtree);
      if (!subtree) continue;
      const fallbackSlot = group.side === settings.layout.panels.terminal.position ? configuredSlot : null;
      insertNodeWithAttachment(group.side, subtree, group.attachment, fallbackSlot);
      restoredAny = true;
    }
    return restoredAny;
  }

  function togglePanel(name) {
    if (name === "pull_requests" && !state.githubEnabled) return;
    if (name === "terminal") {
      const openTerminals = allTerminalLeaves();
      if (openTerminals.length) {
        if (maximizedTarget) {
          const isMaxTerminal = maximizedTarget.type === "leaf"
            && openTerminals.some(item => item.leaf.id === maximizedTarget.leafId);
          maximizedTarget = null;
          if (!isMaxTerminal) {
            renderLayout();
            terminal.notifyPaneShown(openTerminals[0].leaf.terminalPaneId, false);
            return;
          }
        }
        const groups = [];
        for (const side of sides) {
          collectMaximalTerminalSubtrees(side, dockTrees[side], null, null, groups);
        }
        savedTerminalGroups = groups;
        for (const { side, leaf } of openTerminals) {
          dockTrees[side] = removeLeafFromTree(dockTrees[side], leaf.id);
        }
        renderLayout();
        return;
      }
      maximizedTarget = null;
      const restored = restoreSavedTerminalGroups();
      if (!restored) openPanelInConfiguredDock("terminal");
      renderLayout();
      const reopened = allTerminalLeaves();
      if (restored && reopened.length) {
        for (const { leaf } of reopened) terminal.notifyPaneShown(leaf.terminalPaneId, false);
      } else {
        terminal.notifyPaneShown(terminal.primaryPaneId, true);
      }
      return;
    }

    const existing = findLeafLocation(leaf => leaf.kind === "panel" && leaf.panelName === name);
    if (existing) {
      if (maximizedTarget) {
        const isSelfMax = isLeafMaximized(existing.side, existing.leaf.id);
        maximizedTarget = null;
        if (!isSelfMax) {
          renderLayout();
          flashLeaf(existing.leaf.id);
          return;
        }
      }
      const parentInfo = findParentSplit(dockTrees[existing.side], existing.leaf.id);
      let attachment = null;
      if (parentInfo) {
        const sibling = parentInfo.positionInSplit === "first" ? parentInfo.parent.second : parentInfo.parent.first;
        const anchorIds = allLeaves(sibling).map(leaf => leaf.id);
        if (anchorIds.length) {
          attachment = {
            side: existing.side,
            anchorIds,
            direction: parentInfo.parent.direction,
            ratio: parentInfo.parent.ratio,
            positionInSplit: parentInfo.positionInSplit,
          };
        }
      }
      savedPanelSplits.set(name, {
        side: existing.side,
        leafId: existing.leaf.id,
        slot: existing.leaf.slot,
        attachment,
      });
      dockTrees[existing.side] = removeLeafFromTree(dockTrees[existing.side], existing.leaf.id);
      renderLayout();
      return;
    }

    maximizedTarget = null;
    const saved = savedPanelSplits.get(name);
    if (saved) {
      savedPanelSplits.delete(name);
      const restoredLeaf = createLeaf("panel", name, saved.slot, null);
      restoredLeaf.id = saved.leafId;
      if (saved.attachment?.anchorIds?.length
        && findSubtreeForAnchors(dockTrees[saved.attachment.side], new Set(saved.attachment.anchorIds))) {
        insertNodeWithAttachment(saved.side, restoredLeaf, saved.attachment, saved.slot);
      } else {
        openPanelInConfiguredDock(name, saved.leafId);
      }
    } else {
      openPanelInConfiguredDock(name);
    }
    renderLayout();
    if (name === "pull_requests") void refreshPullRequests();
  }

  function ensureTerminalVisible(paneId = null) {
    const openTerminals = allTerminalLeaves();
    if (paneId) {
      const match = openTerminals.find(item => item.leaf.terminalPaneId === paneId);
      if (match) {
        if (maximizedTarget && !isLeafMaximized(match.side, match.leaf.id)) maximizedTarget = null;
        renderLayout();
        terminal.notifyPaneShown(paneId, false);
        return;
      }
    }
    if (openTerminals.length) {
      const target = openTerminals[0];
      if (maximizedTarget && !isLeafMaximized(target.side, target.leaf.id)) maximizedTarget = null;
      renderLayout();
      terminal.notifyPaneShown(target.leaf.terminalPaneId, false);
      return;
    }
    maximizedTarget = null;
    const restored = restoreSavedTerminalGroups();
    if (!restored) openPanelInConfiguredDock("terminal");
    renderLayout();
    const reopened = allTerminalLeaves();
    const targetPaneId = (paneId && reopened.some(item => item.leaf.terminalPaneId === paneId))
      ? paneId
      : (reopened[0]?.leaf.terminalPaneId ?? terminal.primaryPaneId);
    terminal.notifyPaneShown(targetPaneId, !restored);
  }

  function splitLeaf(side, leafId, direction) {
    const leaf = findLeaf(dockTrees[side], item => item.id === leafId);
    if (!leaf) return;
    if (maximizedTarget) maximizedTarget = null;
    if (leaf.kind === "terminal") {
      const newPaneId = terminal.createSplitPane();
      const second = createLeaf("terminal", "terminal", null, newPaneId);
      dockTrees[side] = replaceNode(dockTrees[side], leaf.id, {
        type: "split",
        id: "split-" + ++nextSplitId,
        direction,
        ratio: 0.5,
        first: leaf,
        second,
      });
      renderLayout();
      terminal.notifyPaneShown(newPaneId, true);
      return;
    }
    const second = createLeaf("picker", null, null, null);
    dockTrees[side] = replaceNode(dockTrees[side], leaf.id, {
      type: "split",
      id: "split-" + ++nextSplitId,
      direction,
      ratio: 0.5,
      first: leaf,
      second,
    });
    renderLayout();
  }

  function assignPickerLeaf(side, leafId, choice) {
    const leaf = findLeaf(dockTrees[side], item => item.id === leafId);
    if (!leaf) return;
    if (choice === "terminal") {
      savedTerminalGroups = [];
      const primaryMounted = allTerminalLeaves().some(item => item.leaf.terminalPaneId === terminal.primaryPaneId);
      const paneId = primaryMounted ? terminal.createSplitPane() : terminal.primaryPaneId;
      dockTrees[side] = replaceNode(dockTrees[side], leafId, createLeaf("terminal", "terminal", null, paneId));
      renderLayout();
      terminal.notifyPaneShown(paneId, true);
      return;
    }
    savedPanelSplits.delete(choice);
    const existing = findLeafLocation(item => item.kind === "panel" && item.panelName === choice);
    if (existing && existing.leaf.id !== leafId) {
      if (isLeafMaximized(existing.side, existing.leaf.id)) maximizedTarget = null;
      dockTrees[existing.side] = removeLeafFromTree(dockTrees[existing.side], existing.leaf.id);
    }
    dockTrees[side] = replaceNode(dockTrees[side], leafId, createLeaf("panel", choice, null, null));
    renderLayout();
    if (choice === "pull_requests") void refreshPullRequests();
  }

  function closeLeaf(side, leafId) {
    const leaf = findLeaf(dockTrees[side], item => item.id === leafId);
    if (!leaf) return;
    if (isLeafMaximized(side, leafId)) maximizedTarget = null;
    if (leaf.kind === "terminal") {
      const others = allTerminalLeaves().filter(item => item.leaf.id !== leafId);
      if (leaf.terminalPaneId !== terminal.primaryPaneId) {
        const fallbackId = others[0]?.leaf.terminalPaneId ?? terminal.primaryPaneId;
        terminal.removeSplitPane(leaf.terminalPaneId, fallbackId);
      } else if (others.length) {
        terminal.transferTabsById(terminal.primaryPaneId, others[0].leaf.terminalPaneId);
      }
    } else if (leaf.kind === "panel" && leaf.panelName) {
      savedPanelSplits.delete(leaf.panelName);
    }
    dockTrees[side] = removeLeafFromTree(dockTrees[side], leafId);
    renderLayout();
  }

  function flashLeaf(leafId) {
    const host = dockFrame.querySelector(`.dock-leaf[data-leaf-id="${leafId}"]`);
    if (!host) return;
    host.classList.remove("is-focus-flash");
    void host.offsetWidth;
    host.classList.add("is-focus-flash");
    setTimeout(() => host.classList.remove("is-focus-flash"), 450);
  }

  function focusLeaf(side, leafId) {
    const leaf = findLeaf(dockTrees[side], item => item.id === leafId);
    if (!leaf) return;
    if (maximizedTarget && !isLeafMaximized(side, leafId)) {
      maximizedTarget = null;
      renderLayout();
    }
    flashLeaf(leafId);
    if (leaf.kind === "panel") {
      const panel = panelByName.get(leaf.panelName);
      panel?.scroll?.focus?.({ preventScroll: true });
    } else if (leaf.kind === "terminal") {
      terminal.notifyPaneShown(leaf.terminalPaneId, false);
    }
  }

  function renderPanelManager() {
    const container = $("panel-manager-list");
    if (!container) return;
    if (!activePanelDrag) clearTrackedDragHandles(pmDragCleanups);
    const snapshot = terminal.getSnapshot();
    const paneById = new Map(snapshot.map(item => [item.paneId, item]));
    const openTerminalLeaves = allTerminalLeaves();
    const multiTerminal = openTerminalLeaves.length > 1;
    let terminalOrdinal = 0;

    const fragment = document.createDocumentFragment();
    let totalOpen = 0;

    if (viewerVisible) {
      totalOpen += 1;
      const groupKey = "dock:viewer";
      const details = element("details", null, "directory pm-group");
      details.open = !collapsedPmGroups.has(groupKey);
      details.addEventListener("toggle", () => {
        if (details.open) collapsedPmGroups.delete(groupKey);
        else collapsedPmGroups.add(groupKey);
      });
      const summary = element("summary");
      summary.append(element("span", "Viewer"), element("span", "(1)", "pm-group-count"));
      details.append(summary);

      const row = element("div", null, "pm-row pm-node");
      const isMax = maximizedTarget?.type === "viewer";
      const currentTitle = $("viewer-path")?.textContent?.trim() || "Review";
      const selectBtn = button(null, () => {
        showViewer();
        $("viewer-content")?.focus({ preventScroll: true });
      }, "pm-select");
      const icon = clonePanelIcon("viewer");
      if (icon) selectBtn.append(icon);
      selectBtn.append(element("span", currentTitle, "pm-label"));
      if (isMax) selectBtn.append(element("span", "Max", "pm-badge"));

      const actions = element("div", null, "pm-actions");
      const maxBtn = button(null, () => toggleMaximizeViewer(), "pm-action-btn");
      maxBtn.append(cloneControlIcon(isMax ? "restore" : "maximize"));
      maxBtn.title = isMax ? "Restore viewer" : "Maximize viewer";
      maxBtn.setAttribute("aria-label", maxBtn.title);

      const closeBtn = button(null, () => hideViewer(), "pm-action-btn");
      closeBtn.append(cloneControlIcon("close"));
      closeBtn.title = "Hide viewer";
      closeBtn.setAttribute("aria-label", "Hide viewer");

      actions.append(maxBtn, closeBtn);
      row.append(selectBtn, actions);
      details.append(row);
      fragment.append(details);
    }

    for (const side of groupOrder) {
      const leaves = allLeaves(dockTrees[side]);
      if (!leaves.length && !activePanelDrag) continue;
      totalOpen += leaves.length;

      const groupKey = "dock:" + side;
      const details = element("details", null, leaves.length ? "directory pm-group" : "directory pm-group pm-empty-drop-group");
      details.dataset.pmDropSide = side;
      details.open = !collapsedPmGroups.has(groupKey);
      details.addEventListener("toggle", () => {
        if (details.open) collapsedPmGroups.delete(groupKey);
        else collapsedPmGroups.add(groupKey);
      });

      const summary = element("summary");
      summary.append(element("span", sideLabels[side]), element("span", `(${leaves.length})`, "pm-group-count"));
      details.append(summary);

      for (const leaf of leaves) {
        if (leaf.kind === "terminal") {
          terminalOrdinal += 1;
          const paneInfo = paneById.get(leaf.terminalPaneId);
          const tabs = paneInfo?.tabs ?? [];
          const termKey = "term:" + leaf.terminalPaneId;
          const termNode = element("details", null, "directory pm-node pm-terminal-node");
          if (activePanelDrag?.sourceLeafId === leaf.id) termNode.classList.add("is-drag-source");
          termNode.open = !collapsedPmGroups.has(termKey);
          termNode.addEventListener("toggle", () => {
            if (termNode.open) collapsedPmGroups.delete(termKey);
            else collapsedPmGroups.add(termKey);
          });

          const termSummary = element("summary");
          termSummary.dataset.pmDropLeaf = leaf.id;
          termSummary.dataset.pmDropSide = side;
          const main = element("span", null, "pm-terminal-summary-main");
          const icon = clonePanelIcon("terminal");
          if (icon) main.append(icon);
          if (paneInfo?.activeAiAgent) {
            const aiBadge = createAiBadge(paneInfo.activeAiAgent);
            if (aiBadge) main.append(aiBadge);
          }
          const baseTitle = multiTerminal ? `Terminal #${terminalOrdinal}` : "Terminal";
          const title = paneInfo?.activeAiTitle ? paneInfo.activeAiTitle : baseTitle;
          main.append(element("span", title, "pm-label"), element("span", `(${tabs.length})`, "pm-group-count"));
          if (leaf.pinnedWidth != null) main.append(element("span", `${leaf.pinnedWidth}px`, "pm-badge is-muted"));
          if (isLeafMaximized(side, leaf.id)) main.append(element("span", "Max", "pm-badge"));
          termSummary.append(main);

          const actions = element("div", null, "pm-actions");
          const addBtn = button("+", event => {
            event.preventDefault();
            event.stopPropagation();
            if (maximizedTarget && !isLeafMaximized(side, leaf.id)) {
              maximizedTarget = null;
              renderLayout();
            }
            terminal.openTabInPane(leaf.terminalPaneId);
          }, "pm-action-btn");
          addBtn.title = "New terminal tab";
          addBtn.setAttribute("aria-label", "New terminal tab");

          const pinBtn = button(null, event => {
            event.preventDefault();
            event.stopPropagation();
            togglePinLeafWidth(side, leaf.id);
          }, "pm-action-btn");
          pinBtn.append(cloneControlIcon("pin"));
          pinBtn.title = leaf.pinnedWidth != null ? `Unpin width (${leaf.pinnedWidth}px)` : "Pin panel width";
          pinBtn.setAttribute("aria-label", pinBtn.title);
          pinBtn.setAttribute("aria-pressed", String(leaf.pinnedWidth != null));

          const maxBtn = button(null, event => {
            event.preventDefault();
            event.stopPropagation();
            toggleMaximizeLeaf(side, leaf.id);
          }, "pm-action-btn");
          const isMax = isLeafMaximized(side, leaf.id);
          maxBtn.append(cloneControlIcon(isMax ? "restore" : "maximize"));
          maxBtn.title = isMax ? "Restore panel" : "Maximize panel";
          maxBtn.setAttribute("aria-label", maxBtn.title);

          const closeBtn = button(null, event => {
            event.preventDefault();
            event.stopPropagation();
            closeLeaf(side, leaf.id);
          }, "pm-action-btn");
          closeBtn.append(cloneControlIcon("close"));
          closeBtn.title = "Close terminal pane";
          closeBtn.setAttribute("aria-label", "Close terminal pane");

          actions.append(addBtn, pinBtn, maxBtn, closeBtn);
          termSummary.append(actions);
          if (!activePanelDrag) {
            trackDragHandle(termSummary, side, leaf, { ignoreSelector: ".pm-actions", sourceHighlightEl: termNode }, pmDragCleanups);
          }
          termNode.append(termSummary);

          const tabListEl = element("div", null, "pm-terminal-tabs");
          if (!tabs.length) {
            tabListEl.append(element("div", "No tabs", "project-empty"));
          } else {
            for (const tab of tabs) {
              const row = element("div", null, "pm-row");
              if (tab.isActive && paneInfo?.isFocused) row.setAttribute("aria-current", "true");
              const selectBtn = button(null, () => {
                if (maximizedTarget && !isLeafMaximized(side, leaf.id)) {
                  maximizedTarget = null;
                  renderLayout();
                }
                terminal.focusTab(tab.id);
                flashLeaf(leaf.id);
              }, "pm-select");
              selectBtn.title = tab.title + " · " + tab.worktreePath;
              selectBtn.addEventListener("dblclick", () => terminal.renameTab(tab.id));
              const dot = element("span", null, "pm-dot");
              dot.style.backgroundColor = tab.accent;
              selectBtn.append(dot);
              if (tab.aiAgent) {
                const aiBadge = createAiBadge(tab.aiAgent);
                if (aiBadge) selectBtn.append(aiBadge);
              }
              selectBtn.append(element("span", tab.title, "pm-label"));
              if (tab.phase === "ended") selectBtn.append(element("span", "exited", "pm-badge is-muted"));

              const tabActions = element("div", null, "pm-actions");
              if (tab.pendingResume && tab.aiAgent && tab.phase === "running") {
                const resumeBtn = button("↺", () => {
                  if (maximizedTarget && !isLeafMaximized(side, leaf.id)) {
                    maximizedTarget = null;
                    renderLayout();
                  }
                  terminal.focusTab(tab.id);
                  terminal.resumeTabById(tab.id);
                }, "pm-action-btn pm-resume-btn");
                resumeBtn.title = `Resume ${AI_AGENTS[tab.aiAgent]?.label ?? "AI"} chat`;
                resumeBtn.setAttribute("aria-label", resumeBtn.title);
                tabActions.append(resumeBtn);
              }
              const renameBtn = button("✎", () => terminal.renameTab(tab.id), "pm-action-btn");
              renameBtn.title = "Rename " + tab.title;
              renameBtn.setAttribute("aria-label", renameBtn.title);
              const closeTabBtn = button("×", () => terminal.closeTabById(tab.id), "pm-action-btn");
              closeTabBtn.title = "Close " + tab.title;
              closeTabBtn.setAttribute("aria-label", closeTabBtn.title);
              tabActions.append(renameBtn, closeTabBtn);

              row.append(selectBtn, tabActions);
              tabListEl.append(row);
            }
          }
          termNode.append(tabListEl);
          details.append(termNode);
          continue;
        }

        if (leaf.kind === "panel") {
          const panel = panelByName.get(leaf.panelName);
          if (!panel) continue;
          const row = element("div", null, "pm-row pm-node");
          row.dataset.pmDropLeaf = leaf.id;
          row.dataset.pmDropSide = side;
          if (activePanelDrag?.sourceLeafId === leaf.id) row.classList.add("is-drag-source");
          const isMax = isLeafMaximized(side, leaf.id);
          const selectBtn = button(null, () => focusLeaf(side, leaf.id), "pm-select");
          const icon = clonePanelIcon(panel.name);
          if (icon) selectBtn.append(icon);
          selectBtn.append(element("span", panel.label, "pm-label"));
          if (leaf.pinnedWidth != null) selectBtn.append(element("span", `${leaf.pinnedWidth}px`, "pm-badge is-muted"));
          if (isMax) selectBtn.append(element("span", "Max", "pm-badge"));

          const actions = element("div", null, "pm-actions");
          const pinBtn = button(null, () => togglePinLeafWidth(side, leaf.id), "pm-action-btn");
          pinBtn.append(cloneControlIcon("pin"));
          pinBtn.title = leaf.pinnedWidth != null ? `Unpin width (${leaf.pinnedWidth}px)` : "Pin panel width";
          pinBtn.setAttribute("aria-label", pinBtn.title);
          pinBtn.setAttribute("aria-pressed", String(leaf.pinnedWidth != null));

          const maxBtn = button(null, () => toggleMaximizeLeaf(side, leaf.id), "pm-action-btn");
          maxBtn.append(cloneControlIcon(isMax ? "restore" : "maximize"));
          maxBtn.title = isMax ? "Restore panel" : "Maximize panel";
          maxBtn.setAttribute("aria-label", maxBtn.title);

          const closeBtn = button(null, () => closeLeaf(side, leaf.id), "pm-action-btn");
          closeBtn.append(cloneControlIcon("close"));
          closeBtn.title = "Close " + panel.label;
          closeBtn.setAttribute("aria-label", closeBtn.title);

          actions.append(pinBtn, maxBtn, closeBtn);
          row.append(selectBtn, actions);
          if (!activePanelDrag) {
            trackDragHandle(row, side, leaf, { ignoreSelector: ".pm-actions", sourceHighlightEl: row }, pmDragCleanups);
          }
          details.append(row);
          continue;
        }

        const row = element("div", null, "pm-row pm-node");
        const selectBtn = button(null, () => focusLeaf(side, leaf.id), "pm-select");
        selectBtn.append(element("span", "Empty split", "pm-label"));
        const closeBtn = button(null, () => closeLeaf(side, leaf.id), "pm-action-btn");
        closeBtn.append(cloneControlIcon("close"));
        closeBtn.title = "Close split";
        closeBtn.setAttribute("aria-label", "Close split");
        row.append(selectBtn, closeBtn);
        details.append(row);
      }

      fragment.append(details);
    }

    // Show hidden/background running terminals if Terminal panel is closed while shells remain active.
    const mountedTermIds = new Set(openTerminalLeaves.map(item => item.leaf.terminalPaneId));
    const hiddenTabs = snapshot
      .filter(pane => !mountedTermIds.has(pane.paneId))
      .flatMap(pane => pane.tabs.map(tab => ({ paneId: pane.paneId, tab })));
    if (hiddenTabs.length) {
      totalOpen += hiddenTabs.length;
      const groupKey = "dock:background-terminals";
      const details = element("details", null, "directory pm-group");
      details.open = !collapsedPmGroups.has(groupKey);
      details.addEventListener("toggle", () => {
        if (details.open) collapsedPmGroups.delete(groupKey);
        else collapsedPmGroups.add(groupKey);
      });
      const summary = element("summary");
      summary.append(element("span", "Background Terminals"), element("span", `(${hiddenTabs.length})`, "pm-group-count"));
      details.append(summary);
      for (const { paneId, tab } of hiddenTabs) {
        const row = element("div", null, "pm-row pm-node");
        const selectBtn = button(null, () => {
          ensureTerminalVisible(paneId);
          terminal.focusTab(tab.id);
        }, "pm-select");
        selectBtn.title = tab.title + " · " + tab.worktreePath;
        selectBtn.addEventListener("dblclick", () => terminal.renameTab(tab.id));
        const dot = element("span", null, "pm-dot");
        dot.style.backgroundColor = tab.accent;
        selectBtn.append(dot);
        if (tab.aiAgent) {
          const aiBadge = createAiBadge(tab.aiAgent);
          if (aiBadge) selectBtn.append(aiBadge);
        }
        selectBtn.append(element("span", tab.title, "pm-label"));
        if (tab.phase === "ended") selectBtn.append(element("span", "exited", "pm-badge is-muted"));

        const actions = element("div", null, "pm-actions");
        if (tab.pendingResume && tab.aiAgent && tab.phase === "running") {
          const resumeBtn = button("↺", () => {
            ensureTerminalVisible(paneId);
            terminal.focusTab(tab.id);
            terminal.resumeTabById(tab.id);
          }, "pm-action-btn pm-resume-btn");
          resumeBtn.title = `Resume ${AI_AGENTS[tab.aiAgent]?.label ?? "AI"} chat`;
          resumeBtn.setAttribute("aria-label", resumeBtn.title);
          actions.append(resumeBtn);
        }
        const renameBtn = button("✎", () => terminal.renameTab(tab.id), "pm-action-btn");
        renameBtn.title = "Rename " + tab.title;
        renameBtn.setAttribute("aria-label", renameBtn.title);
        const closeTabBtn = button("×", () => terminal.closeTabById(tab.id), "pm-action-btn");
        closeTabBtn.title = "Close " + tab.title;
        closeTabBtn.setAttribute("aria-label", closeTabBtn.title);
        actions.append(renameBtn, closeTabBtn);
        row.append(selectBtn, actions);
        details.append(row);
      }
      fragment.append(details);
    }

    if (!totalOpen) {
      note(container, "No open panels.");
      return;
    }
    container.replaceChildren(fragment);
  }

  function sizeRange(side) {
    return side === "left" || side === "right"
      ? [MIN_HORIZONTAL_DOCK_SIZE, MAX_DOCK_SIZE]
      : [MIN_VERTICAL_DOCK_SIZE, MAX_DOCK_SIZE];
  }

  function setDockSize(side, requested) {
    const [min, max] = sizeRange(side);
    const size = Math.min(max, Math.max(min, Math.round(requested)));
    dockSizes[side] = size;
    workspace.style.setProperty("--" + side + "-size", size + "px");
    const handle = $("dock-" + side).querySelector(".dock-resize");
    handle.setAttribute("aria-valuenow", String(size));
  }

  function applyInteractiveDockResize(side, requested) {
    const horizontal = side === "left" || side === "right";
    const [min] = sizeRange(side);
    const activityHeight = $("activity-dock")?.offsetHeight ?? 0;
    const available = horizontal
      ? Math.max(min, dockFrame.clientWidth - DOCK_DRAG_MARGIN_PX)
      : Math.max(min, dockFrame.clientHeight - activityHeight - DOCK_DRAG_MARGIN_PX);
    const clamped = Math.min(available, Math.max(min, Math.round(requested)));
    setDockSize(side, clamped);
    if (horizontal && dockTrees[side] && getEffectivePinnedWidth(dockTrees[side]) != null && horizontalColumnCount(dockTrees[side]) === 1) {
      setPinnedWidthOnSubtree(dockTrees[side], clamped - DOCK_RESIZE_PADDING_PX);
    }
    const opposite = side === "left" ? "right" : side === "right" ? "left" : side === "top" ? "bottom" : "top";
    if (!$("dock-" + opposite).hidden && clamped + dockSizes[opposite] > available) {
      setDockSize(opposite, Math.max(min, available - clamped));
    }
  }

  for (const side of sides) {
    const dock = $("dock-" + side);
    const handle = dock.querySelector(".dock-resize");
    const horizontal = side === "left" || side === "right";
    const direction = side === "left" || side === "top" ? 1 : -1;
    const coordinate = event => horizontal ? event.clientX : event.clientY;
    const [min, max] = sizeRange(side);
    handle.setAttribute("aria-valuemin", String(min));
    handle.setAttribute("aria-valuemax", String(max));
    let drag;
    handle.addEventListener("pointerdown", event => {
      if (event.button !== 0) return;
      const size = horizontal ? dock.offsetWidth : dock.offsetHeight;
      drag = { id: event.pointerId, start: coordinate(event), size };
      handle.setPointerCapture(drag.id);
    });
    handle.addEventListener("pointermove", event => {
      if (drag?.id === event.pointerId) {
        applyInteractiveDockResize(side, drag.size + direction * (coordinate(event) - drag.start));
      }
    });
    handle.addEventListener("lostpointercapture", () => {
      if (!drag) return;
      drag = null;
      saveWorkspaceLayout(true);
      requestAnimationFrame(() => terminal.refreshVisiblePanes());
    });
    handle.addEventListener("keydown", event => {
      const forward = horizontal ? "ArrowRight" : "ArrowDown";
      const backward = horizontal ? "ArrowLeft" : "ArrowUp";
      if (event.key !== forward && event.key !== backward) return;
      event.preventDefault();
      applyInteractiveDockResize(side, dockSizes[side] + direction * (event.key === forward ? 16 : -16));
      saveWorkspaceLayout();
      requestAnimationFrame(() => terminal.refreshVisiblePanes());
    });
  }

  function resetLayoutToSettings() {
    clearSavedWorkspaceLayout();
    applySettings(settings, state.githubEnabled, { useSavedLayout: false });
    saveWorkspaceLayout(true);
  }

  $("panel-manager-reset")?.addEventListener("click", resetLayoutToSettings);
  window.addEventListener("beforeunload", () => saveWorkspaceLayout(true));
  viewerMaximizeBtn?.addEventListener("click", toggleMaximizeViewer);
  viewerCloseBtn?.addEventListener("click", hideViewer);
  viewerToggleBtn?.addEventListener("click", toggleViewer);
  window.addEventListener("keydown", event => {
    if (event.key === "Escape" && activePanelDrag) {
      event.preventDefault();
      finishActivePanelDrag(false);
    }
  });
  window.addEventListener("nod:terminals-changed", () => {
    renderPanelManager();
    saveWorkspaceLayout();
  });
  if ($("viewer-path")) {
    new MutationObserver(renderPanelManager).observe($("viewer-path"), { childList: true, characterData: true, subtree: true });
  }
  window.addEventListener("resize", () => {
    const activityHeight = $("activity-dock")?.offsetHeight ?? 0;
    const maxW = Math.max(MIN_HORIZONTAL_DOCK_SIZE, dockFrame.clientWidth - DOCK_DRAG_MARGIN_PX);
    const maxH = Math.max(MIN_VERTICAL_DOCK_SIZE, dockFrame.clientHeight - activityHeight - DOCK_DRAG_MARGIN_PX);
    if (!$("dock-left").hidden && !$("dock-right").hidden && dockSizes.left + dockSizes.right > maxW) {
      const scale = maxW / (dockSizes.left + dockSizes.right);
      setDockSize("left", dockSizes.left * scale);
      setDockSize("right", dockSizes.right * scale);
    }
    if (!$("dock-top").hidden && !$("dock-bottom").hidden && dockSizes.top + dockSizes.bottom > maxH) {
      const scale = maxH / (dockSizes.top + dockSizes.bottom);
      setDockSize("top", dockSizes.top * scale);
      setDockSize("bottom", dockSizes.bottom * scale);
    }
    requestAnimationFrame(() => terminal.refreshVisiblePanes());
  });

  function selectField(values) {
    const field = element("select");
    field.append(...values.map(value => option(String(value), value)));
    return field;
  }

  function numberField(min, max) {
    const field = element("input");
    field.type = "number";
    field.required = true;
    field.min = min;
    field.max = max;
    return field;
  }

  function addField(container, name, label, field) {
    field.name = name;
    const wrapper = element("label", label);
    wrapper.append(field);
    container.append(wrapper);
  }

  function syncSlotOptions(slotField, side, preferredSlot = Number(slotField.value) || 1) {
    const maxSlot = maxSlotForSide(side);
    const values = Array.from({ length: maxSlot }, (_, idx) => idx + 1);
    slotField.replaceChildren(...values.map(value => option(String(value), value)));
    slotField.value = String(Math.min(maxSlot, Math.max(1, preferredSlot)));
  }

  for (const [name, label] of Object.entries(names)) {
    const row = element("fieldset", null, "settings-panel-row");
    row.append(element("legend", label));
    const positionSelect = selectField(sides);
    const slotSelect = selectField([1, 2, 3, 4]);
    positionSelect.addEventListener("change", () => syncSlotOptions(slotSelect, positionSelect.value));
    addField(row, name + "-position", "Side", positionSelect);
    addField(row, name + "-slot", "Slot", slotSelect);
    const visible = element("input");
    visible.type = "checkbox";
    addField(row, name + "-visible", "Initially visible", visible);
    $("settings-panels").append(row);
  }
  for (const side of sides) addField($("settings-docks"), side, side, numberField(...sizeRange(side)));
  addField($("settings-project-bar"), "bar-position", "Side", selectField([...sides, "hidden"]));
  addField($("settings-project-bar"), "bar-size", "Size (px)", numberField(28, 320));

  const field = name => form.elements.namedItem(name);

  function populateSettings() {
    const { project_bar, docks, panels, viewer_visible, remember_layout } = settings.layout;
    for (const [name, panel] of Object.entries(panels)) {
      if (!field(name + "-position")) continue;
      field(name + "-position").value = panel.position;
      syncSlotOptions(field(name + "-slot"), panel.position, panel.slot);
      field(name + "-visible").checked = panel.visible;
    }
    for (const side of sides) field(side).value = docks[side].size;
    field("bar-position").value = project_bar.position;
    field("bar-size").value = project_bar.size;
    if ($("viewer-visible")) $("viewer-visible").checked = viewer_visible ?? true;
    if ($("remember-layout")) $("remember-layout").checked = remember_layout ?? true;
    if ($("auto-resume-ai")) $("auto-resume-ai").checked = settings.terminal?.auto_resume_ai ?? false;
    $("github-enabled").checked = settings.github.enabled;
    $("github-poll-interval").value = settings.github.poll_interval_minutes ?? DEFAULT_CI_POLL_MINUTES;
    $("lsp-enabled").checked = settings.lsp?.enabled ?? true;
    $("edit-history-enabled").checked = settings.edit_history?.enabled ?? true;
  }

  function syncShortcuts(value) {
    recoveryBackup = value.recovery_backup;
    state.sendTemplate = value.terminal.send_template;
    updateShortcuts(value.shortcuts);
  }

  function settingsStatus(message = "") {
    status(recoveryBackup
      ? `settings.jsonc could not be read and was reset. The previous file was saved as ${recoveryBackup}.`
      : message, Boolean(recoveryBackup), feedback);
  }

  async function loadShortcuts() {
    syncShortcuts(await invoke("get_app_settings"));
  }

  async function saveShortcuts(changes) {
    syncShortcuts(await invoke("save_app_settings", {
      changes: { shortcuts: changes },
    }));
  }

  async function saveGithub(changes) {
    const saved = await invoke("save_app_settings", {
      changes: { github: changes },
    });
    settings = saved;
    recoveryBackup = saved.recovery_backup;
    state.githubPollInterval = saved.github.poll_interval_minutes ?? DEFAULT_CI_POLL_MINUTES;
    state.githubProjectPollIntervals = saved.github.project_poll_intervals ?? {};
    if (state.githubEnabled) rescheduleAllPullRequests();
    else stopAllPullRequestPolling();
    renderPullRequests();
    return saved;
  }

  async function runSettings(action) {
    if (busy) return;
    busy = true;
    for (const control of form.elements) control.disabled = true;
    try {
      await action();
    } catch (error) {
      status(errorMessage(error), true, dialog.open ? feedback : $("status"));
    } finally {
      for (const control of form.elements) control.disabled = false;
      busy = false;
    }
  }

  applySettings(defaults, false);
  if (!invoke) {
    return {
      ready: Promise.resolve(),
      loadShortcuts,
      saveShortcuts,
      saveGithub,
      showViewer,
      showTerminal: ensureTerminalVisible,
      showDebugConsole: () => {
        if (!isPanelOpen("debug_console")) togglePanel("debug_console");
      },
      clearMaximize,
      isMaximized: () => Boolean(maximizedTarget),
    };
  }
  const open = $("open-settings");
  open.addEventListener("click", () => {
    populateSettings();
    settingsStatus();
    dialog.showModal();
    open.setAttribute("aria-expanded", "true");
  });
  $("close-settings").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => open.setAttribute("aria-expanded", "false"));
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });

  $("reload-settings").addEventListener("click", () => runSettings(async () => {
    clearSavedWorkspaceLayout();
    applySettings(await invoke("get_app_settings"), undefined, { useSavedLayout: false });
    saveWorkspaceLayout(true);
    populateSettings();
    settingsStatus("Settings reloaded.");
  }));
  $("open-settings-file").addEventListener("click", () => runSettings(async () => {
    recoveryBackup = await invoke("open_settings_in_editor", { editor: $("settings-editor").value });
    settingsStatus("Opened settings.jsonc.");
  }));
  form.addEventListener("submit", event => {
    event.preventDefault();
    const layout = {
      viewer_visible: $("viewer-visible")?.checked ?? true,
      remember_layout: $("remember-layout")?.checked ?? true,
      project_bar: { position: field("bar-position").value, size: field("bar-size").valueAsNumber },
      docks: Object.fromEntries(sides.map(side => [side, { size: field(side).valueAsNumber }])),
      panels: Object.fromEntries(Object.keys(names).map(name => [name, {
        position: field(name + "-position").value,
        slot: Number(field(name + "-slot").value),
        visible: field(name + "-visible").checked,
      }])),
    };
    const terminalChanges = {
      auto_resume_ai: $("auto-resume-ai")?.checked ?? false,
    };
    const pollMinutes = Number.isFinite($("github-poll-interval").valueAsNumber)
      ? Math.min(60, Math.max(0, Math.round($("github-poll-interval").valueAsNumber)))
      : DEFAULT_CI_POLL_MINUTES;
    const github = {
      enabled: $("github-enabled").checked,
      poll_interval_minutes: pollMinutes,
    };
    const lsp = { enabled: $("lsp-enabled").checked };
    const edit_history = { enabled: $("edit-history-enabled").checked };
    void runSettings(async () => {
      const previousBackup = recoveryBackup;
      clearSavedWorkspaceLayout();
      applySettings(
        await invoke("save_app_settings", { changes: { github, layout, terminal: terminalChanges, lsp, edit_history } }),
        undefined,
        { useSavedLayout: false },
      );
      if (state.rememberLayout) saveWorkspaceLayout(true);
      if (recoveryBackup && recoveryBackup !== previousBackup) settingsStatus();
      else dialog.close();
    });
  });

  open.disabled = true;
  const ready = runSettings(async () => {
    const loaded = await invoke("get_app_settings");
    applySettings(loaded, loaded.github.enabled, { useSavedLayout: true });
    layoutReady = true;
    saveWorkspaceLayout(true);
    await migrateHistoryShortcuts(saveShortcuts);
  }).finally(() => { open.disabled = false; });
  return {
    ready,
    loadShortcuts,
    saveShortcuts,
    saveGithub,
    showViewer,
    showTerminal: ensureTerminalVisible,
    showDebugConsole: () => {
      if (!isPanelOpen("debug_console")) togglePanel("debug_console");
    },
    clearMaximize,
    isMaximized: () => Boolean(maximizedTarget),
  };
}

const DRAFT_SAVE_DEBOUNCE_MS = 350;
const LSP_SYNC_DEBOUNCE_MS = 450;
let layoutApi = null;
let terminalApi = null;

function draftKey(worktreeId, path) {
  return `${worktreeId}::${path}`;
}

function canEditCurrentFile() {
  const { selection, document: result } = state;
  return Boolean(
    selection?.kind === "file"
      && selection.args.worktreeId
      && result
      && !result.is_binary
      && !result.image_data_url
      && !result.truncated,
  );
}

function canToggleEdit() {
  const { selection, document: result } = state;
  if (!selection?.args.worktreeId || !result) return false;
  if (selection.kind === "file") return canEditCurrentFile();
  if (selection.kind === "diff") return !result.summary.is_binary;
  return false;
}

function currentDraft() {
  const selection = state.selection;
  if (selection?.kind !== "file" || !selection.args.worktreeId) return null;
  return state.drafts.get(draftKey(selection.args.worktreeId, selection.path)) ?? null;
}

function isCurrentFileDirty() {
  return Boolean(currentDraft());
}

function canSaveCurrentFile() {
  return !state.savingFile && canEditCurrentFile() && (state.editMode || isCurrentFileDirty());
}

function updateEditToolbar() {
  const toggle = $("toggle-edit");
  const save = $("save-file");
  const discard = $("discard-draft");
  const noteInput = $("edit-note");
  const badge = $("unsaved-badge");
  const editing = state.editMode && canEditCurrentFile();
  const dirty = isCurrentFileDirty();

  toggle.disabled = !canToggleEdit();
  toggle.setAttribute("aria-pressed", String(editing));
  toggle.textContent = editing ? "View" : "Edit";
  toggle.title = editing ? "Switch back to read view" : "Edit this file inside nod";

  save.hidden = !editing && !dirty;
  save.disabled = !canSaveCurrentFile();
  save.classList.toggle("has-changes", dirty);
  discard.hidden = !dirty;
  discard.disabled = state.savingFile;
  noteInput.hidden = !editing && !dirty;
  badge.hidden = !dirty;
}

function updateDirtyIndicators() {
  const totalDrafts = state.drafts.size;
  document.title = totalDrafts > 0 ? `● nod (${totalDrafts} unsaved)` : "nod";
  updateEditToolbar();

  const selection = state.selection;
  if (selection?.kind === "file" && selection.args.worktreeId) {
    const dirty = state.drafts.has(draftKey(selection.args.worktreeId, selection.path));
    $("viewer-path").textContent = `${dirty ? "● " : ""}${selection.path}`;
  }

  for (const item of document.querySelectorAll(".file-list button[data-path]")) {
    const path = item.dataset.path;
    const worktreeId = item.dataset.worktreeId || state.worktree?.id;
    const dirty = Boolean(worktreeId && state.drafts.has(draftKey(worktreeId, path)));
    item.classList.toggle("is-dirty", dirty);
    const existingDot = item.querySelector(".dirty-dot");
    if (dirty && !existingDot) {
      item.prepend(element("span", "●", "dirty-dot"));
    } else if (!dirty && existingDot) {
      existingDot.remove();
    }
  }
}

async function loadWorktreeDrafts(worktreeId) {
  try {
    const drafts = await invoke("list_worktree_drafts", { worktreeId });
    for (const key of [...state.drafts.keys()]) {
      if (key.startsWith(`${worktreeId}::`)) state.drafts.delete(key);
    }
    for (const draft of drafts) {
      state.drafts.set(draftKey(draft.worktree_id, draft.path), draft);
    }
    updateDirtyIndicators();
    if (state.selection?.kind === "file" && state.selection.args.worktreeId === worktreeId) {
      const draft = state.drafts.get(draftKey(worktreeId, state.selection.path));
      if (draft && !state.editMode && state.document) {
        state.editMode = true;
        renderViewer(true);
      }
    } else if (drafts.length > 0 && state.worktree?.id === worktreeId) {
      status(
        `${drafts.length} unsaved draft${drafts.length === 1 ? "" : "s"} restored — marked with ● in file lists.`,
      );
    }
  } catch (error) {
    status(`Could not load unsaved drafts: ${errorMessage(error)}`, true);
  }
}

async function flushDraftNow() {
  if (state.draftTimer) {
    clearTimeout(state.draftTimer);
    state.draftTimer = null;
  }
  const pending = state.draftPending;
  state.draftPending = null;
  if (!pending) return;
  try {
    await invoke("save_worktree_draft", {
      worktreeId: pending.worktreeId,
      path: pending.path,
      content: pending.content,
      baseHash: pending.baseHash,
    });
  } catch (error) {
    status(`Could not persist draft: ${errorMessage(error)}`, true);
  }
}

function scheduleDraftSave(worktreeId, path, content, diskContent) {
  const key = draftKey(worktreeId, path);
  if (content === diskContent) {
    state.drafts.delete(key);
    if (state.draftPending?.worktreeId === worktreeId && state.draftPending?.path === path) {
      state.draftPending = null;
    }
    updateDirtyIndicators();
    void invoke("discard_worktree_draft", { worktreeId, path }).catch(() => {});
    return;
  }
  const entry = {
    worktree_id: worktreeId,
    path,
    content,
    base_hash: "",
    updated_at_unix: Math.floor(Date.now() / 1000),
  };
  state.drafts.set(key, entry);
  state.draftPending = { worktreeId, path, content, baseHash: "" };
  updateDirtyIndicators();
  if (state.draftTimer) clearTimeout(state.draftTimer);
  state.draftTimer = setTimeout(() => {
    state.draftTimer = null;
    void flushDraftNow();
  }, DRAFT_SAVE_DEBOUNCE_MS);
}

async function saveCurrentFile() {
  if (!canSaveCurrentFile()) return;
  const selection = state.selection;
  const worktreeId = selection.args.worktreeId;
  const path = selection.path;
  const content = state.editorElements?.textarea?.value
    ?? currentDraft()?.content
    ?? state.document?.content
    ?? "";
  const note = $("edit-note").value.trim() || null;

  if (state.draftTimer) {
    clearTimeout(state.draftTimer);
    state.draftTimer = null;
  }
  state.draftPending = null;
  state.savingFile = true;
  updateEditToolbar();
  try {
    const saved = await invoke("save_worktree_file", {
      worktreeId,
      path,
      content,
      note,
    });
    state.drafts.delete(draftKey(worktreeId, path));
    if (state.document && state.selection === selection) {
      state.document.content = content;
      state.document.size_bytes = saved.size_bytes;
    }
    $("edit-note").value = "";
    const warning = $("warning");
    if (warning.textContent.startsWith("Unsaved changes")) warning.hidden = true;
    updateDirtyIndicators();
    void syncLspDocument(worktreeId, path, content, true);
    void refreshRepository();
    void loadFiles();
    void loadManualEdits(worktreeId);
    const logNote = saved.edit_log_path ? ` · AI log saved to ${saved.edit_log_path}` : "";
    status(`Saved ${path}${logNote}`);
  } catch (error) {
    status(`Could not save ${path}: ${errorMessage(error)}`, true);
  } finally {
    state.savingFile = false;
    updateEditToolbar();
  }
}

async function discardCurrentDraft() {
  const selection = state.selection;
  if (selection?.kind !== "file" || !selection.args.worktreeId) return;
  const worktreeId = selection.args.worktreeId;
  const path = selection.path;
  if (state.draftTimer) {
    clearTimeout(state.draftTimer);
    state.draftTimer = null;
  }
  state.draftPending = null;
  try {
    await invoke("discard_worktree_draft", { worktreeId, path });
    state.drafts.delete(draftKey(worktreeId, path));
    updateDirtyIndicators();
    if (state.document) {
      void syncLspDocument(worktreeId, path, state.document.content, false);
    }
    renderViewer();
    status(`Discarded unsaved changes for ${path}`);
  } catch (error) {
    status(`Could not discard draft: ${errorMessage(error)}`, true);
  }
}

function toggleEditMode() {
  const selection = state.selection;
  if (!selection || !canToggleEdit()) return;
  if (selection.kind === "diff") {
    void openFile("file", selection.path, null, true, { worktreeId: selection.args.worktreeId }, { edit: true });
    return;
  }
  state.editMode = !state.editMode;
  renderViewer();
}

function diagnosticsForFile(worktreeId, path) {
  return state.diagnostics.get(draftKey(worktreeId, path)) ?? [];
}

function diagnosticsByLine(worktreeId, path) {
  const map = new Map();
  for (const diag of diagnosticsForFile(worktreeId, path)) {
    const existing = map.get(diag.line);
    if (!existing) {
      map.set(diag.line, { severity: diag.severity, messages: [diag.message] });
    } else {
      if (diag.severity === "error" || (diag.severity === "warning" && existing.severity !== "error")) {
        existing.severity = diag.severity;
      }
      existing.messages.push(diag.message);
    }
  }
  return map;
}

function nextLspVersion(worktreeId, path) {
  const key = draftKey(worktreeId, path);
  const next = (state.lspVersions.get(key) ?? 0) + 1;
  state.lspVersions.set(key, next);
  return next;
}

async function syncLspDocument(worktreeId, path, content, saved) {
  if (!state.lspEnabled || !worktreeId || !path) return;
  const version = nextLspVersion(worktreeId, path);
  try {
    await invoke("lsp_sync_document", {
      worktreeId,
      path,
      languageId: null,
      content,
      version,
      saved,
    });
  } catch (error) {
    // Server errors are also surfaced in Debug Console logs.
    void loadDebugLogs();
  }
}

function scheduleLspSync(worktreeId, path, content) {
  if (!state.lspEnabled) return;
  if (state.lspSyncTimer) clearTimeout(state.lspSyncTimer);
  state.lspSyncTimer = setTimeout(() => {
    state.lspSyncTimer = null;
    void syncLspDocument(worktreeId, path, content, false);
  }, LSP_SYNC_DEBOUNCE_MS);
}

function positionFromOffset(text, offset) {
  const slice = text.slice(0, offset);
  const parts = slice.split("\n");
  return { line: parts.length, column: parts.at(-1).length + 1 };
}

function offsetFromPosition(text, line, column) {
  const rawLines = text.split("\n");
  const targetLine = Math.max(1, Math.min(line, rawLines.length));
  let offset = 0;
  for (let i = 0; i < targetLine - 1; i++) offset += rawLines[i].length + 1;
  const col = Math.max(1, Math.min(column, rawLines[targetLine - 1].length + 1));
  return offset + col - 1;
}

function renderEditorHighlightAndGutter(text, worktreeId, path, language, highlight, gutter) {
  const byLine = diagnosticsByLine(worktreeId, path);
  const rawLines = text.split("\n");
  const hlFrag = document.createDocumentFragment();
  const gutterFrag = document.createDocumentFragment();
  const useKeywords = language !== "text";

  rawLines.forEach((lineText, idx) => {
    const lineNo = idx + 1;
    const diag = byLine.get(lineNo);

    const gLine = element("div", null, "editor-gutter-line");
    if (diag) {
      gLine.classList.add(diag.severity === "error" ? "has-error" : "has-warning");
      gLine.title = diag.messages.join("\n");
      gLine.append(element("span", null, `editor-diag-dot ${diag.severity}`));
    }
    gLine.append(element("span", String(lineNo)));
    gutterFrag.append(gLine);

    const hLine = element("span", null, "editor-highlight-line");
    hLine.dataset.line = String(lineNo);
    if (diag?.severity === "error") hLine.classList.add("diag-error");
    else if (diag?.severity === "warning") hLine.classList.add("diag-warning");
    if (!lineText) {
      hLine.textContent = " ";
    } else if (!useKeywords) {
      hLine.textContent = lineText;
    } else {
      let offset = 0;
      for (const match of lineText.matchAll(keywords)) {
        if (match.index > offset) hLine.append(lineText.slice(offset, match.index));
        hLine.append(element("span", match[0], "keyword"));
        offset = match.index + match[0].length;
      }
      if (offset < lineText.length) hLine.append(lineText.slice(offset));
    }
    hlFrag.append(hLine);
  });

  gutter.replaceChildren(gutterFrag);
  highlight.replaceChildren(hlFrag);
}

function renderCodeEditor(container, selection, result) {
  const worktreeId = selection.args.worktreeId;
  const path = selection.path;
  const draft = state.drafts.get(draftKey(worktreeId, path));
  const initialText = draft ? draft.content : result.content;

  const shell = element("div", null, "code-editor-shell");
  const statusStrip = element("div", null, "editor-status-strip");
  const cursorLabel = element("span", "Ln 1, Col 1");
  const langLabel = element("span", result.language || "text");
  const diagSummaryBtn = button("", () => layoutApi?.showDebugConsole(), "editor-lsp-pill");
  const gotoBtn = button("Go to Def (F12)", () => void triggerGotoDefinition());
  const refsBtn = button("References (⇧F12)", () => void triggerFindReferences());
  const lspBtn = button("LSP…", () => void openLspDialog());

  statusStrip.append(
    cursorLabel,
    langLabel,
    diagSummaryBtn,
    element("span", null, "editor-status-spacer"),
    gotoBtn,
    refsBtn,
    lspBtn,
  );

  const body = element("div", null, "editor-body");
  const gutter = element("div", null, "editor-gutter");
  const surface = element("div", null, "editor-surface");
  const highlight = element("pre", null, "editor-highlight");
  highlight.setAttribute("aria-hidden", "true");
  const textarea = element("textarea", null, "editor-input");
  textarea.value = initialText;
  textarea.spellcheck = false;
  textarea.setAttribute("autocomplete", "off");
  textarea.setAttribute("autocorrect", "off");
  textarea.setAttribute("autocapitalize", "off");
  textarea.setAttribute("aria-label", `Edit ${path}`);

  surface.append(highlight, textarea);
  body.append(gutter, surface);

  shell.append(statusStrip, body);
  container.replaceChildren(shell);

  state.editorElements = {
    textarea,
    highlight,
    gutter,
    cursorLabel,
    diagSummaryBtn,
    worktreeId,
    path,
    language: result.language,
  };

  function updateDiagPill() {
    applyEditorDiagPill(diagSummaryBtn, worktreeId, path);
  }

  function updateCursor() {
    const pos = positionFromOffset(textarea.value, textarea.selectionStart);
    cursorLabel.textContent = `Ln ${pos.line}, Col ${pos.column}`;
  }

  function syncScroll() {
    highlight.scrollTop = textarea.scrollTop;
    highlight.scrollLeft = textarea.scrollLeft;
    gutter.scrollTop = textarea.scrollTop;
  }

  function refreshOverlay() {
    renderEditorHighlightAndGutter(textarea.value, worktreeId, path, result.language, highlight, gutter);
    updateDiagPill();
    syncScroll();
  }

  textarea.addEventListener("input", () => {
    hideViewerLspPopover();
    const value = textarea.value;
    scheduleDraftSave(worktreeId, path, value, result.content);
    scheduleLspSync(worktreeId, path, value);
    refreshOverlay();
    updateCursor();
    const warning = $("warning");
    if (value !== result.content) {
      warning.textContent = "Unsaved changes — persisted as draft automatically until saved (Ctrl+S / ⌘S).";
      warning.hidden = false;
    } else if (warning.textContent.startsWith("Unsaved changes")) {
      warning.hidden = true;
    }
  });

  textarea.addEventListener("scroll", () => {
    hideViewerLspPopover();
    syncScroll();
  });
  textarea.addEventListener("click", updateCursor);
  textarea.addEventListener("keyup", updateCursor);

  textarea.addEventListener("keydown", event => {
    if (event.isComposing) return;
    if (event.key === "Tab" && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      const indent = ["rust", "python", "go"].includes(result.language) ? "    " : "  ";
      const start = textarea.selectionStart;
      const end = textarea.selectionEnd;
      textarea.setRangeText(indent, start, end, "end");
      textarea.dispatchEvent(new Event("input"));
      return;
    }
    if (event.key === "F12" && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      if (event.shiftKey) void triggerFindReferences();
      else void triggerGotoDefinition();
    }
  });

  refreshOverlay();

  if (state.pendingJump) {
    const { line, column } = state.pendingJump;
    state.pendingJump = null;
    const offset = offsetFromPosition(textarea.value, line, column || 1);
    textarea.focus();
    textarea.setSelectionRange(offset, offset);
    const lineHeight = 20.8;
    textarea.scrollTop = Math.max(0, (line - 6) * lineHeight);
    syncScroll();
    updateCursor();
  } else {
    textarea.focus({ preventScroll: true });
    updateCursor();
  }
}

function applyEditorDiagPill(btn, worktreeId, path) {
  const items = diagnosticsForFile(worktreeId, path);
  const errors = items.filter(d => d.severity === "error").length;
  const warnings = items.filter(d => d.severity === "warning").length;
  const summary = summarizeWorktreeLspStatus(worktreeId);
  btn.className = "editor-lsp-pill";
  if (!state.lspEnabled) {
    btn.textContent = "LSP off";
  } else if (errors > 0) {
    btn.classList.add("errors");
    btn.textContent = `${errors} err · ${warnings} warn`;
  } else if (warnings > 0) {
    btn.classList.add("warnings");
    btn.textContent = `0 err · ${warnings} warn`;
  } else if (summary.errors.length > 0 && summary.running.length === 0) {
    btn.classList.add("errors");
    btn.textContent = "LSP error";
  } else if (summary.starting.length > 0) {
    btn.classList.add("warnings");
    btn.textContent = "LSP starting…";
  } else if (summary.running.length > 0) {
    btn.classList.add("active");
    btn.textContent = "0 problems";
  } else {
    btn.textContent = "LSP idle";
  }
}

function refreshActiveEditorDiagnostics() {
  const ed = state.editorElements;
  if (!ed) return;
  renderEditorHighlightAndGutter(
    ed.textarea.value,
    ed.worktreeId,
    ed.path,
    ed.language,
    ed.highlight,
    ed.gutter,
  );
  applyEditorDiagPill(ed.diagSummaryBtn, ed.worktreeId, ed.path);
}

const VIEWER_HOVER_DELAY_MS = 320;
const VIEWER_POPOVER_HIDE_DELAY_MS = 180;
const IDENTIFIER_CHAR = /[A-Za-z0-9_]/;
let viewerHoverTimer = null;
let viewerHideTimer = null;
let viewerHoverSeq = 0;
let viewerHoverKey = "";
let viewerHoverInFlightKey = "";
let viewerPopoverTarget = null;

function hideViewerLspPopover() {
  if (viewerHoverTimer) {
    clearTimeout(viewerHoverTimer);
    viewerHoverTimer = null;
  }
  if (viewerHideTimer) {
    clearTimeout(viewerHideTimer);
    viewerHideTimer = null;
  }
  viewerHoverSeq++;
  viewerHoverKey = "";
  viewerHoverInFlightKey = "";
  viewerPopoverTarget = null;
  const popover = $("viewer-lsp-popover");
  if (popover) popover.hidden = true;
}

function scheduleHideViewerLspPopover() {
  if (viewerHideTimer) clearTimeout(viewerHideTimer);
  viewerHideTimer = setTimeout(() => {
    viewerHideTimer = null;
    viewerHoverKey = "";
    viewerHoverInFlightKey = "";
    const popover = $("viewer-lsp-popover");
    if (popover) popover.hidden = true;
    viewerPopoverTarget = null;
  }, VIEWER_POPOVER_HIDE_DELAY_MS);
}

function showViewerLspPopover(text, clientX, clientY, target) {
  const popover = $("viewer-lsp-popover");
  const body = $("viewer-lsp-popover-text");
  if (!popover || !body) return;
  viewerPopoverTarget = target;
  body.textContent = text;
  popover.hidden = false;
  const margin = 12;
  const maxLeft = Math.max(margin, window.innerWidth - popover.offsetWidth - margin);
  const left = Math.min(maxLeft, Math.max(margin, clientX + 10));
  let top = clientY + 16;
  if (top + popover.offsetHeight + margin > window.innerHeight) {
    top = Math.max(margin, clientY - popover.offsetHeight - 12);
  }
  popover.style.left = `${left}px`;
  popover.style.top = `${top}px`;
}

function wordAtColumn(text, columnZeroBased) {
  if (!text || columnZeroBased < 0 || columnZeroBased > text.length) return null;
  let idx = columnZeroBased;
  if (idx === text.length || !IDENTIFIER_CHAR.test(text[idx])) {
    if (idx > 0 && IDENTIFIER_CHAR.test(text[idx - 1])) idx -= 1;
    else return null;
  }
  let start = idx;
  let end = idx + 1;
  while (start > 0 && IDENTIFIER_CHAR.test(text[start - 1])) start -= 1;
  while (end < text.length && IDENTIFIER_CHAR.test(text[end])) end += 1;
  return { word: text.slice(start, end), index: idx };
}

function pointWithinCellText(cell, clientX, clientY) {
  const contentRange = document.createRange();
  contentRange.selectNodeContents(cell);
  const pad = 4;
  for (const rect of contentRange.getClientRects()) {
    if (rect.width === 0 && rect.height === 0) continue;
    if (clientX >= rect.left - pad && clientX <= rect.right + pad
      && clientY >= rect.top - pad && clientY <= rect.bottom + pad) {
      return true;
    }
  }
  return false;
}

function caretInCellFromPoint(cell, clientX, clientY) {
  if (!pointWithinCellText(cell, clientX, clientY)) return null;
  if (document.caretRangeFromPoint) {
    const range = document.caretRangeFromPoint(clientX, clientY);
    if (!range || !cell.contains(range.startContainer)) return null;
    const prefix = document.createRange();
    prefix.setStart(cell, 0);
    prefix.setEnd(range.startContainer, range.startOffset);
    return prefix.toString().length;
  }
  if (document.caretPositionFromPoint) {
    const pos = document.caretPositionFromPoint(clientX, clientY);
    if (!pos || !cell.contains(pos.offsetNode)) return null;
    const prefix = document.createRange();
    prefix.setStart(cell, 0);
    prefix.setEnd(pos.offsetNode, pos.offset);
    return prefix.toString().length;
  }
  return null;
}

function editorCodePositionFromPoint(ed, clientX, clientY) {
  const rect = ed.textarea.getBoundingClientRect();
  if (clientX < rect.left || clientX > rect.right || clientY < rect.top || clientY > rect.bottom) {
    return null;
  }
  const prevTextareaPointer = ed.textarea.style.pointerEvents;
  const prevHighlightPointer = ed.highlight.style.pointerEvents;
  let cell = null;
  let offset = null;
  ed.textarea.style.pointerEvents = "none";
  ed.highlight.style.pointerEvents = "auto";
  try {
    const hit = document.elementFromPoint(clientX, clientY);
    cell = hit?.closest?.(".editor-highlight-line[data-line]");
    if (cell) offset = caretInCellFromPoint(cell, clientX, clientY);
  } finally {
    ed.textarea.style.pointerEvents = prevTextareaPointer;
    ed.highlight.style.pointerEvents = prevHighlightPointer;
  }
  if (!cell || offset === null) return null;
  const line = Number(cell.dataset.line);
  if (!Number.isFinite(line) || line < 1) return null;
  const lineText = ed.textarea.value.split("\n")[line - 1] ?? "";
  const found = wordAtColumn(lineText, offset);
  if (!found) return null;
  return {
    worktreeId: ed.worktreeId,
    path: ed.path,
    line,
    column: found.index + 1,
    word: found.word,
    edit: true,
  };
}

function codePositionFromPoint(clientX, clientY) {
  if (!state.lspEnabled) return null;
  if (state.editMode && state.editorElements) {
    return editorCodePositionFromPoint(state.editorElements, clientX, clientY);
  }
  const kind = state.selection?.kind;
  if (kind !== "file" && kind !== "diff" && kind !== "diff-all") return null;
  const worktreeId = state.selection.args?.worktreeId ?? state.worktree?.id;
  if (!worktreeId) return null;
  const hit = document.elementFromPoint(clientX, clientY);
  const cell = hit?.closest?.(".code-grid .code[data-line]");
  if (!cell) return null;
  const path = cell.dataset.filePath || state.selection.path;
  if (!path) return null;
  const line = Number(cell.dataset.line);
  if (!Number.isFinite(line) || line < 1) return null;
  const offset = caretInCellFromPoint(cell, clientX, clientY);
  if (offset === null) return null;
  const colOffset = Number(cell.dataset.columnOffset || 0);
  const rawText = cell.textContent ?? "";
  const sourceText = colOffset > 0 ? rawText.slice(colOffset) : rawText;
  const adjustedOffset = offset - colOffset;
  if (adjustedOffset < 0) return null;
  const found = wordAtColumn(sourceText, adjustedOffset);
  if (!found) return null;
  return {
    worktreeId,
    path,
    line,
    column: found.index + 1,
    word: found.word,
    edit: false,
  };
}

async function gotoDefinitionAt(worktreeId, path, lineOneBased, columnOneBased, { edit }) {
  try {
    const locations = await invoke("lsp_goto_definition", {
      worktreeId,
      path,
      languageId: null,
      line: lineOneBased - 1,
      character: columnOneBased - 1,
    });
    if (!locations.length) {
      status("No definition found (ensure the language server is installed in LSP settings).");
      return;
    }
    const target = locations[0];
    await openFile(
      "file",
      target.path,
      null,
      true,
      { worktreeId: target.worktree_id },
      { edit, jump: { line: target.line + 1, column: target.character + 1 } },
    );
  } catch (error) {
    status(`Go to definition failed: ${errorMessage(error)}`, true);
  }
}

function openReferencesDialog(references, { edit, symbolLabel }) {
  const dialog = $("lsp-references-dialog");
  const title = $("lsp-references-title");
  const feedback = $("lsp-references-status");
  const list = $("lsp-references-list");
  if (!dialog || !list) return;
  title.textContent = symbolLabel
    ? `References: ${symbolLabel} (${references.length})`
    : `References (${references.length})`;
  status(
    references.length
      ? "Select a reference to jump to that location."
      : "No references found.",
    false,
    feedback,
  );
  const frag = document.createDocumentFragment();
  for (const ref of references) {
    const item = button(null, async () => {
      dialog.close();
      await openFile(
        "file",
        ref.path,
        null,
        true,
        { worktreeId: ref.worktree_id },
        { edit, jump: { line: ref.line, column: ref.column } },
      );
    }, "lsp-ref-item");
    item.append(
      element("span", `${ref.path}:${ref.line}:${ref.column}`, "lsp-ref-location"),
      element("code", ref.preview || "(empty line)", "lsp-ref-preview"),
    );
    frag.append(item);
  }
  list.replaceChildren(frag);
  if (!dialog.open) dialog.showModal();
}

async function findReferencesAt(worktreeId, path, lineOneBased, columnOneBased, { edit, symbolLabel = "" }) {
  status("Finding references…");
  try {
    const references = await invoke("lsp_references", {
      worktreeId,
      path,
      languageId: null,
      line: lineOneBased - 1,
      character: columnOneBased - 1,
    });
    if (!references.length) {
      status("No references found.");
      return;
    }
    status(`Found ${references.length} reference${references.length === 1 ? "" : "s"}.`);
    openReferencesDialog(references, { edit, symbolLabel });
  } catch (error) {
    status(`Find references failed: ${errorMessage(error)}`, true);
  }
}

async function triggerGotoDefinition() {
  const ed = state.editorElements;
  if (!ed) return;
  const pos = positionFromOffset(ed.textarea.value, ed.textarea.selectionStart);
  await gotoDefinitionAt(ed.worktreeId, ed.path, pos.line, pos.column, { edit: true });
}

async function triggerFindReferences() {
  const ed = state.editorElements;
  if (!ed) return;
  const pos = positionFromOffset(ed.textarea.value, ed.textarea.selectionStart);
  const lineText = ed.textarea.value.split("\n")[pos.line - 1] ?? "";
  const found = wordAtColumn(lineText, pos.column - 1);
  await findReferencesAt(ed.worktreeId, ed.path, pos.line, pos.column, {
    edit: true,
    symbolLabel: found?.word ?? "",
  });
}

function setupViewerLspInteractions() {
  const content = $("viewer-content");
  const popover = $("viewer-lsp-popover");
  if (!content || !popover) return;

  const mac = /Mac/.test(navigator.platform);
  const isNavModifier = event => (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey) && !event.altKey;

  const canCodeNav = () => {
    if (!state.lspEnabled) return false;
    if (state.editMode && state.editorElements) return true;
    const kind = state.selection?.kind;
    return kind === "file" || kind === "diff" || kind === "diff-all";
  };
  const setCtrlNavClass = active => {
    content.classList.toggle("lsp-ctrl-nav", Boolean(active && canCodeNav()));
  };
  window.addEventListener("keydown", event => {
    if (event.key === (mac ? "Meta" : "Control")) setCtrlNavClass(true);
  });
  window.addEventListener("keyup", event => {
    if (event.key === (mac ? "Meta" : "Control")) setCtrlNavClass(false);
  });
  window.addEventListener("blur", () => {
    setCtrlNavClass(false);
    hideViewerLspPopover();
  });

  content.addEventListener("scroll", () => hideViewerLspPopover(), { passive: true });
  content.addEventListener("mouseleave", () => {
    if (viewerHoverTimer) {
      clearTimeout(viewerHoverTimer);
      viewerHoverTimer = null;
    }
    if (!popover.hidden) scheduleHideViewerLspPopover();
  });

  popover.addEventListener("mouseenter", () => {
    if (viewerHideTimer) {
      clearTimeout(viewerHideTimer);
      viewerHideTimer = null;
    }
  });
  popover.addEventListener("mouseleave", () => scheduleHideViewerLspPopover());

  $("viewer-lsp-goto")?.addEventListener("click", () => {
    const target = viewerPopoverTarget;
    hideViewerLspPopover();
    if (target) {
      void gotoDefinitionAt(target.worktreeId, target.path, target.line, target.column, { edit: target.edit });
    }
  });
  $("viewer-lsp-refs")?.addEventListener("click", () => {
    const target = viewerPopoverTarget;
    hideViewerLspPopover();
    if (target) {
      void findReferencesAt(target.worktreeId, target.path, target.line, target.column, {
        edit: target.edit,
        symbolLabel: target.word,
      });
    }
  });

  content.addEventListener("mousemove", event => {
    if (event.buttons !== 0 || !canCodeNav()) {
      if (!popover.hidden || viewerHoverTimer) hideViewerLspPopover();
      return;
    }
    const pos = codePositionFromPoint(event.clientX, event.clientY);
    if (!pos) {
      viewerHoverKey = "";
      if (viewerHoverTimer) {
        clearTimeout(viewerHoverTimer);
        viewerHoverTimer = null;
      }
      if (!popover.hidden) scheduleHideViewerLspPopover();
      return;
    }
    const key = `${pos.worktreeId}:${pos.path}:${pos.line}:${pos.word}`;
    if (viewerHideTimer) {
      clearTimeout(viewerHideTimer);
      viewerHideTimer = null;
    }
    if (key === viewerHoverKey && (!popover.hidden || viewerHoverTimer || viewerHoverInFlightKey === key)) {
      return;
    }
    viewerHoverKey = key;
    if (viewerHoverTimer) clearTimeout(viewerHoverTimer);
    const { clientX, clientY } = event;
    const seq = ++viewerHoverSeq;
    viewerHoverTimer = setTimeout(async () => {
      viewerHoverTimer = null;
      viewerHoverInFlightKey = key;
      try {
        const hover = await invoke("lsp_hover", {
          worktreeId: pos.worktreeId,
          path: pos.path,
          languageId: null,
          line: pos.line - 1,
          character: pos.column - 1,
        });
        if (viewerHoverInFlightKey === key) viewerHoverInFlightKey = "";
        if (seq !== viewerHoverSeq || !canCodeNav()) return;
        if (hover?.contents) {
          showViewerLspPopover(hover.contents, clientX, clientY, pos);
        } else if (!popover.hidden) {
          hideViewerLspPopover();
        }
      } catch {
        if (viewerHoverInFlightKey === key) viewerHoverInFlightKey = "";
      }
    }, VIEWER_HOVER_DELAY_MS);
  });

  content.addEventListener("click", event => {
    if (!isNavModifier(event)) {
      if (!popover.hidden) hideViewerLspPopover();
      return;
    }
    const pos = codePositionFromPoint(event.clientX, event.clientY);
    if (!pos) return;
    event.preventDefault();
    hideViewerLspPopover();
    if (event.shiftKey) {
      void findReferencesAt(pos.worktreeId, pos.path, pos.line, pos.column, {
        edit: pos.edit,
        symbolLabel: pos.word,
      });
    } else {
      void gotoDefinitionAt(pos.worktreeId, pos.path, pos.line, pos.column, { edit: pos.edit });
    }
  });
}

async function loadWorktreeDiagnostics(worktreeId) {
  try {
    const items = await invoke("lsp_get_diagnostics", { worktreeId });
    for (const key of [...state.diagnostics.keys()]) {
      if (key.startsWith(`${worktreeId}::`)) state.diagnostics.delete(key);
    }
    for (const diag of items) {
      const key = draftKey(diag.worktree_id, diag.path);
      if (!state.diagnostics.has(key)) state.diagnostics.set(key, []);
      state.diagnostics.get(key).push(diag);
    }
    renderDebugConsole();
    refreshActiveEditorDiagnostics();
  } catch (error) {
    status(`Could not load diagnostics: ${errorMessage(error)}`, true);
  }
}

async function loadDebugLogs() {
  try {
    state.debugLogs = await invoke("lsp_get_debug_logs");
    renderDebugConsole();
  } catch {
    // Ignore transient log polling errors.
  }
}

async function loadManualEdits(worktreeId) {
  if (!worktreeId) {
    state.manualEdits = [];
    renderDebugConsole();
    return;
  }
  try {
    state.manualEdits = await invoke("list_manual_edits", { worktreeId });
    renderDebugConsole();
  } catch {
    state.manualEdits = [];
    renderDebugConsole();
  }
}

function activeWorktreeDiagnostics() {
  const worktreeId = state.worktree?.id;
  if (!worktreeId) return [];
  const list = [];
  for (const [key, items] of state.diagnostics.entries()) {
    if (key.startsWith(`${worktreeId}::`)) list.push(...items);
  }
  const rank = { error: 0, warning: 1, information: 2, hint: 3 };
  list.sort((a, b) =>
    (rank[a.severity] ?? 9) - (rank[b.severity] ?? 9)
    || a.path.localeCompare(b.path)
    || a.line - b.line
    || a.column - b.column);
  return list;
}

function updateDebugConsoleBadges(allDiags) {
  const errors = allDiags.filter(d => d.severity === "error").length;
  const warnings = allDiags.filter(d => d.severity === "warning").length;
  $("debug-tab-problems").textContent = `Problems (${allDiags.length})`;
  $("debug-tab-logs").textContent = `Logs (${state.debugLogs.length})`;
  $("debug-tab-edits").textContent = `AI Edits (.nod/) (${state.manualEdits.length})`;
  $("diag-filter-error").textContent = `Errors (${errors})`;
  $("diag-filter-warning").textContent = `Warnings (${warnings})`;

  const activityBtn = $("activity-debug-console");
  if (!activityBtn) return;
  let badge = activityBtn.querySelector(".activity-badge");
  const count = errors > 0 ? errors : warnings;
  if (count > 0) {
    if (!badge) {
      badge = element("span", "", "activity-badge");
      activityBtn.append(badge);
    }
    badge.textContent = count > 99 ? "99+" : String(count);
    badge.style.background = errors > 0 ? "#c84b53" : "#9e7535";
  } else if (badge) {
    badge.remove();
  }
}

function renderDiagnosticCard(diag, defaultOpen) {
  const card = element("details", null, `diag-item diag-${diag.severity}`);
  card.open = defaultOpen;
  const summary = element("summary", null, "diag-summary");
  const sevLabel = diag.severity === "error" ? "ERR"
    : diag.severity === "warning" ? "WARN"
    : diag.severity === "information" ? "INFO" : "HINT";
  summary.append(
    element("span", sevLabel, `diag-severity ${diag.severity}`),
    element("span", `${diag.path}:${diag.line}:${diag.column}`, "diag-location"),
    element("span", diag.message, "diag-message"),
  );
  const meta = [diag.source, diag.code].filter(Boolean).join(" ");
  if (meta) summary.append(element("span", `[${meta}]`, "diag-meta"));

  const body = element("div", null, "diag-body");
  if (diag.context_lines?.length) {
    const snippet = element("div", null, "diag-snippet");
    for (const ctx of diag.context_lines) {
      const row = element("div", null, `diag-snippet-row${ctx.is_target ? " is-target" : ""}`);
      row.append(
        element("span", String(ctx.line), "diag-snippet-line"),
        element("span", ctx.text),
      );
      snippet.append(row);
      if (ctx.is_target && diag.column > 0) {
        const spanLen = diag.end_line === diag.line && diag.end_column > diag.column
          ? Math.min(40, diag.end_column - diag.column) : 1;
        const pad = " ".repeat(Math.max(0, Math.min(diag.column - 1, 200)));
        const caretRow = element("div", null, "diag-snippet-row diag-caret-row");
        caretRow.append(
          element("span", "", "diag-snippet-line"),
          element("span", `${pad}${"^".repeat(spanLen)} ${diag.message}`),
        );
        snippet.append(caretRow);
      }
    }
    body.append(snippet);
  }

  const actions = element("div", null, "diag-actions");
  actions.append(
    button("Jump to code", () => {
      void openFile(
        "file",
        diag.path,
        null,
        true,
        { worktreeId: diag.worktree_id },
        { edit: true, jump: { line: diag.line, column: diag.column } },
      );
    }),
    button("Send to terminal", () => {
      const text = `${diag.path}:${diag.line}:${diag.column} [${sevLabel}] ${diag.message} `;
      terminalApi?.pasteText(text, layoutApi.showTerminal);
    }),
  );
  body.append(actions);
  card.append(summary, body);
  return card;
}

function summarizeWorktreeLspStatus(worktreeId) {
  const running = [];
  const starting = [];
  const errors = [];
  const seen = new Set();
  const map = worktreeId ? state.lspWorktreeStatus.get(worktreeId) : null;
  if (map) {
    for (const [serverId, info] of map.entries()) {
      seen.add(serverId);
      if (info.state === "running") running.push(serverId);
      else if (info.state === "starting") starting.push(serverId);
      else if (info.state === "error") errors.push({ serverId, message: info.message || "Failed to start" });
    }
  }
  const installed = [];
  for (const server of state.lspServers) {
    if (server.installed) installed.push(server.id);
    if (!worktreeId || seen.has(server.id)) continue;
    if (server.running_worktrees?.includes(worktreeId)) running.push(server.id);
    else if (server.worktree_errors?.[worktreeId]) {
      errors.push({ serverId: server.id, message: server.worktree_errors[worktreeId] });
    }
  }
  return { running, starting, errors, installed };
}

function renderProblemsLspBanner(worktreeId, totalDiagnostics) {
  const summary = summarizeWorktreeLspStatus(worktreeId);
  const banner = element("div", null, "debug-lsp-banner");
  const main = element("div", null, "debug-lsp-banner-main");
  const actions = element("div", null, "debug-lsp-banner-actions");

  let tone = "idle";
  let label = "";
  let detail = "";
  if (!state.lspEnabled) {
    tone = "idle";
    label = "LSP disabled";
    detail = "Enable LSP in Layout settings to run language server diagnostics.";
  } else if (summary.errors.length > 0 && summary.running.length === 0) {
    tone = "error";
    const first = summary.errors[0];
    label = `LSP failed (${first.serverId})`;
    detail = first.message;
  } else if (summary.starting.length > 0) {
    tone = "starting";
    label = `Starting ${summary.starting.join(", ")}…`;
    detail = "Initializing language server for this worktree.";
  } else if (summary.running.length > 0) {
    tone = "running";
    label = `Running: ${summary.running.join(", ")}`;
    detail = totalDiagnostics === 0
      ? "No problems reported."
      : `${totalDiagnostics} diagnostic${totalDiagnostics === 1 ? "" : "s"} reported.`;
  } else if (summary.installed.length > 0) {
    tone = "idle";
    label = `Idle (${summary.installed.join(", ")} ready)`;
    detail = "Open a file from Worktree Files (or click Edit) to start the server for this worktree.";
  } else if (state.lspServersLoaded) {
    tone = "idle";
    label = "No LSP server installed";
    detail = "Install a language server via the LSP dialog to enable diagnostics.";
  } else {
    tone = "idle";
    label = "Checking LSP status…";
  }

  banner.classList.add(`is-${tone}`);
  main.append(
    element("span", null, `debug-lsp-dot is-${tone}`),
    element("span", label, "debug-lsp-label"),
  );
  if (detail) main.append(element("span", detail, "debug-lsp-detail"));

  if (summary.errors.length > 0) {
    actions.append(button("View logs", () => {
      state.debugTab = "logs";
      void loadDebugLogs();
      renderDebugConsole();
    }));
  }
  actions.append(button("LSP…", () => void openLspDialog()));

  banner.append(main, actions);
  return { banner, summary };
}

function renderDebugConsole() {
  const content = $("debug-console-content");
  if (!content) return;
  const allDiags = activeWorktreeDiagnostics();
  updateDebugConsoleBadges(allDiags);

  $("debug-tab-problems").setAttribute("aria-pressed", String(state.debugTab === "problems"));
  $("debug-tab-logs").setAttribute("aria-pressed", String(state.debugTab === "logs"));
  $("debug-tab-edits").setAttribute("aria-pressed", String(state.debugTab === "edits"));
  $("debug-problems-controls").hidden = state.debugTab !== "problems";
  $("debug-logs-controls").hidden = state.debugTab !== "logs";
  $("debug-edits-controls").hidden = state.debugTab !== "edits";

  for (const filter of ["all", "error", "warning"]) {
    $(`diag-filter-${filter}`).setAttribute("aria-pressed", String(state.diagFilter === filter));
  }

  if (state.debugTab === "problems") {
    if (!state.worktree) {
      note(content, "Select a worktree to inspect LSP diagnostics.");
      return;
    }
    const frag = document.createDocumentFragment();
    const { banner, summary } = renderProblemsLspBanner(state.worktree.id, allDiags.length);
    frag.append(banner);
    const filtered = state.diagFilter === "all"
      ? allDiags
      : allDiags.filter(d => d.severity === state.diagFilter);
    if (!filtered.length) {
      let emptyText;
      if (allDiags.length > 0) {
        emptyText = "No diagnostics match the current filter.";
      } else if (!state.lspEnabled) {
        emptyText = "LSP diagnostics are disabled in settings.";
      } else if (summary.errors.length > 0 && summary.running.length === 0) {
        emptyText = "Language server failed to start. Check Logs or open LSP settings to install a working binary.";
      } else if (summary.starting.length > 0) {
        emptyText = "Waiting for language server initialization…";
      } else if (summary.running.length > 0) {
        emptyText = "No problems detected in this worktree.";
      } else if (summary.installed.length > 0) {
        emptyText = "No language server is running for this worktree yet. Open a file from Worktree Files (or click Edit) to start it.";
      } else {
        emptyText = "No language server installed. Click LSP… to install one.";
      }
      frag.append(element("p", emptyText, "empty"));
      content.replaceChildren(frag);
      return;
    }
    const defaultOpen = filtered.length <= 8;
    for (const diag of filtered) frag.append(renderDiagnosticCard(diag, defaultOpen));
    content.replaceChildren(frag);
    return;
  }

  if (state.debugTab === "logs") {
    if (!state.debugLogs.length) {
      note(content, "No console logs yet.");
      return;
    }
    const frag = document.createDocumentFragment();
    for (const entry of [...state.debugLogs].reverse()) {
      if (entry.detail) {
        const item = element("details", null, "log-item");
        const sum = element("summary", null, "log-summary");
        sum.append(
          element("span", entry.level, `log-level ${entry.level}`),
          element("span", entry.timestamp.slice(11, 19), "log-time"),
          element("span", entry.source, "log-source"),
          element("span", entry.message, "diag-message"),
        );
        const body = element("pre", entry.detail, "log-detail");
        item.append(sum, body);
        frag.append(item);
      } else {
        const row = element("div", null, "log-row");
        row.append(
          element("span", entry.level, `log-level ${entry.level}`),
          element("span", entry.timestamp.slice(11, 19), "log-time"),
          element("span", entry.source, "log-source"),
          element("span", entry.message, "diag-message"),
        );
        frag.append(row);
      }
    }
    content.replaceChildren(frag);
    return;
  }

  if (!state.manualEdits.length) {
    note(content, "No manual edits recorded in .nod/edits/ yet. Edit and save a file in nod to build AI coding context.");
    return;
  }
  const frag = document.createDocumentFragment();
  for (const rec of state.manualEdits) {
    const item = element("details", null, "edit-history-item");
    const sum = element("summary", null, "edit-history-summary");
    sum.append(
      element("span", rec.path, "diag-location"),
      element("span", `+${rec.lines_added} -${rec.lines_removed}`, "diag-meta"),
      element("span", rec.timestamp.replace("T", " ").replace("Z", " UTC"), "log-time"),
      rec.note ? element("span", rec.note, "diag-message") : element("span", "", "diag-message"),
    );
    const body = element("div", null, "edit-history-body");
    if (rec.note) body.append(element("p", `Note: ${rec.note}`, "edit-history-note"));
    body.append(element("pre", rec.unified_diff || "(no diff)", "edit-history-diff"));
    const actions = element("div", null, "diag-actions");
    actions.append(
      button("Open file", () => {
        if (state.worktree) void openFile("file", rec.path, null, true, { worktreeId: state.worktree.id });
      }),
    );
    body.append(actions);
    item.append(sum, body);
    frag.append(item);
  }
  content.replaceChildren(frag);
}

function setAllDebugDetailsOpen(open) {
  for (const item of $("debug-console-content").querySelectorAll("details")) {
    item.open = open;
  }
}

function setupDebugConsole() {
  for (const tab of ["problems", "logs", "edits"]) {
    $(`debug-tab-${tab}`).addEventListener("click", () => {
      state.debugTab = tab;
      if (tab === "logs") void loadDebugLogs();
      if (tab === "edits" && state.worktree) void loadManualEdits(state.worktree.id);
      renderDebugConsole();
    });
  }
  for (const filter of ["all", "error", "warning"]) {
    $(`diag-filter-${filter}`).addEventListener("click", () => {
      state.diagFilter = filter;
      renderDebugConsole();
    });
  }
  $("debug-collapse-all").addEventListener("click", () => setAllDebugDetailsOpen(false));
  $("debug-expand-all").addEventListener("click", () => setAllDebugDetailsOpen(true));
  $("debug-clear-logs").addEventListener("click", async () => {
    try {
      await invoke("lsp_clear_debug_logs");
      state.debugLogs = [];
      renderDebugConsole();
    } catch (error) {
      status(errorMessage(error), true);
    }
  });
  $("debug-refresh-edits").addEventListener("click", () => {
    if (state.worktree) void loadManualEdits(state.worktree.id);
  });
  $("debug-send-latest-md").addEventListener("click", () => {
    terminalApi?.pasteText(".nod/edits/LATEST.md ", layoutApi.showTerminal);
  });
}

function formatLspStageLabel(progress) {
  switch (progress.stage) {
    case "preparing": return "Preparing…";
    case "downloading": return progress.percent != null ? `Downloading ${progress.percent}%` : "Downloading…";
    case "extracting": return "Extracting…";
    case "installing": return "Installing…";
    case "verifying": return "Verifying…";
    case "completed": return "Installed";
    case "failed": return "Failed";
    default: return "Installing…";
  }
}

function formatLspProgressSummary(progress) {
  return progress.detail ? `${progress.message} · ${progress.detail}` : progress.message;
}

function updateLspHeaderButton() {
  const btn = $("open-lsp");
  if (!btn) return;
  const active = state.lspInstallProgress.values().next().value ?? null;
  if (active) {
    btn.classList.add("is-busy");
    btn.textContent = active.percent != null ? `LSP ${active.percent}%` : "LSP …";
    btn.title = `${active.server_id}: ${formatLspProgressSummary(active)}`;
  } else {
    btn.classList.remove("is-busy");
    btn.textContent = "LSP";
    btn.title = "Manage and install Language Servers (LSP)";
  }
}

function handleLspInstallProgress(progress) {
  if (!progress?.server_id) return;
  if (progress.stage === "completed" || progress.stage === "failed") {
    state.lspInstallProgress.delete(progress.server_id);
  } else {
    state.lspInstallProgress.set(progress.server_id, progress);
  }
  updateLspHeaderButton();
  const dialog = $("lsp-dialog");
  if (!dialog?.open) return;
  const feedback = $("lsp-dialog-status");
  if (progress.stage === "failed") {
    status(`Install failed: ${progress.detail ?? progress.message}`, true, feedback);
  } else {
    status(formatLspProgressSummary(progress), false, feedback);
  }
  renderLspServerList();
}

function syncLspWorktreeStatusFromList(servers) {
  const next = new Map();
  for (const [wtId, map] of state.lspWorktreeStatus.entries()) {
    for (const [serverId, info] of map.entries()) {
      if (info.state === "starting") {
        let entry = next.get(wtId);
        if (!entry) {
          entry = new Map();
          next.set(wtId, entry);
        }
        entry.set(serverId, info);
      }
    }
  }
  for (const server of servers) {
    for (const wtId of server.running_worktrees ?? []) {
      let entry = next.get(wtId);
      if (!entry) {
        entry = new Map();
        next.set(wtId, entry);
      }
      entry.set(server.id, { state: "running", message: null });
    }
    for (const [wtId, message] of Object.entries(server.worktree_errors ?? {})) {
      let entry = next.get(wtId);
      if (!entry) {
        entry = new Map();
        next.set(wtId, entry);
      }
      if (!entry.has(server.id)) {
        entry.set(server.id, { state: "error", message });
      }
    }
  }
  state.lspWorktreeStatus = next;
}

function handleLspServerStatus(payload) {
  if (!payload?.worktree_id || !payload?.server_id) return;
  let entry = state.lspWorktreeStatus.get(payload.worktree_id);
  if (payload.state === "stopped") {
    if (entry) {
      entry.delete(payload.server_id);
      if (!entry.size) state.lspWorktreeStatus.delete(payload.worktree_id);
    }
  } else {
    if (!entry) {
      entry = new Map();
      state.lspWorktreeStatus.set(payload.worktree_id, entry);
    }
    entry.set(payload.server_id, { state: payload.state, message: payload.message ?? null });
  }
  const server = state.lspServers.find(item => item.id === payload.server_id);
  if (server) {
    const running = new Set(server.running_worktrees ?? []);
    const errors = { ...(server.worktree_errors ?? {}) };
    if (payload.state === "running") {
      running.add(payload.worktree_id);
      delete errors[payload.worktree_id];
    } else if (payload.state === "error") {
      running.delete(payload.worktree_id);
      if (payload.message) errors[payload.worktree_id] = payload.message;
    } else {
      running.delete(payload.worktree_id);
      delete errors[payload.worktree_id];
    }
    server.running_worktrees = [...running];
    server.worktree_errors = errors;
  }
  renderDebugConsole();
  refreshActiveEditorDiagnostics();
  if ($("lsp-dialog")?.open) renderLspServerList();
}

async function loadLspServersQuiet() {
  try {
    state.lspServers = await invoke("list_lsp_servers");
    state.lspServersLoaded = true;
    syncLspWorktreeStatusFromList(state.lspServers);
    renderDebugConsole();
    refreshActiveEditorDiagnostics();
  } catch {
    // Non-fatal during initial startup.
  }
}

async function openLspDialog() {
  const dialog = $("lsp-dialog");
  if (!dialog.open) dialog.showModal();
  await refreshLspServers();
}

async function refreshLspServers({ preserveStatus = false } = {}) {
  const feedback = $("lsp-dialog-status");
  if (!preserveStatus) status("Checking installed language servers…", false, feedback);
  try {
    state.lspServers = await invoke("list_lsp_servers");
    state.lspServersLoaded = true;
    syncLspWorktreeStatusFromList(state.lspServers);
    const activeIds = new Set();
    for (const server of state.lspServers) {
      if (server.install_progress) {
        activeIds.add(server.id);
        state.lspInstallProgress.set(server.id, server.install_progress);
      }
    }
    for (const id of [...state.lspInstallProgress.keys()]) {
      if (!activeIds.has(id) && !state.lspBusy) state.lspInstallProgress.delete(id);
    }
    updateLspHeaderButton();
    if (!preserveStatus) {
      const active = state.lspInstallProgress.values().next().value ?? null;
      status(active ? formatLspProgressSummary(active) : "", false, feedback);
    }
    renderLspServerList();
    renderDebugConsole();
    refreshActiveEditorDiagnostics();
  } catch (error) {
    status(errorMessage(error), true, feedback);
  }
}

function renderLspServerList() {
  const list = $("lsp-server-list");
  const feedback = $("lsp-dialog-status");
  const frag = document.createDocumentFragment();
  const anyBusy = state.lspBusy || state.lspInstallProgress.size > 0;
  for (const server of state.lspServers) {
    const progress = state.lspInstallProgress.get(server.id) ?? server.install_progress ?? null;
    const row = element("div", null, progress ? "lsp-server-row is-installing" : "lsp-server-row");
    const info = element("div", null, "lsp-server-info");
    const title = element("div", null, "lsp-server-title");
    title.append(element("span", server.name));

    const badgeText = server.installed
      ? server.source === "managed" ? "Installed (managed)"
        : server.source === "custom" ? "Configured (custom)" : "Installed (PATH)"
      : "Not installed";
    title.append(element("span", badgeText, `lsp-badge ${server.installed ? "installed" : "missing"}`));

    if (progress) {
      title.append(element("span", formatLspStageLabel(progress), "lsp-badge installing"));
    }

    const runningHere = state.worktree && server.running_worktrees.includes(state.worktree.id);
    if (runningHere) title.append(element("span", "Running", "lsp-badge running"));

    const meta = element(
      "div",
      `${server.languages.join(", ")} · ${server.executable ?? server.install_hint}`,
      "lsp-server-meta",
    );
    info.append(title, meta);

    if (progress) {
      const box = element("div", null, "lsp-progress");
      const track = element("div", null, "lsp-progress-track");
      track.setAttribute("role", "progressbar");
      track.setAttribute("aria-valuemin", "0");
      track.setAttribute("aria-valuemax", "100");
      const bar = element("div", null, progress.percent != null ? "lsp-progress-bar" : "lsp-progress-bar indeterminate");
      if (progress.percent != null) {
        track.setAttribute("aria-valuenow", String(progress.percent));
        bar.style.width = `${progress.percent}%`;
      }
      track.append(bar);
      box.append(track, element("div", formatLspProgressSummary(progress), "lsp-progress-text"));
      info.append(box);
    }

    const actions = element("div", null, "lsp-server-actions");
    if (server.can_install) {
      const label = progress ? "Installing…" : (server.source === "managed" ? "Update" : "Download & Install");
      const installBtn = button(label, async () => {
        if (state.lspBusy || state.lspInstallProgress.size > 0) return;
        state.lspBusy = true;
        const initialProgress = {
          server_id: server.id,
          stage: "preparing",
          percent: null,
          message: `Preparing ${server.id}…`,
          detail: null,
        };
        state.lspInstallProgress.set(server.id, initialProgress);
        updateLspHeaderButton();
        renderLspServerList();
        status(formatLspProgressSummary(initialProgress), false, feedback);
        try {
          await invoke("install_lsp_server", { serverId: server.id });
          state.lspInstallProgress.delete(server.id);
          updateLspHeaderButton();
          status(`Installed ${server.id}.`, false, feedback);
          await refreshLspServers({ preserveStatus: true });
          if (state.selection?.kind === "file" && state.selection.args.worktreeId && state.document) {
            const activeText = state.editorElements?.textarea?.value ?? state.document.content;
            void syncLspDocument(state.selection.args.worktreeId, state.selection.path, activeText, false);
          }
        } catch (error) {
          state.lspInstallProgress.delete(server.id);
          updateLspHeaderButton();
          status(`Install failed: ${errorMessage(error)}`, true, feedback);
        } finally {
          state.lspBusy = false;
          renderLspServerList();
        }
      });
      installBtn.disabled = anyBusy;
      actions.append(installBtn);
    }
    if (server.can_uninstall) {
      const removeBtn = button("Uninstall", async () => {
        if (state.lspBusy || state.lspInstallProgress.size > 0) return;
        state.lspBusy = true;
        renderLspServerList();
        status(`Removing ${server.id}…`, false, feedback);
        try {
          await invoke("uninstall_lsp_server", { serverId: server.id });
          status(`Removed managed ${server.id}.`, false, feedback);
          await refreshLspServers({ preserveStatus: true });
        } catch (error) {
          status(errorMessage(error), true, feedback);
        } finally {
          state.lspBusy = false;
          renderLspServerList();
        }
      });
      removeBtn.disabled = anyBusy;
      actions.append(removeBtn);
    }
    if (runningHere) {
      const restartBtn = button("Restart", async () => {
        try {
          await invoke("lsp_restart_server", {
            worktreeId: state.worktree.id,
            serverId: server.id,
          });
          status(`Restarted ${server.id}.`, false, feedback);
          await refreshLspServers({ preserveStatus: true });
        } catch (error) {
          status(errorMessage(error), true, feedback);
        }
      });
      restartBtn.disabled = anyBusy;
      actions.append(restartBtn);
    }

    row.append(info, actions);
    frag.append(row);
  }
  const scrollTop = list.scrollTop;
  list.replaceChildren(frag);
  list.scrollTop = scrollTop;
}

function setupLspDialog() {
  $("open-lsp").addEventListener("click", () => void openLspDialog());
  $("refresh-lsp").addEventListener("click", () => void refreshLspServers());
  $("close-lsp").addEventListener("click", () => $("lsp-dialog").close());
  $("close-lsp-references").addEventListener("click", () => $("lsp-references-dialog").close());
}

function setup() {
  const terminal = setupTerminalPane();
  const shortcuts = setupShortcuts(() => layout.loadShortcuts(), changes => layout.saveShortcuts(changes));
  const layout = setupLayout(shortcuts.update, terminal);
  terminalApi = terminal;
  layoutApi = layout;
  if (!invoke) {
    status("Tauri runtime not detected.", true);
    return;
  }
  const settingsReady = layout.ready;
  setupCleanup(terminal);
  setupDebugConsole();
  setupLspDialog();
  setupViewerLspInteractions();
  setupCiFailureDialog();
  setupPushConfirmDialog();
  setupViewerSelection((location, path) => terminal.sendLocation(location, path, layout.showTerminal, state.worktree?.id ?? null));
  $("root-terminal").addEventListener("click", () => terminal.openHere(layout.showTerminal));
  $("root-editor").addEventListener("click", () => openRepositoryRoot({ editor: $("editor").value }));
  $("root-folder").addEventListener("click", () => openRepositoryRoot("file_manager"));
  void settingsReady.then(() => { $("open-shortcuts").disabled = false; });
  $("add-project").addEventListener("click", () =>
    changeProjects(() => invoke("add_project_via_dialog"), { cancelOnNull: true }));
  $("refresh").addEventListener("click", () => {
    refreshAllPullRequests();
    void refreshRepository(true);
  });
  $("refresh-pull-requests").addEventListener("click", () => refreshPullRequests());
  async function updateProjectPollInterval(valueOrNull) {
    const project = state.project;
    if (!state.githubEnabled || !project || state.savingProjectPoll) return;
    const key = normalizeProjectKey(project.repo.root_dir);
    if (!key) return;
    state.savingProjectPoll = true;
    renderPullRequests();
    try {
      await layout.saveGithub({ project_poll_intervals: { [key]: valueOrNull } });
    } catch (error) {
      reportPullRequestError(project.id, errorMessage(error));
    } finally {
      state.savingProjectPoll = false;
      renderPullRequests();
    }
  }
  $("pull-requests-poll-interval").addEventListener("change", event => {
    const raw = event.target.value.trim();
    if (raw === "") {
      void updateProjectPollInterval(null);
      return;
    }
    const parsed = Number(raw);
    if (!Number.isFinite(parsed)) {
      renderPullRequests();
      return;
    }
    const clamped = Math.min(60, Math.max(0, Math.round(parsed)));
    event.target.value = String(clamped);
    void updateProjectPollInterval(clamped);
  });
  $("pull-requests-poll-default").addEventListener("click", () => {
    void updateProjectPollInterval(null);
  });
  window.addEventListener("beforeunload", () => {
    stopAllPullRequestPolling();
    void flushDraftNow();
  });
  $("toggle-edit").addEventListener("click", toggleEditMode);
  $("save-file").addEventListener("click", () => void saveCurrentFile());
  $("discard-draft").addEventListener("click", () => void discardCurrentDraft());
  $("refresh-changes").addEventListener("click", refreshChangedFiles);
  $("refresh-project-tree").addEventListener("click", async () => {
    const projectId = state.project?.id;
    if (await refreshRepository() && state.project?.id === projectId) void loadProjectTree();
  });
  for (const id of ["scope", "base-ref", "target-ref"]) {
    $(id).addEventListener("change", () => {
      state.pullRequestRange = null;
      updateScopeControls();
      if (state.selection?.kind === "diff") clearViewer();
      void loadFiles();
    });
  }
  $("mark-all").addEventListener("click", () => {
    void saveViewed(diffArgs(), state.changes.filter(file => !file.viewed), true);
  });
  for (const mode of ["unified", "split"]) {
    $(mode).addEventListener("click", () => {
      state.diffMode = mode;
      if (state.document || state.allDiffs) renderViewer(Boolean(state.allDiffs));
    });
  }
  $("toggle-blame").addEventListener("click", () => {
    state.annotate = !state.annotate;
    renderViewer(true);
    void loadBlame();
  });
  for (const mode of ["source", "preview"]) {
    $("md-" + mode).addEventListener("click", () => {
      state.markdownMode = mode;
      renderViewer();
    });
  }
  $("open-editor").addEventListener("click", openEditor);
  $("editor").addEventListener("change", updateEditorButtons);
  $("view-all-diffs").addEventListener("click", toggleAllDiffs);
  $("collapse-all-diffs").addEventListener("click", () => setAllDiffsOpen(false));
  $("expand-all-diffs").addEventListener("click", () => setAllDiffsOpen(true));
  $("open-dir-editor").addEventListener("click", openDirInEditor);
  $("file-list").addEventListener("keydown", handleFileListKey);
  $("worktree-file-list").addEventListener("keydown", handleFileListKey);
  $("project-tree-list").addEventListener("keydown", handleFileListKey);
  $("find-file").addEventListener("click", () => openSearch("file"));
  $("find-text").addEventListener("click", () => openSearch("grep"));
  $("search-form").addEventListener("submit", search);
  $("close-search").addEventListener("click", () => $("search").close());
  $("search").addEventListener("close", () => {
    if (!$("search").open) ++state.searchRequest;
  });

  window.addEventListener("keydown", event => {
    if (event.key === "Escape" && !$("viewer-lsp-popover")?.hidden) {
      hideViewerLspPopover();
    }
    if (event.defaultPrevented || $("terminal-rename").open || $("settings-dialog").open || $("cleanup-confirm").open || $("lsp-dialog").open || $("lsp-references-dialog").open || $("ci-log-dialog").open) return;
    if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey
      && !document.querySelector("dialog[open]") && layout.isMaximized()
      && !event.target?.closest?.("input, textarea, select, [contenteditable], #panel-terminal, .terminal-pane")) {
      event.preventDefault();
      layout.clearMaximize();
      return;
    }
    if (shortcuts.handle(event)) return;
    const mac = /Mac/.test(navigator.platform);
    if (!event.isComposing && !document.querySelector("dialog[open]")
      && ((!mac && event.ctrlKey && !event.metaKey) || (mac && event.metaKey && !event.ctrlKey))
      && !event.altKey && !event.shiftKey && event.code === "KeyA") {
      const isExcluded = node => Boolean(
        node?.closest?.("input, textarea, select, [contenteditable], #panel-terminal, .terminal-pane"),
      );
      if (!isExcluded(event.target) && !isExcluded(document.activeElement)) {
        const target = $("viewer-content").querySelector(".code-grid, .markdown-preview");
        if (target) {
          event.preventDefault();
          const selection = window.getSelection();
          if (selection) {
            const range = document.createRange();
            range.selectNodeContents(target);
            selection.removeAllRanges();
            selection.addRange(range);
          }
          return;
        }
      }
    }
    const key = event.key.toLowerCase();
    const command = (event.ctrlKey || event.metaKey) && !event.altKey;
    if (command && ((!event.shiftKey && key === "p") || (event.shiftKey && key === "f"))) {
      event.preventDefault();
      openSearch(key === "p" ? "file" : "grep");
    } else if (!state.cleanup && event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && !$("search").open) {
      // Alt+digit can produce a different character on macOS keyboard layouts.
      const digit = /^Digit([0-9])$/.exec(event.code)?.[1];
      if (digit === "0") {
        if (state.project) {
          event.preventDefault();
          if (state.root?.projectId !== state.project.id) selectRoot(state.project.id);
        }
        return;
      }
      const worktree = digit ? state.worktrees[Number(digit) - 1] : null;
      if (worktree) {
        event.preventDefault();
        if (worktree.id !== state.worktree?.id) selectWorktree(worktree.id);
      }
    }
  });

  window.__TAURI__.app.getVersion()
    .then(version => { $("app-version").textContent = `v${version}`; })
    .catch(error => status(errorMessage(error), true));

  const webview = window.__TAURI__.webviewWindow.getCurrentWebviewWindow();
  const workspaceListener = webview.listen("nod:workspace-changed", ({ payload }) => {
    void settingsReady.then(() => refreshRepository(true, payload.select_project_id));
  }).catch(error => status(errorMessage(error), true));
  const diagnosticsListener = webview.listen("nod:lsp-diagnostics", ({ payload }) => {
    const key = draftKey(payload.worktree_id, payload.path);
    if (payload.diagnostics?.length) state.diagnostics.set(key, payload.diagnostics);
    else state.diagnostics.delete(key);
    renderDebugConsole();
    refreshActiveEditorDiagnostics();
    if (!state.editMode && state.selection?.kind === "file"
      && state.selection.args.worktreeId === payload.worktree_id
      && state.selection.path === payload.path) {
      renderViewer(true);
    }
  }).catch(error => status(errorMessage(error), true));
  const debugLogListener = webview.listen("nod:debug-log", ({ payload }) => {
    state.debugLogs.push(payload);
    if (state.debugLogs.length > 500) state.debugLogs.shift();
    renderDebugConsole();
  }).catch(error => status(errorMessage(error), true));
  const installProgressListener = webview.listen("nod:lsp-install-progress", ({ payload }) => {
    handleLspInstallProgress(payload);
  }).catch(error => status(errorMessage(error), true));
  const serverStatusListener = webview.listen("nod:lsp-server-status", ({ payload }) => {
    handleLspServerStatus(payload);
  }).catch(error => status(errorMessage(error), true));
  void Promise.all([
    settingsReady,
    workspaceListener,
    diagnosticsListener,
    debugLogListener,
    installProgressListener,
    serverStatusListener,
  ])
    .then(() => {
      void loadDebugLogs();
      void loadLspServersQuiet();
      return refreshRepository(true, null, { allPullRequests: true });
    });
}

setup();
