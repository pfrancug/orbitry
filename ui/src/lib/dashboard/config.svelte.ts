import { fetchProjects, pickFolder, saveConfig } from "../api";
import { pathsEqual } from "../format/paths";
import { t } from "../i18n.svelte";
import { applyProjectSnapshot } from "./scan.svelte";
import { dash } from "./state.svelte";
import type { AppConfig, AutostartAppEntry, ConfigBridgeMode, PortOverride, ScriptPattern } from "../types";

export function withOverrides(next: {
  roots: string[];
  scriptPatterns: ScriptPattern[];
  portOverrides?: PortOverride[];
  configBridge?: ConfigBridgeMode;
  autoCheckUpdates?: boolean;
  logLimitMb?: number;
  autostartApps?: AutostartAppEntry[];
  desktopNotifications?: boolean;
  ignoredProjects?: string[];
  openIn?: import("../types").OpenInTargets;
  modelsIncludeDocs?: boolean;
  ahkPlugin?: boolean;
  langNode?: boolean;
  langRust?: boolean;
  langPython?: boolean;
  langDocker?: boolean;
  langSwift?: boolean;
  langGo?: boolean;
  scanGitOnly?: boolean;
  lanAccess?: boolean;
  lanPassword?: string;
  lanCurrentPassword?: string;
  clearLanPassword?: boolean;
}) {
  return {
    roots: next.roots,
    scriptPatterns: next.scriptPatterns,
    portOverrides: next.portOverrides ?? dash.config?.portOverrides ?? [],
    configBridge: next.configBridge ?? dash.config?.configBridge ?? "off",
    autoCheckUpdates: next.autoCheckUpdates ?? dash.config?.autoCheckUpdates ?? true,
    logLimitMb: next.logLimitMb ?? dash.config?.logLimitMb ?? 10,
    autostartApps: next.autostartApps ?? dash.config?.autostartApps ?? [],
    desktopNotifications: next.desktopNotifications ?? dash.config?.desktopNotifications ?? false,
    ignoredProjects: next.ignoredProjects ?? dash.config?.ignoredProjects ?? [],
    openIn: next.openIn ?? dash.config?.openIn ?? {
      terminal: true,
      vscode: true,
      cursor: true,
      explorer: true,
    },
    modelsIncludeDocs: next.modelsIncludeDocs ?? dash.config?.modelsIncludeDocs ?? false,
    ahkPlugin: next.ahkPlugin ?? dash.config?.ahkPlugin ?? true,
    langNode: next.langNode ?? dash.config?.langNode ?? true,
    langRust: next.langRust ?? dash.config?.langRust ?? true,
    langPython: next.langPython ?? dash.config?.langPython ?? true,
    langDocker: next.langDocker ?? dash.config?.langDocker ?? true,
    langSwift: next.langSwift ?? dash.config?.langSwift ?? true,
    langGo: next.langGo ?? dash.config?.langGo ?? true,
    scanGitOnly: next.scanGitOnly ?? dash.config?.scanGitOnly ?? true,
    lanAccess: next.lanAccess ?? dash.config?.lanAccess ?? false,
    ...(next.lanPassword != null ? { lanPassword: next.lanPassword } : {}),
    ...(next.lanCurrentPassword != null ? { lanCurrentPassword: next.lanCurrentPassword } : {}),
    ...(next.clearLanPassword ? { clearLanPassword: true } : {}),
  };
}

export function patchConfig(next: AppConfig | Record<string, unknown>) {
  if (!dash.config) {
    dash.config = next as AppConfig;
    return;
  }
  Object.assign(dash.config, next);
}

export function cloneConfig(): AppConfig | null {
  // $state proxies cannot be cloned as-is; a snapshot is a plain object.
  return dash.config ? $state.snapshot(dash.config) : null;
}

function applySavedConfig(
  payload: {
    ignoredProjects?: string[];
    openIn?: import("../types").OpenInTargets;
    modelsIncludeDocs?: boolean;
    ahkPlugin?: boolean;
    langNode?: boolean;
    langRust?: boolean;
    langPython?: boolean;
    langDocker?: boolean;
    langSwift?: boolean;
    langGo?: boolean;
    scanGitOnly?: boolean;
    lanAccess?: boolean;
  },
  saved: AppConfig,
): AppConfig {
  let next = saved;
  // The API omits an empty ignoredProjects list. Keep the list we just saved
  // so a successful clear is not treated as "field missing, leave as-is".
  if (!Object.prototype.hasOwnProperty.call(saved, "ignoredProjects") || saved.ignoredProjects == null) {
    next = { ...next, ignoredProjects: payload.ignoredProjects ?? [] };
  }
  // Default Open-in prefs are omitted from the saved file. Keep the values we
  // just wrote so the UI does not flicker back to "missing = all on" incorrectly
  // when the user has an all-default object in memory.
  if (payload.openIn && (!Object.prototype.hasOwnProperty.call(saved, "openIn") || saved.openIn == null)) {
    next = { ...next, openIn: payload.openIn };
  }
  // modelsIncludeDocs=false is omitted from the saved file; keep the value we wrote.
  if (
    payload.modelsIncludeDocs != null &&
    (!Object.prototype.hasOwnProperty.call(saved, "modelsIncludeDocs") || saved.modelsIncludeDocs == null)
  ) {
    next = { ...next, modelsIncludeDocs: payload.modelsIncludeDocs };
  }
  // ahkPlugin=true is omitted from the saved file; keep the value we wrote.
  if (
    payload.ahkPlugin != null &&
    (!Object.prototype.hasOwnProperty.call(saved, "ahkPlugin") || saved.ahkPlugin == null)
  ) {
    next = { ...next, ahkPlugin: payload.ahkPlugin };
  }
  // Technology toggles/scanGitOnly=true are omitted from the saved file;
  // keep the values we wrote (same pattern as ahkPlugin above).
  for (const key of ["langNode", "langRust", "langPython", "langDocker", "langSwift", "langGo", "scanGitOnly"] as const) {
    if (payload[key] != null && (!Object.prototype.hasOwnProperty.call(saved, key) || saved[key] == null)) {
      next = { ...next, [key]: payload[key] };
    }
  }
  // lanAccess=false is omitted from the saved file; keep the value we wrote.
  if (
    payload.lanAccess != null &&
    (!Object.prototype.hasOwnProperty.call(saved, "lanAccess") || saved.lanAccess == null)
  ) {
    next = { ...next, lanAccess: payload.lanAccess };
  }
  return next;
}

function shouldRefreshProjects(next: { roots: string[]; scriptPatterns: ScriptPattern[] }): boolean {
  const current = dash.config;
  if (!current) return true;
  const rootsChanged =
    next.roots.length !== current.roots.length ||
    next.roots.some((root, index) => root !== current.roots[index]);
  const patternsChanged = JSON.stringify(next.scriptPatterns) !== JSON.stringify(current.scriptPatterns);
  return rootsChanged || patternsChanged;
}

export async function persist(next: {
  roots: string[];
  scriptPatterns: ScriptPattern[];
  portOverrides?: PortOverride[];
  configBridge?: ConfigBridgeMode;
  autoCheckUpdates?: boolean;
  logLimitMb?: number;
  autostartApps?: AutostartAppEntry[];
  desktopNotifications?: boolean;
  ignoredProjects?: string[];
  openIn?: import("../types").OpenInTargets;
  modelsIncludeDocs?: boolean;
  ahkPlugin?: boolean;
  langNode?: boolean;
  langRust?: boolean;
  langPython?: boolean;
  langDocker?: boolean;
  langSwift?: boolean;
  langGo?: boolean;
  scanGitOnly?: boolean;
  lanAccess?: boolean;
  lanPassword?: string;
  lanCurrentPassword?: string;
  clearLanPassword?: boolean;
}) {
  dash.error = null;
  const refreshProjects = shouldRefreshProjects(next);
  const payload = withOverrides(next);
  let previous: AppConfig | null = null;
  try {
    previous = cloneConfig();
  } catch {
    previous = null;
  }
  if (dash.config) patchConfig(payload);
  try {
    patchConfig(applySavedConfig(payload, await saveConfig(payload)));
    if (refreshProjects) applyProjectSnapshot(await fetchProjects());
  } catch (err: unknown) {
    if (previous) patchConfig(previous);
    dash.error = err instanceof Error ? err.message : "Could not save settings.";
  }
}

export async function addIgnoredProject(projectId: string) {
  if (!dash.config) return;
  const id = projectId.trim();
  if (!id) return;
  const current = dash.config.ignoredProjects ?? [];
  if (current.some((item) => pathsEqual(item, id))) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    ignoredProjects: [...current, id],
  });
}

export async function removeIgnoredProject(projectId: string) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    ignoredProjects: (dash.config.ignoredProjects ?? []).filter((item) => !pathsEqual(item, projectId)),
  });
}

export async function addRoot(event: Event) {
  event.preventDefault();
  const root = dash.rootDraft.trim();
  if (!root || !dash.config) return;
  if (dash.config.roots.some((existing) => existing.toLowerCase() === root.toLowerCase())) {
    dash.rootDraft = "";
    return;
  }
  await persist({ roots: [...dash.config.roots, root], scriptPatterns: dash.config.scriptPatterns });
  dash.rootDraft = "";
}

export async function removeRoot(root: string) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots.filter((item) => item !== root),
    scriptPatterns: dash.config.scriptPatterns,
  });
}

export async function addPattern(pattern: ScriptPattern) {
  if (!dash.config) return;
  const exists = dash.config.scriptPatterns.some(
    (item) =>
      item.kind === pattern.kind &&
      item.scope === pattern.scope &&
      item.pattern.toLowerCase() === pattern.pattern.toLowerCase(),
  );
  if (exists) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: [...dash.config.scriptPatterns, pattern],
  });
}

export async function removePattern(index: number) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns.filter((_, i) => i !== index),
  });
}

export async function browseFolder() {
  dash.error = null;
  try {
    const picked = await pickFolder();
    if (!picked?.path) return;
    dash.rootDraft = picked.path;
  } catch (err: unknown) {
    dash.error = err instanceof Error ? err.message : "Could not open the folder dialog.";
  }
}

export async function savePortOverrides(portOverrides: PortOverride[]) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    portOverrides,
  });
}

export async function setModelsIncludeDocs(enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    modelsIncludeDocs: enabled,
  });
}

export async function setAhkPlugin(enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    ahkPlugin: enabled,
  });
}

export type TechPluginKey = "langNode" | "langRust" | "langPython" | "langDocker" | "langSwift" | "langGo";

export async function setTechPlugin(key: TechPluginKey, enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    [key]: enabled,
  });
}

/** The Node.js plugin is one plugin behind one switch: both config keys move
 *  together in a single PUT. `langNode` keeps detection on/off; `configBridge`
 *  keeps the config-file port reading in the same state. */
export async function setNodePlugin(enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    langNode: enabled,
    configBridge: enabled ? "on" : "off",
  });
}

export async function setScanGitOnly(enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    scanGitOnly: enabled,
  });
}

export async function setLanAccess(enabled: boolean) {
  if (!dash.config) return;
  if (enabled && !dash.config.lanPasswordSet) {
    dash.error = t("settings.network.passwordRequired");
    return;
  }
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    lanAccess: enabled,
  });
}

export async function setLanPassword(password: string, currentPassword?: string) {
  if (!dash.config) return;
  const value = password.trim();
  if (!value) {
    dash.error = t("settings.network.passwordEmpty");
    return;
  }
  if ([...value].length < 12) {
    dash.error = t("settings.network.passwordTooShort");
    return;
  }
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    lanPassword: value,
    ...(currentPassword != null ? { lanCurrentPassword: currentPassword } : {}),
    lanAccess: dash.config.lanAccess ?? false,
  });
}

export async function clearLanPassword(currentPassword?: string) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    clearLanPassword: true,
    ...(currentPassword != null ? { lanCurrentPassword: currentPassword } : {}),
    lanAccess: false,
  });
}

export async function setDesktopNotifications(enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    desktopNotifications: enabled,
  });
}

export async function setOpenInTarget(kind: import("../types").OpenInKind, enabled: boolean) {
  if (!dash.config) return;
  const current = {
    terminal: dash.config.openIn?.terminal !== false,
    vscode: dash.config.openIn?.vscode !== false,
    cursor: dash.config.openIn?.cursor !== false,
    explorer: dash.config.openIn?.explorer !== false,
  };
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    openIn: { ...current, [kind]: enabled },
  });
}

export async function setAutoCheckUpdates(enabled: boolean) {
  if (!dash.config) return;
  await persist({
    roots: dash.config.roots,
    scriptPatterns: dash.config.scriptPatterns,
    autoCheckUpdates: enabled,
  });
}

export async function setLogLimitMb(limitMb: number) {
  if (!dash.config) return;
  const value = Math.min(100, Math.max(2, Math.round(limitMb)));
  dash.error = null;
  const previous = cloneConfig();
  patchConfig({ logLimitMb: value });
  try {
    const payload = withOverrides({
      roots: dash.config.roots,
      scriptPatterns: dash.config.scriptPatterns,
      logLimitMb: value,
    });
    patchConfig(await saveConfig(payload));
  } catch (err: unknown) {
    if (previous) patchConfig(previous);
    dash.error = err instanceof Error ? err.message : "Could not save settings.";
  }
}
