import type { AppAutostartReport, AppConfig, AppWarning, ComposeProject, ProjectsResponse, RepoGroup, ScanStatus } from "../types";

const PROJECTS_CACHE_KEY = "orbitry.projects-cache";

function readLocalProjects(): { groups: RepoGroup[]; warnings: AppWarning[]; scan: ScanStatus | null } | null {
  try {
    if (typeof localStorage === "undefined") return null;
    const raw = localStorage.getItem(PROJECTS_CACHE_KEY);
    if (!raw) return null;
    const data = JSON.parse(raw) as { groups?: RepoGroup[]; warnings?: AppWarning[]; scan?: ScanStatus | null };
    if (!Array.isArray(data.groups) || data.groups.length === 0) return null;
    return {
      groups: data.groups,
      warnings: data.warnings ?? [],
      scan: data.scan ?? null,
    };
  } catch {
    return null;
  }
}

export function writeLocalProjects(payload: ProjectsResponse) {
  try {
    if (typeof localStorage === "undefined") return;
    if (!payload.groups?.length) return;
    localStorage.setItem(
      PROJECTS_CACHE_KEY,
      JSON.stringify({
        groups: payload.groups,
        warnings: payload.warnings ?? [],
        scan: payload.scan ?? null,
      }),
    );
  } catch {
    // Private mode can block storage.
  }
}

function asVerifying(scan: ScanStatus | null): ScanStatus {
  return {
    state: "cached",
    stale: true,
    scannedAt: scan?.scannedAt ?? null,
    startedAt: scan?.startedAt ?? null,
    diff: null,
    error: null,
  };
}

const localProjects = readLocalProjects();

export const dash = $state({
  groups: (localProjects?.groups ?? []) as RepoGroup[],
  warnings: (localProjects?.warnings ?? []) as AppWarning[],
  scan: (localProjects ? asVerifying(localProjects.scan) : null) as ScanStatus | null,
  dismissedScannedAt: null as number | null,
  config: null as AppConfig | null,
  query: "",
  rootDraft: "",
  error: null as string | null,
  loading: !localProjects,
  saving: false,
  refreshing: false,
  appAutostart: null as AppAutostartReport | null,
  appAutostartDismissedAt: null as number | null,
  compose: [] as ComposeProject[],
});
