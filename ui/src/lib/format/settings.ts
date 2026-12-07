import type { AppConfig, OpenInKind, OpenInTargets } from "../types";

export function desktopOs(): "windows" | "mac" | "linux" {
  if (typeof navigator === "undefined") return "linux";
  const value = `${navigator.userAgent} ${navigator.platform}`;
  if (/Mac|iPhone|iPad/i.test(value)) return "mac";
  if (/Win/i.test(value)) return "windows";
  return "linux";
}

/** Resolve Open-in visibility; missing config or fields default to visible. */
export function resolveOpenIn(config?: AppConfig | null): Required<OpenInTargets> {
  const prefs = config?.openIn;
  return {
    terminal: prefs?.terminal !== false,
    vscode: prefs?.vscode !== false,
    cursor: prefs?.cursor !== false,
    explorer: prefs?.explorer !== false,
  };
}

export function openInEnabled(config: AppConfig | null | undefined, kind: OpenInKind): boolean {
  return resolveOpenIn(config)[kind];
}

export function anyOpenInEnabled(config?: AppConfig | null): boolean {
  const prefs = resolveOpenIn(config);
  return prefs.terminal || prefs.vscode || prefs.cursor || prefs.explorer;
}
