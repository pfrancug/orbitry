import { saveConfig } from "../api";
import { defaultAutostartScript, findPart, runnableScripts } from "../format/parts";
import { pathsEqual } from "../format/paths";
import { t } from "../i18n.svelte";
import { cloneConfig, patchConfig, withOverrides } from "./config.svelte";
import { dash } from "./state.svelte";
import type { AppAutostartReport, AutostartAppEntry, ScriptSource } from "../types";

export async function setStartWithSystem(enabled: boolean) {
  if (!dash.config) return;
  dash.error = null;
  const previous = cloneConfig();
  patchConfig({
    autostart: {
      enabled,
      command: dash.config.autostart?.command,
      stale: false,
    },
  });
  try {
    const payload = {
      ...withOverrides({
        roots: dash.config.roots,
        scriptPatterns: dash.config.scriptPatterns,
      }),
      startWithSystem: enabled,
    };
    patchConfig(await saveConfig(payload));
  } catch (err: unknown) {
    if (previous) patchConfig(previous);
    dash.error = err instanceof Error ? err.message : "Could not save settings.";
  }
}

export function applyAppAutostartReport(report?: AppAutostartReport | null) {
  if (!report) return;
  dash.appAutostart = report;
}

export function dismissAppAutostartToast() {
  dash.appAutostartDismissedAt = dash.appAutostart?.completedAt ?? Date.now();
}

export function systemAutostartEnabled(): boolean {
  return dash.config?.autostart?.enabled === true;
}

function normalizeAutostartEntry(entry: AutostartAppEntry | string): AutostartAppEntry | null {
  if (typeof entry === "string") {
    const partId = entry.trim();
    return partId ? { partId, script: "" } : null;
  }
  const partId = (entry.partId ?? "").trim();
  if (!partId) return null;
  const normalized: AutostartAppEntry = { partId, script: (entry.script ?? "").trim() };
  if (entry.source) normalized.source = entry.source;
  return normalized;
}

export function appAutostartEntries(): AutostartAppEntry[] {
  const raw = dash.config?.autostartApps ?? [];
  const out: AutostartAppEntry[] = [];
  for (const item of raw as Array<AutostartAppEntry | string>) {
    const entry = normalizeAutostartEntry(item);
    if (!entry) continue;
    const existing = out.find((row) => pathsEqual(row.partId, entry.partId));
    if (existing) {
      if (entry.script) {
        existing.script = entry.script;
        // A later duplicate without a source is a legacy row: keep the source
        // already resolved for this app instead of clearing it.
        if (entry.source) existing.source = entry.source;
      }
      continue;
    }
    out.push(entry);
  }
  return out;
}

export function appAutostartEnabled(partId: string): boolean {
  return appAutostartEntries().some((entry) => pathsEqual(entry.partId, partId));
}

export function appAutostartScript(partId: string): string | null {
  const entry = appAutostartEntries().find((item) => pathsEqual(item.partId, partId));
  return entry?.script || null;
}

export function appAutostartSource(partId: string): ScriptSource | null {
  const entry = appAutostartEntries().find((item) => pathsEqual(item.partId, partId));
  return entry?.source ?? null;
}

export function appAutostartTitle(): string {
  return systemAutostartEnabled() ? t("autostart.appFull") : t("autostart.disabled");
}

export function partCanAutostart(partId: string): boolean {
  const part = findPart(partId, dash.groups);
  return runnableScripts(part).length > 0;
}

export async function setAppAutostart(
  partId: string,
  enabled: boolean,
  scriptName?: string,
  source?: ScriptSource | null,
) {
  if (!dash.config) return;
  dash.error = null;
  const previous = cloneConfig();
  const current = appAutostartEntries();
  let next: AutostartAppEntry[];
  if (!enabled) {
    next = current.filter((entry) => !pathsEqual(entry.partId, partId));
  } else {
    const part = findPart(partId, dash.groups);
    const candidates = runnableScripts(part);
    if (!candidates.length) {
      dash.error = t("autostart.noScripts");
      return;
    }
    const savedName = appAutostartScript(partId);
    const savedSource = appAutostartSource(partId);
    // A known source never falls back to a same-name script from another
    // plugin; only legacy source-less names stay name-only.
    const exact = (name: string, wanted: ScriptSource | null | undefined) =>
      candidates.find(
        (script) => script.name === name && (wanted == null || script.source === wanted),
      );
    const preferred =
      (scriptName ? exact(scriptName, source) : undefined) ??
      (savedName ? exact(savedName, savedSource) : undefined) ??
      defaultAutostartScript(part) ??
      candidates[0];
    if (!preferred) {
      dash.error = t("autostart.noScripts");
      return;
    }
    const rest = current.filter((entry) => !pathsEqual(entry.partId, partId));
    next = [
      ...rest,
      {
        partId,
        script: preferred.name,
        ...(preferred.source && preferred.source !== "package" ? { source: preferred.source } : {}),
      },
    ];
  }
  patchConfig({ autostartApps: next });
  try {
    const payload = withOverrides({
      roots: dash.config.roots,
      scriptPatterns: dash.config.scriptPatterns,
      autostartApps: next,
    });
    patchConfig(await saveConfig(payload));
  } catch (err: unknown) {
    if (previous) patchConfig(previous);
    dash.error = err instanceof Error ? err.message : "Could not save settings.";
  }
}
