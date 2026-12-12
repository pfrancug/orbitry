import { fetchRuns, startInstall as requestInstall, startRun, stopAllRuns, stopRun } from "./api";
import { applyAppAutostartReport } from "./dashboard/autostart.svelte";
import { dash } from "./dashboard/state.svelte";
import { startBlockReason } from "./dashboard/visibility.svelte";
import { groupNameFor } from "./format";
import { loadRecent, rememberRecent, sourcesMatch } from "./recent";
import type { AppWarning, ProjectPart, RepoGroup, Run, ScanAreaKey, ScanAreaProgress, ScanAreaState, ScanPhase, ScanProgress, ScriptSource } from "./types";


export const runState = $state({
  runs: [] as Run[],
  warnings: [] as AppWarning[],
  selectedId: null as string | null,
  selectedPartId: null as string | null,
  selectedScript: null as string | null,
  /** Source of the selected script when known; disambiguates shared names. */
  selectedSource: null as ScriptSource | null,
  panelOpen: false,
  error: null as string | null,
  pending: {} as Record<string, boolean>,
  stoppingAll: false,
  /** Finished (or explicitly opened) log tabs the user has not closed yet. */
  pinnedLogIds: [] as string[],
  /** Latest coalesced `scan-progress` event while a scan runs; null otherwise. */
  scanProgress: null as ScanProgress | null,
});

const SCAN_AREA_KEYS: ScanAreaKey[] = ["applications", "databases", "models"];
const SCAN_AREA_STATES: ScanAreaState[] = ["pending", "running", "done", "error"];

/**
 * Single ingress for `scan-progress` server events (see startScanProgressEvents
 * and the scan poll in dashboard/scan.svelte.ts). Defensive: unknown keys/areas are
 * ignored, missing areas render as pending, catalogsTotal null stays null
 * (indeterminate catalogs phase), scanComplete clears the status surface.
 */
export function applyScanProgressEvent(raw: unknown): void {
  const record = unwrapScanProgress(raw);
  if (!record) {
    runState.scanProgress = null;
    return;
  }
  if (record.scanComplete === true) {
    runState.scanProgress = null;
    return;
  }
  const catalogsTotal = scanCount(record.catalogsTotal);
  const catalogsDone = scanCount(record.catalogsDone);
  let phase: ScanPhase = "catalogs";
  if (record.phase === "contents" || record.phase === "catalogs") {
    phase = record.phase;
  } else if (catalogsTotal != null || catalogsDone != null) {
    phase = "contents";
  }
  runState.scanProgress = {
    phase,
    catalogsFound: scanCount(record.catalogsFound) ?? 0,
    catalogsTotal,
    catalogsDone,
    areas: normalizeScanAreas(record.areas),
    scanComplete: false,
  };
}

function unwrapScanProgress(raw: unknown): Record<string, unknown> | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const outer = raw as Record<string, unknown>;
  for (const key of ["scanProgress", "data", "payload"] as const) {
    const nested = outer[key];
    if (nested && typeof nested === "object" && !Array.isArray(nested)) {
      return nested as Record<string, unknown>;
    }
  }
  if (outer.event && typeof outer.event === "object" && !Array.isArray(outer.event)) {
    return unwrapScanProgress(outer.event);
  }
  return outer;
}

function scanCount(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  return Math.max(0, Math.trunc(value));
}

function normalizeScanAreas(value: unknown): ScanAreaProgress[] {
  const areas: ScanAreaProgress[] = [];
  if (Array.isArray(value)) {
    for (const item of value) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const area = item as Record<string, unknown>;
      const key = area.key;
      if (typeof key !== "string" || !(SCAN_AREA_KEYS as string[]).includes(key)) continue;
      if (areas.some((entry) => entry.key === key)) continue;
      const state = area.state;
      const error = typeof area.error === "string" && area.error ? area.error : null;
      areas.push({
        key: key as ScanAreaKey,
        state:
          typeof state === "string" && (SCAN_AREA_STATES as string[]).includes(state)
            ? (state as ScanAreaState)
            : "pending",
        found: scanCount(area.found) ?? 0,
        error,
      });
    }
  }
  for (const key of SCAN_AREA_KEYS) {
    if (!areas.some((entry) => entry.key === key)) {
      areas.push({ key, state: "pending", found: 0, error: null });
    }
  }
  return areas;
}

/** WebSocket the server streams `scanProgress` snapshots on (latest replayed on connect). */
const SCAN_PROGRESS_EVENTS_PATH = "/api/scan/events";
let scanProgressStop: (() => void) | null = null;
let scanProgressSocket: WebSocket | null = null;
let scanProgressTimer: ReturnType<typeof setTimeout> | null = null;

/**
 * Subscribe to `scan-progress` snapshots over WebSocket. Reconnects a few times
 * with backoff, then stops quietly (an older server without the endpoint must
 * not loop forever); the payload ingress in dashboard/scan.svelte.ts (existing scan
 * poll, `scan.progress` mirror) feeds the same applyScanProgressEvent.
 */
export function startScanProgressEvents(): () => void {
  if (scanProgressStop) return scanProgressStop;
  if (typeof WebSocket === "undefined" || typeof window === "undefined") return () => {};
  if (window.location.pathname.startsWith("/login")) return () => {};
  let stopped = false;
  let failures = 0;

  const connect = () => {
    if (stopped) return;
    const protocol = location.protocol === "https:" ? "wss" : "ws";
    let socket: WebSocket;
    try {
      socket = new WebSocket(`${protocol}://${location.host}${SCAN_PROGRESS_EVENTS_PATH}`);
    } catch {
      return;
    }
    scanProgressSocket = socket;
    socket.onopen = () => {
      failures = 0;
    };
    socket.onmessage = (event: MessageEvent) => {
      try {
        applyScanProgressEvent(JSON.parse(event.data as string));
      } catch {
        applyScanProgressEvent(event.data);
      }
    };
    socket.onerror = () => {
      failures += 1;
      socket.close();
    };
    socket.onclose = () => {
      if (scanProgressSocket === socket) scanProgressSocket = null;
      if (stopped || failures >= 5) return;
      const delay = Math.min(1000 * 2 ** failures, 8000);
      scanProgressTimer = setTimeout(connect, delay);
    };
  };

  const stop = () => {
    stopped = true;
    if (scanProgressTimer != null) {
      clearTimeout(scanProgressTimer);
      scanProgressTimer = null;
    }
    if (scanProgressSocket) {
      scanProgressSocket.onopen = null;
      scanProgressSocket.onmessage = null;
      scanProgressSocket.onerror = null;
      scanProgressSocket.onclose = null;
      scanProgressSocket.close();
      scanProgressSocket = null;
    }
    if (scanProgressStop === stop) scanProgressStop = null;
  };

  scanProgressStop = stop;
  connect();
  return stop;
}

/** Pending identity: part + script + source, so a Python `dev` and a Node
 * `dev` never block each other. Source-less callers (install) stay name-only. */
function keyOf(partId: string, script: string, source?: ScriptSource | null): string {
  return `${partId}::${script}::${source ?? ""}`;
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
      (item) =>
        item.partId === run.partId &&
        item.script === run.script &&
        sourcesMatch(item.source, run.source),
    );
    // Already stamped at this launch (e.g. the UI start path just did it).
    if (existing && existing.at >= run.startedAt) continue;
    rememberRecent(
      {
        partId: run.partId,
        partName: run.partName || run.partId,
        groupName: groupNameFor(run.partId, dash.groups),
        script: run.script,
        ...(run.source ? { source: run.source } : {}),
      },
      run.startedAt,
    );
  }
}

/**
 * A known source must match exactly: the running Node `dev` is a different
 * run from a Python `dev`. A source-less caller, or a legacy run persisted
 * without a source, matches by part+name alone — two known sources never
 * cross-match.
 */
function runMatches(run: Run, partId: string, script?: string | null, source?: ScriptSource | null): boolean {
  return (
    run.partId === partId &&
    (script == null || run.script === script) &&
    sourcesMatch(run.source, source)
  );
}

export function runningFor(
  partId: string,
  script?: string | null,
  source?: ScriptSource | null,
): Run | undefined {
  return runState.runs.find((run) => run.status === "running" && runMatches(run, partId, script, source));
}

export function latestRun(
  partId: string,
  script?: string | null,
  source?: ScriptSource | null,
): Run | undefined {
  return runState.runs.find((run) => runMatches(run, partId, script, source));
}

/** Element that opened the details panel; focus returns to it on close. */
let panelTriggerElementRef: HTMLElement | null = null;

function recordPanelTrigger() {
  if (typeof document === "undefined") return;
  const active = document.activeElement;
  if (active instanceof HTMLElement && active !== document.body) {
    panelTriggerElementRef = active;
  }
}

export function panelTriggerElement(): HTMLElement | null {
  return panelTriggerElementRef;
}

/** Return focus to the recorded panel trigger, if it is still in the document. */
export function restorePanelFocus() {
  const trigger = panelTriggerElementRef;
  panelTriggerElementRef = null;
  if (trigger?.isConnected) trigger.focus();
}

export function closePanel() {
  runState.panelOpen = false;
  runState.selectedPartId = null;
  runState.selectedScript = null;
  runState.selectedSource = null;
  restorePanelFocus();
}

export function setPanelOpen(open: boolean) {
  if (open) {
    if (runState.selectedPartId) runState.panelOpen = true;
    return;
  }
  closePanel();
}

export function selectPart(
  partId: string,
  script?: string,
  openPanel = true,
  source: ScriptSource | null = null,
) {
  // Record the opener only on the closed -> open transition, so in-panel
  // reselection (script picker, start/stop flows) never overwrites it.
  const opening = openPanel && !runState.panelOpen;
  if (opening) recordPanelTrigger();
  runState.selectedPartId = partId;
  if (script) {
    runState.selectedScript = script;
    runState.selectedSource = source;
  } else if (!runState.selectedScript) {
    const live = runningFor(partId);
    runState.selectedScript = live?.script ?? null;
    runState.selectedSource = live?.source ?? null;
  }
  const run =
    runningFor(partId, runState.selectedScript, runState.selectedSource) ??
    latestRun(partId, runState.selectedScript, runState.selectedSource);
  runState.selectedId = run?.id ?? null;
  if (openPanel) runState.panelOpen = true;
}

/** Select an app, or close the panel if this app is already selected and open.
 * Opening goes through selectPart, which records the panel trigger; closing
 * goes through closePanel, which restores focus to it. */
export function togglePart(partId: string, script?: string, source: ScriptSource | null = null) {
  const samePart = runState.selectedPartId === partId;
  const sameScript =
    !script ||
    (script === runState.selectedScript &&
      (source == null || runState.selectedSource == null || source === runState.selectedSource));
  if (samePart && sameScript && runState.panelOpen) {
    closePanel();
    return;
  }
  selectPart(partId, script, true, source);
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
    runState.selectedSource = run.source ?? null;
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

export function isPending(partId: string, script: string, source?: ScriptSource | null): boolean {
  return Boolean(runState.pending[keyOf(partId, script, source)]);
}

async function withPending(
  partId: string,
  script: string,
  source: ScriptSource | null | undefined,
  work: () => Promise<void>,
) {
  const key = keyOf(partId, script, source);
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

function remember(
  partId: string,
  script: string,
  groups: RepoGroup[],
  at?: number,
  source?: ScriptSource | null,
) {
  const partName =
    groups.flatMap((group) => group.parts).find((part) => part.id === partId)?.name ?? partId;
  // Stamp recency at launch (the run's server startedAt), not at the moment
  // the start response returns, so running scripts are "recently used" from
  // launch with the same semantics as completed runs.
  rememberRecent(
    {
      partId,
      partName,
      groupName: groupNameFor(partId, groups),
      script,
      ...(source ? { source } : {}),
    },
    at,
  );
}

export async function toggleScript(
  partId: string,
  script: string,
  groups: RepoGroup[] = [],
  source?: ScriptSource | null,
) {
  const existing = runningFor(partId, script, source);
  if (!existing) {
    const blocked = startBlockReason(partId, script, undefined, source);
    if (blocked) {
      runState.error = blocked;
      return;
    }
  }
  await withPending(partId, script, source, async () => {
    if (existing) {
      const run = await stopRun(existing.id, { partId, script, source });
      upsertRun(run);
      selectPart(partId, script, runState.panelOpen, source);
    } else {
      const run = await startRun(partId, script, source);
      upsertRun(run);
      remember(partId, script, groups, run.startedAt, source);
      selectPart(partId, script, runState.panelOpen, source);
      openRun(run.id, runState.panelOpen);
    }
  });
}

export async function startInstall(partId: string, groups: RepoGroup[] = []) {
  if (runningFor(partId, "install") || isPending(partId, "install")) return;
  await withPending(partId, "install", null, async () => {
    const run = await requestInstall(partId);
    upsertRun(run);
    remember(partId, "install", groups, run.startedAt);
    selectPart(partId, "install", runState.panelOpen);
    openRun(run.id, runState.panelOpen);
  });
}

export async function startScript(
  partId: string,
  script: string,
  groups: RepoGroup[] = [],
  source?: ScriptSource | null,
) {
  if (runningFor(partId, script, source) || isPending(partId, script, source)) return;
  const blocked = startBlockReason(partId, script, undefined, source);
  if (blocked) {
    runState.error = blocked;
    return;
  }
  await withPending(partId, script, source, async () => {
    const run = await startRun(partId, script, source);
    upsertRun(run);
    remember(partId, script, groups, run.startedAt, source);
    selectPart(partId, script, runState.panelOpen, source);
    openRun(run.id, runState.panelOpen);
  });
}

export async function stopScript(partId: string, script: string, source?: ScriptSource | null) {
  const existing = runningFor(partId, script, source);
  // Always ask the server (like Stop all): even if the client list is stale,
  // partId+script resolves the live run the same way stop_all discovers ids.
  await withPending(partId, script, source, async () => {
    const run = await stopRun(existing?.id, { partId, script, source });
    upsertRun(run);
    selectPart(partId, script, runState.panelOpen, source);
  });
}

export async function restartScript(
  partId: string,
  script: string,
  groups: RepoGroup[] = [],
  source?: ScriptSource | null,
) {
  const existing = runningFor(partId, script, source);
  // Only gate start-only blocks when nothing is running yet.
  if (!existing) {
    const blocked = startBlockReason(partId, script, undefined, source);
    if (blocked) {
      runState.error = blocked;
      return;
    }
  }
  await withPending(partId, script, source, async () => {
    const stopped = await stopRun(existing?.id, { partId, script, source }).catch((err: unknown) => {
      // No live run is fine for restart-from-idle; other errors still fail.
      if (err instanceof Error && /run not found/i.test(err.message)) return null;
      throw err;
    });
    if (stopped) upsertRun(stopped);
    const run = await startRun(partId, script, source);
    upsertRun(run);
    remember(partId, script, groups, run.startedAt, source);
    selectPart(partId, script, runState.panelOpen, source);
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
    const run = await stopRun(id, { partId: current.partId, script: current.script, source: current.source });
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
