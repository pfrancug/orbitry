import { findPart } from "../format/parts";
import { pathsEqual } from "../format/paths";
import { normalizeScanDiff } from "../format/scan";
import { t } from "../i18n.svelte";
import { dash } from "./state.svelte";
import type { AppWarning, ComposeProject, RepoGroup, ScanChange, ScanDiff, ScriptSource } from "../types";

export function isDiffEmpty(diff: { added?: ScanChange[]; removed?: ScanChange[]; changed?: ScanChange[] } | null | undefined): boolean {
  const normalized = normalizeScanDiff(diff);
  return normalized.added.length + normalized.removed.length + normalized.changed.length === 0;
}

export function groupForPart(partId: string | null | undefined): RepoGroup | null {
  if (!partId) return null;
  return dash.groups.find((group) => (group.parts ?? []).some((part) => part.id === partId)) ?? null;
}

export function isIgnoredProject(ref: string | null | undefined): boolean {
  if (!ref) return false;
  const ignored = dash.config?.ignoredProjects ?? [];
  if (!ignored.length) return false;
  if (ignored.some((id) => pathsEqual(id, ref) || id === ref)) return true;
  const group =
    dash.groups.find((item) => pathsEqual(item.id, ref) || pathsEqual(item.path, ref) || item.name === ref) ??
    groupForPart(ref);
  if (!group) return false;
  return ignored.some((id) => pathsEqual(id, group.id) || pathsEqual(id, group.path) || id === group.name);
}

export function isIgnoredPart(partId: string | null | undefined): boolean {
  const group = groupForPart(partId);
  return group ? isIgnoredProject(group.id) : isIgnoredProject(partId);
}

export function isIgnoredChange(item: ScanChange): boolean {
  return isIgnoredProject(item.projectId) || isIgnoredProject(item.project);
}

export function isIgnoredWarning(warning: AppWarning): boolean {
  if (warning.project && isIgnoredProject(warning.project)) return true;
  if (warning.partId && isIgnoredPart(warning.partId)) return true;
  return false;
}

export function visibleWarnings(warnings: AppWarning[] | null | undefined): AppWarning[] {
  return (warnings ?? []).filter((item) => !isIgnoredWarning(item));
}

export function visibleScanDiff(diff?: Partial<ScanDiff> | null): ScanDiff {
  const normalized = normalizeScanDiff(diff);
  return {
    added: normalized.added.filter((item) => !isIgnoredChange(item)),
    removed: normalized.removed.filter((item) => !isIgnoredChange(item)),
    changed: normalized.changed.filter((item) => !isIgnoredChange(item)),
  };
}

export function changesVisible(): boolean {
  const scan = dash.scan;
  if (!scan || scan.state !== "fresh" || isDiffEmpty(visibleScanDiff(scan.diff)) || scan.scannedAt == null) {
    return false;
  }
  return dash.dismissedScannedAt !== scan.scannedAt;
}

export function dismissChanges() {
  dash.dismissedScannedAt = dash.scan?.scannedAt ?? null;
}

export function startsLocked(): boolean {
  return dash.scan?.state !== "fresh";
}

export function isRemovedEntry(
  partId?: string,
  script?: string,
  projectId?: string,
  source?: ScriptSource | null,
): boolean {
  if (!changesVisible()) return false;
  return (dash.scan?.diff?.removed ?? []).some((item) => {
    if (projectId && item.kind === "project" && item.projectId === projectId && !item.partId) return true;
    if (
      partId &&
      item.partId === partId &&
      (!item.script || item.script === script || !script) &&
      (source == null || item.source == null || item.source === source)
    ) {
      if (item.kind === "script" && script) return item.script === script;
      if (item.kind !== "script") return true;
    }
    return false;
  });
}

/**
 * Stable blocked-reason codes emitted by plugins, mapped to localized text.
 * A raw reason (for example an AutoHotkey install message) is shown as-is.
 */
const BLOCKED_REASON_KEYS: Record<string, string> = {
  "python-missing": "script.pythonMissing",
};

/** Localized text for a script's `blockedReason`, or `null` when not blocked. */
export function blockedReasonText(reason: string | null | undefined): string | null {
  const value = reason?.trim();
  if (!value) return null;
  const key = BLOCKED_REASON_KEYS[value];
  return key ? t(key) : value;
}

export function startBlockReason(
  partId?: string,
  script?: string,
  projectId?: string,
  source?: ScriptSource | null,
): string | null {
  if (startsLocked()) return t("script.verifying");
  if (partId && isRemovedEntry(partId, script, projectId, source)) return t("script.removed");
  if (partId && script) {
    const part = findPart(partId, dash.groups);
    const selected =
      part?.scripts?.find(
        (item) =>
          item.name === script && (source == null || item.source == null || item.source === source),
      ) ?? part?.scripts?.find((item) => item.name === script);
    if (selected && part && previewRequiresBuild(part, selected) && !part.build?.built) {
      return t("build.previewBlocked");
    }
    if (selected?.source === "ahk") {
      const version = (selected.ahkVersion || "v2").toLowerCase();
      const entry = dash.config?.ahkStatus?.interpreters?.find(
        (item) => item.version.toLowerCase() === version,
      );
      const installed =
        entry?.installed === true ||
        (entry?.installed == null && Boolean(entry?.path));
      if (!installed) {
        return selected.blockedReason?.trim() || t("script.ahkMissing", { version });
      }
    }
    if (selected?.blockedReason?.trim()) {
      return blockedReasonText(selected.blockedReason) ?? selected.blockedReason.trim();
    }
  }
  return null;
}

export function startWarnReason(
  partId?: string,
  script?: string,
  source?: ScriptSource | null,
): string | null {
  if (!partId || !script) return null;
  const part = findPart(partId, dash.groups);
  const selected =
    part?.scripts?.find(
      (item) =>
        item.name === script && (source == null || item.source == null || item.source === source),
    ) ?? part?.scripts?.find((item) => item.name === script);
  if (
    selected &&
    part &&
    previewRequiresBuild(part, selected) &&
    part.build?.built &&
    part.build.stale
  ) {
    return t("build.previewStale");
  }
  return null;
}

const FRAMEWORKS_WITH_BUILD = new Set([
  "vite",
  "next",
  "nuxt",
  "astro",
  "sveltekit",
  "remix",
  "angular",
  "gatsby",
  "webpack",
]);

/** Preview scripts that serve a prior build — not plain `node server.js` starts. */
function isFrameworkPreviewScript(script: { name?: string; command?: string; kind?: string }): boolean {
  if (script.kind !== "preview") return false;
  const name = (script.name ?? "").toLowerCase();
  if (name === "preview" || name.startsWith("preview:") || name.startsWith("preview-")) return true;
  const cmd = (script.command ?? "").toLowerCase();
  return /(?:^|[\s&|;])(?:vite\s+preview|next\s+start|nuxt(?:\s+|-)start|astro\s+preview|remix-serve)\b/.test(
    cmd,
  );
}

function previewRequiresBuild(
  part: { scripts?: { kind?: string }[]; framework?: string | null; build?: { dir?: string | null } | null },
  script: { name?: string; command?: string; kind?: string },
): boolean {
  if (!isFrameworkPreviewScript(script)) return false;
  const hasBuildScript = (part.scripts ?? []).some((item) => item.kind === "build");
  const hasBuildConcept =
    hasBuildScript ||
    Boolean(part.build?.dir) ||
    (part.framework != null && FRAMEWORKS_WITH_BUILD.has(String(part.framework).toLowerCase()));
  return hasBuildConcept;
}

export function groupMarker(projectId: string): "new" | "changed" | "removed" | null {
  if (!changesVisible() || isIgnoredProject(projectId)) return null;
  const diff = normalizeScanDiff(dash.scan?.diff);
  if (diff.removed.some((item) => item.kind === "project" && item.projectId === projectId)) return "removed";
  if (diff.added.some((item) => item.kind === "project" && item.projectId === projectId)) return "new";
  if (
    diff.added.some((item) => item.projectId === projectId) ||
    diff.changed.some((item) => item.projectId === projectId) ||
    diff.removed.some((item) => item.projectId === projectId)
  ) {
    return "changed";
  }
  return null;
}

export function partMarker(partId: string, projectId?: string): "new" | "changed" | "removed" | null {
  if (!changesVisible() || isIgnoredPart(partId) || isIgnoredProject(projectId)) return null;
  const diff = normalizeScanDiff(dash.scan?.diff);
  if (isRemovedEntry(partId, undefined, projectId)) return "removed";
  if (diff.added.some((item) => item.partId === partId || (item.kind === "project" && item.projectId === projectId))) {
    return "new";
  }
  if (diff.changed.some((item) => item.partId === partId || (item.kind === "project" && item.projectId === projectId))) {
    return "changed";
  }
  return null;
}

export function removedPartsFor(projectId: string): ScanChange[] {
  if (!changesVisible()) return [];
  return (dash.scan?.diff?.removed ?? []).filter(
    (item) => item.projectId === projectId && item.kind !== "project" && Boolean(item.partId),
  );
}

export function removedProjects(): ScanChange[] {
  if (!changesVisible()) return [];
  return (dash.scan?.diff?.removed ?? []).filter((item) => item.kind === "project");
}

export function composeFor(projectId: string): ComposeProject | null {
  return dash.compose.find((item) => item.projectId === projectId) ?? null;
}
