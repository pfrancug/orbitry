import { fetchConfig, fetchProjects, requestScan } from "../api";
import { applyScanProgressEvent, refreshRuns, restoreSelection, runState } from "../runs.svelte";
import { applyAppAutostartReport } from "./autostart.svelte";
import { dash, writeLocalProjects } from "./state.svelte";
import type { ProjectsResponse } from "../types";

let scanPoll: ReturnType<typeof setInterval> | null = null;

export function applyProjectSnapshot(payload: ProjectsResponse) {
  dash.groups = payload.groups ?? [];
  dash.warnings = payload.warnings ?? [];
  dash.scan = payload.scan ?? null;
  dash.compose = payload.compose ?? [];
  // Scan-progress ingress on the existing scan poll (same normalizer as the
  // WebSocket subscription; the server mirrors the latest snapshot into
  // scan.progress. Absent field keeps event-driven state; a finished scan
  // without a progress payload clears any stale status.
  const progress =
    "scanProgress" in payload
      ? payload.scanProgress
      : payload.scan && "scanProgress" in payload.scan
        ? payload.scan.scanProgress
        : payload.scan && "progress" in payload.scan
          ? payload.scan.progress
          : undefined;
  if (progress !== undefined) {
    applyScanProgressEvent(progress);
  } else if (dash.scan?.state !== "scanning") {
    applyScanProgressEvent(null);
  }
  applyAppAutostartReport(payload.appAutostart);
  if (payload.scan?.error) {
    dash.error = payload.scan.error;
  }
  writeLocalProjects(payload);
  restoreSelection(dash.groups.flatMap((group) => group.parts ?? []));
  watchScan();
}

export function watchScan() {
  if (dash.scan?.state === "scanning") {
    if (!scanPoll) {
      scanPoll = setInterval(() => {
        void pollScan();
      }, 700);
    }
  } else if (scanPoll) {
    clearInterval(scanPoll);
    scanPoll = null;
    dash.refreshing = false;
  }
}

async function pollScan() {
  try {
    applyProjectSnapshot(await fetchProjects());
  } catch {
    // Keep the last snapshot if a poll fails.
  }
}

export const allParts = () => dash.groups.flatMap((group) => group.parts ?? []);

export const partCount = () => dash.groups.reduce((sum, group) => sum + (group.parts ?? []).length, 0);

export async function loadDashboard() {
  const [nextConfig, nextProjects] = await Promise.all([fetchConfig(), fetchProjects()]);
  dash.config = nextConfig;
  applyProjectSnapshot(nextProjects);
}

export async function refreshAll(force = false) {
  dash.refreshing = true;
  dash.error = null;
  try {
    if (force) {
      const [nextConfig, nextProjects] = await Promise.all([fetchConfig(), requestScan()]);
      dash.config = nextConfig;
      applyProjectSnapshot(nextProjects);
      await refreshRuns();
    } else {
      await Promise.all([loadDashboard(), refreshRuns()]);
    }
  } catch (err: unknown) {
    dash.error = err instanceof Error ? err.message : "Could not reach Orbitry.";
    dash.refreshing = false;
  } finally {
    dash.loading = false;
    if (dash.scan?.state !== "scanning") dash.refreshing = false;
  }
}

export function bannerMessage(): string | null {
  return dash.error || runState.error;
}

export function dismissBanner() {
  dash.error = null;
  runState.error = null;
}
