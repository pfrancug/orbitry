import { saveConfig } from "../api";
import { defaultAutostartScript, findPart, runnableScripts } from "../format/parts";
import { pathsEqual } from "../format/paths";
import { t } from "../i18n.svelte";
import { cloneConfig, patchConfig, withOverrides } from "./config.svelte";
import { dash } from "./state.svelte";
import type { AppAutostartReport, AutostartAppEntry } from "../types";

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
  return { partId, script: (entry.script ?? "").trim() };
}

export function appAutostartEntries(): AutostartAppEntry[] {
  const raw = dash.config?.autostartApps ?? [];
  const out: AutostartAppEntry[] = [];
  for (const item of raw as Array<AutostartAppEntry | string>) {
    const entry = normalizeAutostartEntry(item);
    if (!entry) continue;
    const existing = out.find((row) => pathsEqual(row.partId, entry.partId));
    if (existing) {
      if (entry.script) existing.script = entry.script;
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

export function appAutostartTitle(): string {
  return systemAutostartEnabled() ? t("autostart.appFull") : t("autostart.disabled");
}

export function partCanAutostart(partId: string): boolean {
  const part = findPart(partId, dash.groups);
  return runnableScripts(part).length > 0;
}

export async function setAppAutostart(partId: string, enabled: boolean, scriptName?: string) {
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
    const preferred =
      (scriptName && candidates.find((script) => script.name === scriptName)?.name) ||
      appAutostartScript(partId) ||
      defaultAutostartScript(part)?.name ||
      candidates[0]?.name;
    if (!preferred) {
      dash.error = t("autostart.noScripts");
      return;
    }
    const rest = current.filter((entry) => !pathsEqual(entry.partId, partId));
    next = [...rest, { partId, script: preferred }];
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
