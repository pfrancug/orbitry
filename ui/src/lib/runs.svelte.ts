import { fetchRuns, startInstall as requestInstall, startRun, stopAllRuns, stopRun } from "./api";
import { applyAppAutostartReport, dash, startBlockReason } from "./dashboard.svelte";
import { groupNameFor } from "./format";
import { loadRecent, rememberRecent } from "./recent";
import type { AppWarning, ProjectPart, RepoGroup, Run } from "./types";


export const runState = $state({
  runs: [] as Run[],
  warnings: [] as AppWarning[],
  selectedId: null as string | null,
  selectedPartId: null as string | null,
  selectedScript: null as string | null,
  panelOpen: false,
  error: null as string | null,
  pending: {} as Record<string, boolean>,
  stoppingAll: false,
  /** Finished (or explicitly opened) log tabs the user has not closed yet. */
  pinnedLogIds: [] as string[],
});

function keyOf(partId: string, script: string): string {
  return `${partId}::${script}`;
}

export function upsertRun(run: Run) {
  const index = runState.runs.findIndex((item) => item.id === run.id);
  if (index >= 0) runState.runs[index] = run;
  else runState.runs = [run, ...runState.runs];
}

export async function refreshRuns() {
  const { runs, warnings, appAutostart } = await fetchRuns();
  runState.runs = runs;
  runState.warnings = warnings ?? [];
  applyAppAutostartReport(appAutostart);
  rememberRunningRuns(runs);
}

/** Run ids already stamped into the recent list by polling, so a still-running
 * script is remembered once (at its launch) instead of on every poll, and a
 * user-cleared recent entry is not resurrected while the run keeps going. */
const rememberedRunIds = new Set<string>();

function rememberRunningRuns(runs: Run[]) {
  const present = new Set(runs.map((run) => run.id));
  for (const id of rememberedRunIds) {
    if (!present.has(id)) rememberedRunIds.delete(id);
  }
  // Oldest launch first, so the newest one ends up at the front of the list.
  const running = runs
    .filter((run) => run.status === "running")
    .sort((a, b) => a.startedAt - b.startedAt);
  for (const run of running) {
    if (rememberedRunIds.has(run.id)) continue;
    rememberedRunIds.add(run.id);
    const existing = loadRecent().find(
      (item) => item.partId === run.partId && item.script === run.script,
    );
    // Already stamped at this launch (e.g. the UI start path just did it).
    if (existing && existing.at >= run.startedAt) continue;
    rememberRecent(
      {
        partId: run.partId,
        partName: run.partName || run.partId,
        groupName: groupNameFor(run.partId, dash.groups),
        script: run.script,
      },
      run.startedAt,
    );
  }
}

export function runningFor(partId: string, script?: string | null): Run | undefined {
  return runState.runs.find(
    (run) =>
      run.status === "running" &&
      run.partId === partId &&
      (script == null || run.script === script),
  );
}

export function latestRun(partId: string, script?: string | null): Run | undefined {
  return runState.runs.find(
    (run) => run.partId === partId && (script == null || run.script === script),
  );
}

export function closePanel() {
  runState.panelOpen = false;
  runState.selectedPartId = null;
  runState.selectedScript = null;
}

export function setPanelOpen(open: boolean) {
  if (open) {
    if (runState.selectedPartId) runState.panelOpen = true;
    return;
  }
  closePanel();
}

export function selectPart(partId: string, script?: string, openPanel = true) {
  runState.selectedPartId = partId;
  if (script) {
    runState.selectedScript = script;
  } else if (!runState.selectedScript) {
    const live = runningFor(partId);
    runState.selectedScript = live?.script ?? null;
  }
  const run =
    runningFor(partId, runState.selectedScript) ?? latestRun(partId, runState.selectedScript);
  runState.selectedId = run?.id ?? null;
  if (openPanel) runState.panelOpen = true;
}

/** Select an app, or close the panel if this app is already selected and open. */
export function togglePart(partId: string, script?: string) {
  const samePart = runState.selectedPartId === partId;
  const sameScript = !script || script === runState.selectedScript;
  if (samePart && sameScript && runState.panelOpen) {
    closePanel();
    return;
  }
  selectPart(partId, script, true);
}

export function restoreSelection(_parts: ProjectPart[]) {
  // 0.9.0: do not restore a previous panel or selection.
  void _parts;
}

export function openRun(id: string, openPanel = true) {
  const run = runState.runs.find((item) => item.id === id);
  runState.selectedId = id;
  if (run) {
    runState.selectedPartId = run.partId;
    runState.selectedScript = run.script;
  }
  if (openPanel) runState.panelOpen = true;
  pinLogTab(id);
}

/** Keep a finished run visible as a closable Logs tab. */
export function pinLogTab(id: string) {
  if (!id) return;
  if (!runState.pinnedLogIds.includes(id)) {
    runState.pinnedLogIds = [...runState.pinnedLogIds, id];
  }
}

export function closeLogTab(id: string) {
  runState.pinnedLogIds = runState.pinnedLogIds.filter((item) => item !== id);
  if (runState.selectedId === id) {
    const remaining = logTabRuns();
    runState.selectedId = remaining[0]?.id ?? null;
  }
}

/** Running tabs plus any pinned finished tabs that still exist. */
export function logTabRuns(): Run[] {
  const running = runState.runs.filter((run) => run.status === "running");
  const pinned = runState.pinnedLogIds
    .map((id) => runState.runs.find((run) => run.id === id))
    .filter((run): run is Run => Boolean(run) && run.status !== "running");
  const seen = new Set<string>();
  const tabs: Run[] = [];
  for (const run of [...running, ...pinned]) {
    if (seen.has(run.id)) continue;
    seen.add(run.id);
    tabs.push(run);
  }
  return tabs;
}

export function isPending(partId: string, script: string): boolean {
  return Boolean(runState.pending[keyOf(partId, script)]);
}

async function withPending(partId: string, script: string, work: () => Promise<void>) {
  const key = keyOf(partId, script);
  if (runState.pending[key]) return;
  runState.pending[key] = true;
  runState.error = null;
  try {
    await work();
  } catch (err: unknown) {
    runState.error = err instanceof Error ? err.message : "Could not update the process.";
  } finally {
    delete runState.pending[key];
  }
}

function remember(partId: string, script: string, groups: RepoGroup[]) {
  const partName =
    groups.flatMap((group) => group.parts).find((part) => part.id === partId)?.name ?? partId;
  rememberRecent({
    partId,
    partName,
    groupName: groupNameFor(partId, groups),
    script,
  });
}

export async function toggleScript(partId: string, script: string, groups: RepoGroup[] = []) {
  const existing = runningFor(partId, script);
  if (!existing) {
    const blocked = startBlockReason(partId, script);
    if (blocked) {
      runState.error = blocked;
      return;
    }
  }
  await withPending(partId, script, async () => {
    if (existing) {
      const run = await stopRun(existing.id, { partId, script });
      upsertRun(run);
      selectPart(partId, script, runState.panelOpen);
    } else {
      const run = await startRun(partId, script);
      upsertRun(run);
      remember(partId, script, groups);
      selectPart(partId, script, runState.panelOpen);
      openRun(run.id, runState.panelOpen);
    }
  });
}

export async function startInstall(partId: string, groups: RepoGroup[] = []) {
  if (runningFor(partId, "install") || isPending(partId, "install")) return;
  await withPending(partId, "install", async () => {
    const run = await requestInstall(partId);
    upsertRun(run);
    remember(partId, "install", groups);
    selectPart(partId, "install", runState.panelOpen);
    openRun(run.id, runState.panelOpen);
  });
}

export async function startScript(partId: string, script: string, groups: RepoGroup[] = []) {
  if (runningFor(partId, script) || isPending(partId, script)) return;
  const blocked = startBlockReason(partId, script);
  if (blocked) {
    runState.error = blocked;
    return;
  }
  await withPending(partId, script, async () => {
    const run = await startRun(partId, script);
    upsertRun(run);
    remember(partId, script, groups);
    selectPart(partId, script, runState.panelOpen);
    openRun(run.id, runState.panelOpen);
  });
}

export async function stopScript(partId: string, script: string) {
  const existing = runningFor(partId, script);
  // Always ask the server (like Stop all): even if the client list is stale,
  // partId+script resolves the live run the same way stop_all discovers ids.
  await withPending(partId, script, async () => {
    const run = await stopRun(existing?.id, { partId, script });
    upsertRun(run);
    selectPart(partId, script, runState.panelOpen);
  });
}

export async function restartScript(partId: string, script: string, groups: RepoGroup[] = []) {
  const existing = runningFor(partId, script);
  // Only gate start-only blocks when nothing is running yet.
  if (!existing) {
    const blocked = startBlockReason(partId, script);
    if (blocked) {
      runState.error = blocked;
      return;
    }
  }
  await withPending(partId, script, async () => {
    const stopped = await stopRun(existing?.id, { partId, script }).catch((err: unknown) => {
      // No live run is fine for restart-from-idle; other errors still fail.
      if (err instanceof Error && /run not found/i.test(err.message)) return null;
      throw err;
    });
    if (stopped) upsertRun(stopped);
    const run = await startRun(partId, script);
    upsertRun(run);
    remember(partId, script, groups);
    selectPart(partId, script, runState.panelOpen);
    openRun(run.id, runState.panelOpen);
  });
}

export async function stopSelected() {
  const id = runState.selectedId;
  if (!id) return;
  const current = runState.runs.find((run) => run.id === id);
  if (!current || current.status !== "running") return;
  runState.error = null;
  try {
    const run = await stopRun(id, { partId: current.partId, script: current.script });
    upsertRun(run);
  } catch (err: unknown) {
    runState.error = err instanceof Error ? err.message : "Could not stop the process.";
  }
}

export async function stopAll() {
  if (runState.stoppingAll) return;
  runState.stoppingAll = true;
  runState.error = null;
  try {
    const { runs, warnings } = await stopAllRuns();
    runState.runs = runs;
    runState.warnings = warnings ?? [];
  } catch (err: unknown) {
    runState.error = err instanceof Error ? err.message : "Could not stop running apps.";
  } finally {
    runState.stoppingAll = false;
  }
}
