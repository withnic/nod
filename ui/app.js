"use strict";

const $ = id => document.getElementById(id);
const invoke = window.__TAURI__?.core.invoke;
const state = {
  worktrees: [],
  worktree: null,
  commits: null,
  tab: "changed",
  diffMode: "unified",
  changes: [],
  selection: null,
  document: null,
  history: [],
  historyIndex: -1,
  commitRequest: 0,
  listRequest: 0,
  viewRequest: 0,
  repoRequest: 0,
  searchRequest: 0,
  savingViewed: false,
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
  $("worktrees").replaceChildren(...state.worktrees.map((tree, index) => {
    const name = element("span", tree.branch, "worktree-name");
    const shortcut = index < 9 ? `Alt+${index + 1} · ` : "";
    const counts = element("small", `${shortcut}${tree.viewed_count}/${tree.dirty_count} viewed`);
    const progress = element("progress");
    progress.max = Math.max(1, tree.dirty_count);
    progress.value = tree.viewed_count;
    progress.setAttribute("aria-label", `${tree.branch} review progress`);
    const item = button(null, () => {
      if (tree.id !== state.worktree?.id) selectWorktree(tree.id);
    }, "worktree");
    item.title = tree.path;
    item.setAttribute("aria-pressed", String(tree.id === state.worktree?.id));
    item.append(name, counts, progress);
    return item;
  }));
}

async function refreshRepository(reload = false) {
  const request = ++state.repoRequest;
  if (reload) status("Refreshing repository…");
  try {
    const repo = await invoke("get_repo_context");
    if (request !== state.repoRequest) return;
    $("repo-path").textContent = repo.root_dir;
    $("repo-path").title = repo.root_dir;
    state.worktrees = repo.worktrees;
    updateHistoryButtons();
    const selected = state.worktrees.find(tree => tree.id === state.worktree?.id);
    if (!selected) {
      selectWorktree(state.worktrees[0]?.id);
    } else {
      state.worktree = selected;
      renderWorktrees();
      if (reload) {
        const selection = state.selection;
        void loadCommits(selected);
        void loadFiles();
        if (selection) void openFile(selection.kind, selection.path, selection.search, false);
      }
    }
    if (reload) status(state.worktree ? "" : "No worktrees found.");
  } catch (error) {
    if (request === state.repoRequest) status(errorMessage(error), true);
  }
}

function selectWorktree(id, scopeArgs = null) {
  const previousId = state.worktree?.id;
  state.worktree = state.worktrees.find(tree => tree.id === id) ?? null;
  state.commits = null;
  ++state.commitRequest;
  $("base-ref").replaceChildren();
  $("target-ref").replaceChildren();
  restoreScope(scopeArgs);
  renderWorktrees();
  clearViewer();
  void loadFiles();
  if (state.worktree) void loadCommits(state.worktree);
  if (previousId !== state.worktree?.id) {
    window.dispatchEvent(new CustomEvent("nod:worktree-changed", {
      detail: { worktree: state.worktree },
    }));
  }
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
  const worktreeId = state.worktree?.id;
  const isTree = state.tab === "all";
  const args = diffArgs();
  state.changes = [];
  $("mark-all").disabled = true;
  $("changed-count").textContent = "";
  $("changed-actions").hidden = isTree;
  $("all-tab").setAttribute("aria-pressed", String(isTree));
  $("changed-tab").setAttribute("aria-pressed", String(!isTree));

  if (!worktreeId || (!isTree && !args)) {
    note(list, worktreeId ? (state.commits ? "No commits available." : "Loading commits…") : "No worktrees.");
    return;
  }
  note(list, "Loading files…");
  try {
    if (isTree) {
      const entries = await invoke("list_worktree_tree", { worktreeId, dir: null });
      if (request === state.listRequest) renderTree(list, entries, worktreeId, request);
    } else {
      const files = await invoke("list_worktree_diff", args);
      if (request !== state.listRequest) return;
      state.changes = files;
      renderChanges(args);
    }
  } catch (error) {
    if (request === state.listRequest) note(list, errorMessage(error));
  }
}

function renderChanges(args) {
  const list = $("file-list");
  const files = state.changes;
  const viewedCount = files.filter(file => file.viewed).length;
  $("changed-count").textContent = `${viewedCount}/${files.length} viewed`;
  $("mark-all").disabled = state.savingViewed || viewedCount === files.length;
  if (!files.length) {
    note(list, "No changed files in this scope.");
    return;
  }
  const fragment = document.createDocumentFragment();
  for (const file of files) {
    const row = element("div", null, "file-row");
    const checkbox = element("input");
    checkbox.type = "checkbox";
    checkbox.checked = file.viewed;
    checkbox.disabled = state.savingViewed;
    checkbox.setAttribute("aria-label", `Viewed: ${file.path}`);
    checkbox.addEventListener("change", () => saveViewed(args, [file], checkbox.checked));
    const item = fileButton("diff", file.path, file.path);
    item.title = file.old_path ? `${file.old_path} → ${file.path}` : file.path;
    row.append(checkbox, element("span", file.status, "badge"), item,
      element("small", file.is_binary ? "binary" : `+${file.additions} −${file.deletions}`));
    fragment.append(row);
  }
  list.replaceChildren(fragment);
  updateFileSelection();
}

async function saveViewed(args, files, viewed) {
  if (state.savingViewed || !args) return;
  state.savingViewed = true;
  const request = state.listRequest;
  $("mark-all").disabled = true;
  for (const checkbox of $("file-list").querySelectorAll('input[type="checkbox"]')) {
    checkbox.disabled = true;
  }
  try {
    for (const file of files) {
      await invoke("set_file_viewed", {
        worktreeId: args.worktreeId,
        scope: args.scope,
        targetRef: viewedTarget(args),
        path: file.path,
        contentHash: file.content_hash,
        viewed,
      });
    }
    status("");
  } catch (error) {
    status(errorMessage(error), true);
  } finally {
    state.savingViewed = false;
    if (request === state.listRequest) void loadFiles();
    else if (state.tab === "changed" && diffArgs() && state.changes.length) renderChanges(diffArgs());
    void refreshRepository();
  }
}

function fileButton(kind, path, label, className) {
  const item = button(label, () => openFile(kind, path), className);
  item.dataset.path = path;
  item.dataset.kind = kind;
  item.title = path;
  return item;
}

function updateFileSelection() {
  for (const item of $("file-list").querySelectorAll("button[data-path]")) {
    const current = item.dataset.kind === state.selection?.kind && item.dataset.path === state.selection.path;
    item.setAttribute("aria-current", String(current));
  }
}

function renderTree(container, entries, worktreeId, request) {
  if (!entries.length) {
    note(container, "Empty directory.");
    return;
  }
  const fragment = document.createDocumentFragment();
  for (const entry of entries) {
    if (!entry.is_dir) {
      fragment.append(fileButton("file", entry.path, entry.name, "tree-file"));
      continue;
    }
    const directory = element("details", null, "directory");
    const children = element("div");
    directory.append(element("summary", entry.name), children);
    let requested = false;
    directory.addEventListener("toggle", async () => {
      if (!directory.open || requested) return;
      requested = true;
      note(children, "Loading directory…");
      try {
        const descendants = await invoke("list_worktree_tree", { worktreeId, dir: entry.path });
        if (request === state.listRequest) renderTree(children, descendants, worktreeId, request);
      } catch (error) {
        requested = false;
        note(children, errorMessage(error));
      }
    });
    fragment.append(directory);
  }
  container.replaceChildren(fragment);
  updateFileSelection();
}

function clearViewer() {
  ++state.viewRequest;
  state.selection = null;
  state.document = null;
  renderViewer();
  updateFileSelection();
}

function updateHistoryButtons() {
  const available = location => state.worktrees.some(tree => tree.id === location.args.worktreeId);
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
    if (!state.worktrees.some(tree => tree.id === worktreeId)) continue;
    state.historyIndex = index;
    updateHistoryButtons();
    if (state.worktree?.id !== worktreeId) {
      selectWorktree(worktreeId, location.args);
    } else if (location.kind === "diff") {
      restoreScope(location.args);
      if (state.tab === "changed") void loadFiles();
    }
    void openFile(location.kind, location.path, location.search, false);
    return;
  }
}

async function openFile(kind, path, search = null, record = true) {
  const args = kind === "diff" ? diffArgs() : { worktreeId: state.worktree?.id };
  if (!args?.worktreeId) return;
  const request = ++state.viewRequest;
  const listRequest = state.listRequest;
  state.selection = { kind, path, search };
  if (record) rememberFile({ kind, path, search, args });
  state.document = null;
  renderViewer();
  updateFileSelection();
  try {
    const result = kind === "diff"
      ? await invoke("get_diff_file_detail", { ...args, path })
      : await invoke("read_worktree_file", { ...args, path });
    if (request !== state.viewRequest) return;
    state.document = result;
    if (kind === "diff" && listRequest === state.listRequest && state.tab === "changed") {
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
  } catch (error) {
    if (request === state.viewRequest) note($("viewer-content"), errorMessage(error));
  }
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

function gutter(number) {
  return element("span", number, "line-number");
}

function renderPatch(grid, patch, split) {
  let oldLine = 0;
  let newLine = 0;
  let oldRemaining = 0;
  let newRemaining = 0;
  const deletions = [];
  const additions = [];
  const notes = [];
  if (split) {
    grid.append(element("span", "Before", "split-heading"), element("span", "After", "split-heading"));
  }
  function splitCell(entry, style) {
    grid.append(gutter(entry?.number), code(entry?.text ?? "", entry ? style : ""));
  }
  function flushSplit() {
    for (let index = 0; index < Math.max(deletions.length, additions.length); index++) {
      splitCell(deletions[index], "remove");
      splitCell(additions[index], "add");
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
        grid.append(gutter(before), gutter(after), code(line, prefix === "+" ? "add" : prefix === "-" ? "remove" : ""));
      } else if (prefix === "-") {
        deletions.push({ number: before, text });
      } else if (prefix === "+") {
        additions.push({ number: after, text });
      } else {
        flushSplit();
        splitCell({ number: before, text }, "");
        splitCell({ number: after, text }, "");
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

function renderViewer() {
  const selection = state.selection;
  const result = state.document;
  const content = $("viewer-content");
  const isDiff = selection?.kind === "diff";
  const split = isDiff && state.diffMode === "split";
  $("viewer-path").textContent = selection?.path ?? "Review";
  $("viewer-path").title = selection?.path ?? "";
  $("open-editor").disabled = !selection || !result;
  $("diff-modes").hidden = !isDiff;
  $("split").setAttribute("aria-pressed", String(split));
  $("unified").setAttribute("aria-pressed", String(!split));
  const warning = $("warning");
  warning.hidden = true;
  if (!result) {
    note(content, selection ? "Loading preview…" : "Select a file to review.");
    return;
  }
  if (isDiff ? result.summary.is_binary : result.is_binary) {
    warning.textContent = "Binary file · text preview unavailable.";
    warning.hidden = false;
    content.replaceChildren();
    return;
  }

  let patch = result.unified_diff;
  let splitTruncated = false;
  if (split) {
    const bytes = new TextEncoder().encode(patch);
    const limit = 1024 * 1024;
    if (bytes.length > limit) {
      patch = new TextDecoder().decode(bytes.subarray(0, limit), { stream: true });
      splitTruncated = true;
    }
  }
  if (result.truncated || splitTruncated) {
    warning.textContent = isDiff
      ? "Preview truncated · 2 MB unified diff limit, 1 MB split preview limit."
      : "Preview truncated · 2 MB file limit.";
    warning.hidden = false;
  }

  const grid = element("div", null, `code-grid ${isDiff ? state.diffMode : "file"}`);
  let matchLine;
  if (isDiff) {
    renderPatch(grid, patch, split);
  } else {
    lines(result.content).forEach((text, index) => {
      const number = index + 1;
      const matched = number === selection.search?.line;
      const ranges = matched && text.startsWith(selection.search.snippet)
        ? selection.search.ranges : [];
      const cell = code(ranges.length ? "" : text, matched ? "match-line" : "", result.language !== "text");
      if (ranges.length) appendSearchHighlights(cell, text, ranges);
      grid.append(gutter(number), cell);
      if (matched) matchLine = cell;
    });
  }
  content.replaceChildren(grid);
  content.scrollTop = 0;
  content.scrollLeft = 0;
  matchLine?.scrollIntoView({ block: "center", inline: "nearest" });
}

async function openEditor() {
  const { worktree, selection } = state;
  if (!worktree || !selection) return;
  try {
    await invoke("open_in_external_editor", {
      worktreeId: worktree.id,
      path: selection.path,
      editor: $("editor").value,
    });
    status("");
  } catch (error) {
    status(errorMessage(error), true);
  }
}

let searchMode = "file";

function openSearch(mode) {
  if (!state.worktree) return;
  ++state.searchRequest;
  searchMode = mode;
  $("search-title").textContent = mode === "file" ? "Find file" : "Find in files";
  $("search-worktree").replaceChildren(
    option(`Current worktree · ${state.worktree.branch}`, state.worktree.id),
    option("All worktrees", "all"),
  );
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
  };
  try {
    const matches = await invoke("search_worktrees", { query });
    if (request !== state.searchRequest || !$("search").open) return;
    status(matches.length ? `${matches.length} results` : "No results.", false, feedback);
    results.replaceChildren(...matches.map(match => {
      const line = match.line == null ? "" : `:${match.line}:${match.column}`;
      const hit = button(null, () => {
        $("search").close();
        if (state.worktree?.id !== match.worktree_id) selectWorktree(match.worktree_id);
        const search = match.line == null ? null : {
          line: match.line, snippet: match.line_text, ranges: match.match_ranges,
        };
        void openFile("file", match.path, search);
      }, "search-hit");
      const label = element("span", `${match.worktree_name} / `);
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

function terminalSgr(tab, parameters) {
  if (!/^[\d;]*$/.test(parameters)) return;
  const codes = parameters.split(";").map(Number);
  for (let index = 0; index < codes.length; index++) {
    const code = codes[index];
    if (code === 0) {
      tab.bold = false;
      tab.foreground = tab.background = null;
    } else if (code === 1 || code === 22) {
      tab.bold = code === 1;
    } else if ((code >= 30 && code <= 37) || code === 39) {
      tab.foreground = code === 39 ? null : code - 30;
    } else if ((code >= 40 && code <= 47) || code === 49) {
      tab.background = code === 49 ? null : code - 40;
    } else if (code === 38 || code === 48 || code === 58) {
      // Consume extended color operands without treating them as independent SGR codes.
      const mode = codes[++index];
      if (mode !== 2 && mode !== 5) break;
      index += mode === 2 ? 3 : 1;
    }
  }
}

function renderTerminalOutput(tab, text) {
  let plain = "";
  function flush() {
    if (!plain) return;
    const classes = ["terminal-text"];
    if (tab.bold) classes.push("terminal-bold");
    if (tab.foreground !== null) classes.push("terminal-fg-" + tab.foreground);
    if (tab.background !== null) classes.push("terminal-bg-" + tab.background);
    const style = classes.join(" ");
    const last = tab.output.lastElementChild;
    if (last?.className === style && last.textContent.length + plain.length <= 8192) {
      last.firstChild.appendData(plain);
    } else {
      tab.output.append(element("span", plain, style));
    }
    tab.outputLength += plain.length;
    plain = "";
  }

  // Keep incomplete control sequences in the tab's parser state across chunks.
  for (const char of text) {
    if (tab.escape === "string" || tab.escape === "string-escape") {
      if (char === "\x07" || char === "\x9c" || (tab.escape === "string-escape" && char === "\\")) {
        tab.escape = "";
      } else {
        tab.escape = char === "\x1b" ? "string-escape" : "string";
      }
    } else if (char === "\x1b") {
      flush();
      tab.escape = "escape";
    } else if (tab.escape === "escape" && "[]PX^_".includes(char)) {
      tab.escape = char === "[" ? "csi" : "string";
      tab.parameters = "";
    } else if (tab.escape === "escape") {
      if (!(char >= " " && char <= "/")) tab.escape = "";
    } else if (tab.escape === "csi") {
      if (char >= "@" && char <= "~") {
        if (char === "m" && tab.parameters !== null) terminalSgr(tab, tab.parameters);
        tab.escape = "";
      } else if (char >= " " && char <= "?" && tab.parameters !== null) {
        tab.parameters = tab.parameters.length < 128 ? tab.parameters + char : null;
      }
    } else if (char === "\x9b" || char === "\x9d") {
      flush();
      tab.escape = char === "\x9b" ? "csi" : "string";
      tab.parameters = "";
    } else if (char === "\n" || char === "\t" || (char >= " " && !(char >= "\x7f" && char <= "\x9f"))) {
      plain += char;
    }
  }
  flush();

  // Bound both the amount of retained text and the number of colored DOM runs.
  while (tab.outputLength > 256 * 1024 || tab.output.childElementCount > 4096) {
    const first = tab.output.firstElementChild;
    tab.outputLength -= first.textContent.length;
    first.remove();
  }
  tab.output.scrollTop = tab.output.scrollHeight;
}

function setupTerminalPane() {
  const pane = $("terminal-pane");
  const handle = $("terminal-resize");
  const toggle = $("terminal-toggle");
  const newTab = $("terminal-new");
  const tabList = $("terminal-tabs");
  const viewport = $("terminal-content");
  const input = $("terminal-input");
  const feedback = $("terminal-status");
  const encoder = new TextEncoder();
  const tabs = [];
  let active = null;
  let nextTab = 0;

  function dimensions() {
    const cell = $("terminal-cell").getBoundingClientRect();
    const clamp = count => Math.max(1, Math.min(1000, Math.floor(count)));
    return {
      cols: clamp((active?.output.clientWidth || viewport.clientWidth) / (cell.width / 10 || 8)),
      rows: clamp(viewport.clientHeight / (cell.height || 18)),
    };
  }

  function updateControls(focus = false) {
    newTab.disabled = !invoke || !state.worktree;
    input.disabled = active?.phase !== "running";
    for (const tab of tabs) {
      tab.select.setAttribute("aria-pressed", String(tab === active));
      tab.output.hidden = tab !== active;
      tab.close.disabled = tab.phase === "closing";
    }
    const message = active?.message || (!active
      ? (state.worktree ? "Open a terminal tab for the selected worktree." : "Select a worktree to open a terminal.")
      : "");
    status(message, active?.isError ?? false, feedback);
    if (focus && !pane.hidden) {
      if (active) active.output.scrollTop = active.output.scrollHeight;
      if (!input.disabled) input.focus({ preventScroll: true });
      else if (active) active.select.focus({ preventScroll: true });
      else if (!newTab.disabled) newTab.focus({ preventScroll: true });
      else toggle.focus({ preventScroll: true });
    }
  }

  function selectTab(tab) {
    if (active !== tab) input.value = "";
    active = tab;
    updateControls(true);
  }

  function tabStatus(tab, message, isError = false) {
    tab.message = message;
    tab.isError = isError;
    if (tab === active) updateControls();
  }

  async function unlistenTab(tab) {
    await Promise.allSettled(tab.unlisten.splice(0).map(async unlisten => unlisten()));
  }

  function endTab(tab) {
    if (tab.phase === "closing" || tab.phase === "ended") return;
    tab.phase = "ended";
    renderTerminalOutput(tab, tab.decoder.decode());
    void unlistenTab(tab);
    tabStatus(tab, "Shell exited.");
  }

  function reportOperationError(tab, error) {
    if (tab.phase !== "running") return;
    if (error?.kind === "NotFound") endTab(tab);
    else tabStatus(tab, errorMessage(error), true);
  }

  async function listenTab(tab, name, callback) {
    const unlisten = await window.__TAURI__.event.listen(name, event => {
      if (tab.phase === "starting" || tab.phase === "running") callback(event.payload);
    });
    if (tab.phase === "starting" || tab.phase === "running") tab.unlisten.push(unlisten);
    else await unlisten();
  }

  async function startTab(tab, worktreeId) {
    try {
      tab.sessionId = await invoke("pty_spawn", { worktreeId, ...tab.size });
      if (tab.phase === "closing") return;
      // Register both listeners together and wait for both before finalizing startup.
      const listeners = await Promise.allSettled([
        listenTab(tab, "pty-output://" + tab.sessionId,
          bytes => renderTerminalOutput(tab, tab.decoder.decode(Uint8Array.from(bytes), { stream: true }))),
        listenTab(tab, "pty-exit://" + tab.sessionId, () => endTab(tab)),
      ]);
      if (tab.phase !== "starting") return;
      const failure = listeners.find(result => result.status === "rejected");
      if (failure) throw failure.reason;
      tab.phase = "running";
      tabStatus(tab, "");
      if (active === tab && document.activeElement === tab.select) updateControls(true);
      void resizeTab(tab);
    } catch (error) {
      if (tab.phase === "closing") return;
      tab.phase = "ended";
      await unlistenTab(tab);
      tabStatus(tab, errorMessage(error), true);
      if (tab.sessionId) {
        try {
          await invoke("pty_close", { sessionId: tab.sessionId });
          tab.sessionId = null;
        } catch (closeError) {
          tabStatus(tab, errorMessage(closeError), true);
        }
      }
    }
  }

  async function closeTab(tab) {
    if (tab.phase === "closing") return;
    tab.phase = "closing";
    const cleanup = unlistenTab(tab);
    tabStatus(tab, "Closing shell…");
    updateControls();
    await Promise.all([tab.starting, cleanup]);
    try {
      if (tab.sessionId) await invoke("pty_close", { sessionId: tab.sessionId });
    } catch (error) {
      tab.phase = "ended";
      tabStatus(tab, errorMessage(error), true);
      updateControls();
      return;
    }
    const index = tabs.indexOf(tab);
    tabs.splice(index, 1);
    tab.select.parentElement.remove();
    observer.unobserve(tab.output);
    tab.output.remove();
    if (active === tab) selectTab(tabs[index] ?? tabs.at(-1) ?? null);
    else updateControls();
  }

  function openTab() {
    const worktree = state.worktree;
    if (newTab.disabled || !worktree) return;
    nextTab++;
    const label = worktree.branch + " · " + nextTab;
    const output = element("div", null, "terminal-output");
    output.setAttribute("role", "region");
    output.setAttribute("aria-label", label + " shell output");
    const tab = {
      output,
      phase: "starting",
      message: "Starting shell…",
      size: dimensions(),
      decoder: new TextDecoder("utf-8"),
      escape: "",
      parameters: "",
      bold: false,
      foreground: null,
      background: null,
      outputLength: 0,
      unlisten: [],
      writes: Promise.resolve(),
    };
    tab.select = button(label, () => selectTab(tab));
    tab.select.title = worktree.path;
    tab.close = button("×", () => void closeTab(tab));
    tab.close.setAttribute("aria-label", "Close " + label);
    const controls = element("div", null, "terminal-tab");
    controls.append(tab.select, tab.close);
    tabList.append(controls);
    viewport.prepend(output);
    observer.observe(output);
    tabs.push(tab);
    selectTab(tab);
    controls.scrollIntoView({ block: "nearest", inline: "nearest" });
    tab.starting = startTab(tab, worktree.id);
  }

  async function resizeTab(tab) {
    if (tab.resizing || tab.phase !== "running" || pane.hidden) return;
    tab.resizing = true;
    try {
      // Serialize resizes so a slow IPC cannot overwrite a newer size.
      while (tab.phase === "running" && !pane.hidden) {
        const size = dimensions();
        if (size.cols === tab.size.cols && size.rows === tab.size.rows) break;
        await invoke("pty_resize", { sessionId: tab.sessionId, ...size });
        tab.size = size;
      }
    } catch (error) {
      reportOperationError(tab, error);
    } finally {
      tab.resizing = false;
    }
  }

  function sendInput(text) {
    const tab = active;
    if (tab?.phase !== "running" || !text) return;
    const data = Array.from(encoder.encode(text));
    tab.writes = tab.writes.then(async () => {
      if (tab.phase === "running") await invoke("pty_write", { sessionId: tab.sessionId, data });
    }).catch(error => reportOperationError(tab, error));
  }

  const keys = new Map([
    ["Enter", "\r"], ["Backspace", "\x7f"],
    ["ArrowUp", "\x1b[A"], ["ArrowDown", "\x1b[B"], ["ArrowRight", "\x1b[C"], ["ArrowLeft", "\x1b[D"],
  ]);
  input.addEventListener("keydown", event => {
    if (event.isComposing || event.keyCode === 229 || event.metaKey || event.altKey) return;
    const key = event.key.toLowerCase();
    const text = event.ctrlKey
      ? (key === "c" ? "\x03" : key === "d" ? "\x04" : undefined)
      : keys.get(event.key);
    if (text === undefined) return;
    event.preventDefault();
    sendInput(text);
  });
  function flushInput() {
    sendInput(input.value.replace(/\r?\n/g, "\r"));
    input.value = "";
  }
  input.addEventListener("input", event => {
    if (!event.isComposing) flushInput();
  });
  input.addEventListener("compositionend", flushInput);
  viewport.addEventListener("click", () => {
    if (!input.disabled && !window.getSelection()?.toString()) input.focus({ preventScroll: true });
  });
  newTab.addEventListener("click", openTab);
  window.addEventListener("nod:worktree-changed", () => updateControls());
  const observer = new ResizeObserver(() => {
    for (const tab of tabs) void resizeTab(tab);
  });
  observer.observe(viewport);
  updateControls();

  function setHeight(height) {
    const workspaceHeight = $("workspace").clientHeight;
    const maximum = Math.max(0, workspaceHeight - 150);
    const minimum = Math.min(80, maximum);
    const size = Math.round(Math.min(maximum, Math.max(minimum, height)));
    pane.style.height = `${size}px`;
    handle.setAttribute("aria-valuemin", String(minimum));
    handle.setAttribute("aria-valuemax", String(maximum));
    handle.setAttribute("aria-valuenow", String(size));
  }

  toggle.addEventListener("click", () => {
    pane.hidden = !pane.hidden;
    toggle.setAttribute("aria-expanded", String(!pane.hidden));
    if (pane.hidden) {
      toggle.focus();
    } else {
      setHeight(parseFloat(pane.style.height) || $("workspace").clientHeight * .35);
      if (!tabs.length && !newTab.disabled) openTab();
      else updateControls(true);
    }
  });
  let drag;
  handle.addEventListener("pointerdown", event => {
    if (event.button !== 0) return;
    drag = { pointerId: event.pointerId, y: event.clientY, height: pane.offsetHeight };
    handle.setPointerCapture(event.pointerId);
  });
  handle.addEventListener("pointermove", event => {
    if (drag?.pointerId === event.pointerId) setHeight(drag.height + drag.y - event.clientY);
  });
  handle.addEventListener("lostpointercapture", event => {
    if (drag?.pointerId === event.pointerId) drag = null;
  });
  handle.addEventListener("keydown", event => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    setHeight(pane.offsetHeight + (event.key === "ArrowUp" ? 16 : -16));
  });
  window.addEventListener("resize", () => {
    if (!pane.hidden) setHeight(pane.offsetHeight);
  });
}

function setupHistoryShortcuts() {
  const defaults = { back: "Alt+ArrowLeft", forward: "Alt+ArrowRight" };
  const storageKey = "nod.historyShortcuts";
  const dialog = $("shortcuts");
  const feedback = $("shortcut-status");
  const instructions = "Select a shortcut, then press a new key combination.";
  let shortcuts = { ...defaults };
  let recording = null;

  try {
    const saved = JSON.parse(localStorage.getItem(storageKey));
    if (typeof saved?.back === "string" && typeof saved?.forward === "string") shortcuts = saved;
  } catch {
    // Storage may be unavailable. Keep the defaults for this window.
  }

  function render() {
    for (const direction of ["back", "forward"]) {
      const label = shortcuts[direction].replace(/Arrow(Left|Right)/, (_, key) => key === "Left" ? "←" : "→")
        .replace(/(Key|Digit)([A-Z0-9])$/, "$2");
      const action = direction === "back" ? "Back" : "Forward";
      const control = $(`history-${direction}`);
      control.title = `${action} (${label})`;
      control.setAttribute("aria-keyshortcuts", shortcuts[direction].replace(/(Key|Digit)([A-Z0-9])$/, "$2"));
      $(`bind-${direction}`).textContent = recording === direction ? "Press keys…" : label;
    }
  }

  function save() {
    try {
      localStorage.setItem(storageKey, JSON.stringify(shortcuts));
      status(instructions, false, feedback);
    } catch {
      status("Shortcut updated for this window. Settings could not be saved.", true, feedback);
    }
    render();
  }

  $("open-shortcuts").addEventListener("click", () => dialog.showModal());
  $("close-shortcuts").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    recording = null;
    status(instructions, false, feedback);
    render();
  });
  $("reset-shortcuts").addEventListener("click", () => {
    shortcuts = { ...defaults };
    recording = null;
    save();
  });
  for (const [direction, step] of [["back", -1], ["forward", 1]]) {
    $(`history-${direction}`).addEventListener("click", () => navigateHistory(step));
    $(`bind-${direction}`).addEventListener("click", () => {
      recording = direction;
      status("Press a key with Ctrl, Alt or Meta. Esc cancels.", false, feedback);
      render();
    });
  }

  render();
  return event => {
    if (event.isComposing || event.repeat) return false;
    const { ctrlKey, altKey, metaKey, shiftKey, code } = event;
    const combo = [
      ctrlKey && "Control", altKey && "Alt", shiftKey && "Shift", metaKey && "Meta", code,
    ].filter(Boolean).join("+");
    if (dialog.open) {
      if (!recording || code === "Tab") return true;
      event.preventDefault();
      if (code === "Escape") {
        recording = null;
        status(instructions, false, feedback);
        render();
      } else if (/^(Key[A-Z]|Digit[0-9]|Arrow(Left|Right|Up|Down)|F([1-9]|1[0-2]))$/.test(code)
        && (ctrlKey || altKey || metaKey)) {
        const searchConflict = (ctrlKey || metaKey) && !altKey
          && ((!shiftKey && code === "KeyP") || (shiftKey && code === "KeyF"));
        const worktreeConflict = altKey && !ctrlKey && !metaKey && !shiftKey && /^Digit[1-9]$/.test(code);
        const other = recording === "back" ? "forward" : "back";
        if (searchConflict || worktreeConflict || shortcuts[other] === combo) {
          status("That shortcut is already in use. Press a different combination.", true, feedback);
        } else {
          shortcuts[recording] = combo;
          recording = null;
          save();
        }
      }
      return true;
    }

    if ($("search").open || event.target?.closest?.("input, textarea, select, [contenteditable]")) return false;
    const step = combo === shortcuts.back ? -1 : combo === shortcuts.forward ? 1 : 0;
    if (!step) return false;
    event.preventDefault();
    navigateHistory(step);
    return true;
  };
}

function setup() {
  setupTerminalPane();
  if (!invoke) {
    status("Tauri runtime not detected.", true);
    return;
  }
  $("refresh").addEventListener("click", () => refreshRepository(true));
  for (const id of ["scope", "base-ref", "target-ref"]) {
    $(id).addEventListener("change", () => {
      updateScopeControls();
      if (state.selection?.kind === "diff") clearViewer();
      if (state.tab === "changed") void loadFiles();
    });
  }
  for (const tab of ["changed", "all"]) {
    $(`${tab}-tab`).addEventListener("click", () => {
      if (state.tab === tab) return;
      state.tab = tab;
      void loadFiles();
    });
  }
  $("mark-all").addEventListener("click", () => {
    void saveViewed(diffArgs(), state.changes.filter(file => !file.viewed), true);
  });
  for (const mode of ["unified", "split"]) {
    $(mode).addEventListener("click", () => {
      state.diffMode = mode;
      if (state.document) renderViewer();
    });
  }
  $("open-editor").addEventListener("click", openEditor);
  $("find-file").addEventListener("click", () => openSearch("file"));
  $("find-text").addEventListener("click", () => openSearch("grep"));
  $("search-form").addEventListener("submit", search);
  $("close-search").addEventListener("click", () => $("search").close());
  $("search").addEventListener("close", () => {
    if (!$("search").open) ++state.searchRequest;
  });

  const handleHistoryShortcut = setupHistoryShortcuts();
  window.addEventListener("keydown", event => {
    if (handleHistoryShortcut(event)) return;
    const key = event.key.toLowerCase();
    const command = (event.ctrlKey || event.metaKey) && !event.altKey;
    if (command && ((!event.shiftKey && key === "p") || (event.shiftKey && key === "f"))) {
      event.preventDefault();
      openSearch(key === "p" ? "file" : "grep");
    } else if (event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && !$("search").open) {
      // Alt+digit can produce a different character on macOS keyboard layouts.
      const digit = /^Digit([1-9])$/.exec(event.code)?.[1];
      const worktree = state.worktrees[Number(digit) - 1];
      if (worktree) {
        event.preventDefault();
        if (worktree.id !== state.worktree?.id) selectWorktree(worktree.id);
      }
    }
  });

  void refreshRepository(true);
}

setup();
