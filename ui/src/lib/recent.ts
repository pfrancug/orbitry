import type { ScriptSource } from "./types";

export type RecentScript = {
  partId: string;
  partName: string;
  groupName: string;
  script: string;
  /**
   * Plugin source for names shared by different plugins. Absent means legacy
   * unknown (a row written before plugin sources existed), not `package`:
   * such a row is matched by part+script alone.
   */
  source?: ScriptSource;
  at: number;
};

const RECENT_KEY = "orbitry.recent";
const FAVORITES_KEY = "orbitry.favorites";
const DISMISSED_DONE_KEY = "orbitry.recentDoneDismissed";

/** Hard cap for the consolidated recently-used list (one row per project+script). */
export const MAX_RECENT = 10;
/** Rows shown before "Show more". */
export const RECENT_PREVIEW = 3;

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

export function loadRecent(): RecentScript[] {
  const items = readJson<RecentScript[]>(RECENT_KEY, []);
  if (!Array.isArray(items)) return [];
  // Display order is recency order: newest stamp first. Poll-stamped running
  // scripts keep their launch time, so a long-running script first observed
  // after a reload slots into its true position instead of jumping to front.
  return [...items]
    .sort((a, b) => (Number.isFinite(b?.at) ? b.at : 0) - (Number.isFinite(a?.at) ? a.at : 0))
    .slice(0, MAX_RECENT);
}

/**
 * Source identity rule shared by recent rows and runs. Two known sources must
 * be equal (a Node `dev` is never a Python `dev`); when either side is absent
 * the source is unknown — a legacy record written before plugin sources
 * existed — and matching falls back to part+script alone. Two known sources
 * never cross-match.
 */
export function sourcesMatch(a?: ScriptSource | null, b?: ScriptSource | null): boolean {
  return a == null || b == null || a === b;
}

/**
 * Display derivation: entries with a live run are hidden here — a running
 * script belongs only to Running processes. The launch stamp stays in
 * storage, so the entry reappears (at that stamp) once the run stops.
 * Identity is part+script+source, the same key the running list and
 * `runningFor` use; several scripts per part and repeated runs of one
 * script each collapse to that single key, and a Node `dev` never hides a
 * Python `dev`. A legacy row without a source matches the run for that
 * part+script whatever its source.
 */
export function excludeRunningRecent(
  items: RecentScript[],
  runs: ReadonlyArray<{ status: string; partId: string; script: string; source?: ScriptSource }>,
): RecentScript[] {
  const running = runs.filter((run) => run.status === "running");
  if (running.length === 0) return items;
  return items.filter(
    (item) =>
      !running.some(
        (run) =>
          run.partId === item.partId &&
          run.script === item.script &&
          sourcesMatch(run.source, item.source),
      ),
  );
}

export function rememberRecent(entry: Omit<RecentScript, "at">, at: number = Date.now()): RecentScript[] {
  const stamp = Number.isFinite(at) && at > 0 ? at : Date.now();
  const next = [
    { ...entry, at: stamp },
    ...loadRecent().filter(
      (item) =>
        item.partId !== entry.partId ||
        item.script !== entry.script ||
        !sourcesMatch(item.source, entry.source),
    ),
  ]
    .sort((a, b) => b.at - a.at)
    .slice(0, MAX_RECENT);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Private mode can block storage.
  }
  return next;
}

/** Remove one recent row. A given source removes that plugin's row plus a
 * legacy source-less row for the same part+script; an absent caller source
 * (legacy) removes every row for part+script. */
export function removeRecent(partId: string, script: string, source?: ScriptSource | null): RecentScript[] {
  const next = loadRecent().filter(
    (item) =>
      item.partId !== partId ||
      item.script !== script ||
      !sourcesMatch(item.source, source),
  );
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Private mode can block storage.
  }
  return next;
}

export function clearAllRecent(): RecentScript[] {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify([]));
  } catch {
    // Private mode can block storage.
  }
  return [];
}

/** Drop legacy favorites key; older clients may still write it until they upgrade. */
export function clearLegacyFavorites(): void {
  try {
    localStorage.removeItem(FAVORITES_KEY);
  } catch {
    // Private mode can block storage.
  }
}

export function doneKey(partId: string, script: string, endedAt?: number | null, runId?: string | null): string {
  return runId || `${partId}::${script}::${endedAt ?? 0}`;
}

export function loadDismissedDone(): string[] {
  const items = readJson<string[]>(DISMISSED_DONE_KEY, []);
  return Array.isArray(items) ? items : [];
}

export function dismissDone(key: string): string[] {
  const next = Array.from(new Set([...loadDismissedDone(), key]));
  try {
    localStorage.setItem(DISMISSED_DONE_KEY, JSON.stringify(next.slice(-200)));
  } catch {
    // Private mode can block storage.
  }
  return next;
}

export function clearAllDone(keys: string[]): string[] {
  const next = Array.from(new Set([...loadDismissedDone(), ...keys]));
  try {
    localStorage.setItem(DISMISSED_DONE_KEY, JSON.stringify(next.slice(-200)));
  } catch {
    // Private mode can block storage.
  }
  return next;
}
