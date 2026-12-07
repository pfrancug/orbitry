export type RecentScript = {
  partId: string;
  partName: string;
  groupName: string;
  script: string;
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

export function rememberRecent(entry: Omit<RecentScript, "at">, at: number = Date.now()): RecentScript[] {
  const stamp = Number.isFinite(at) && at > 0 ? at : Date.now();
  const next = [
    { ...entry, at: stamp },
    ...loadRecent().filter((item) => item.partId !== entry.partId || item.script !== entry.script),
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

export function removeRecent(partId: string, script: string): RecentScript[] {
  const next = loadRecent().filter((item) => item.partId !== partId || item.script !== script);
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
