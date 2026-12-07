import type { HealthInfo, Run } from "../types";

export function formatAgeMs(ms: number | null | undefined): string {
  if (!ms) return "just now";
  const seconds = Math.max(0, Math.floor((Date.now() - ms) / 1000));
  if (seconds < 60) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 14) return `${days}d ago`;
  return new Date(ms).toLocaleDateString();
}

export function timeAgo(
  unix: number | null,
  translate: (key: string, vars?: Record<string, string | number>) => string,
): string {
  if (!unix) return translate("chrome.justNow");
  const seconds = Math.max(0, Math.floor(Date.now() / 1000 - unix));
  if (seconds < 60) return translate("chrome.justNow");
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return translate("chrome.ageMinutes", { count: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return translate("chrome.ageHours", { count: hours });
  const days = Math.floor(hours / 24);
  if (days < 14) return translate("chrome.ageDays", { count: days });
  return new Date(unix * 1000).toLocaleDateString();
}

export function formatUptime(startedAt: number | null | undefined, now = Date.now()): string {
  if (!startedAt) return "—";
  const seconds = Math.max(0, Math.floor((now - startedAt) / 1000));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = seconds % 60;
  if (hours > 0) return `${hours}h ${minutes}m`;
  if (minutes > 0) return `${minutes}m ${rest}s`;
  return `${rest}s`;
}

/** Human-readable exit / stop label for Overview and the details panel. */
export function runExitLabel(
  run: Pick<Run, "status" | "exitCode" | "stopRequested">,
  translate: (key: string, vars?: Record<string, string | number>) => string,
): string {
  if (run.status === "running") return translate("run.running");
  if (run.stopRequested) return translate("run.stopped");
  if (run.status === "failed") {
    if (run.exitCode == null) return translate("run.crashed");
    return translate("run.crashedCode", { code: run.exitCode });
  }
  if (run.exitCode === 0 || run.exitCode == null) return translate("run.finished");
  return translate("run.exitedCode", { code: run.exitCode });
}

export function healthLabel(
  health: HealthInfo | undefined | null,
  translate: (key: string, vars?: Record<string, string | number>) => string,
): string {
  if (!health) return translate("panel.status.idle");
  if (health.status === "unknown") return translate("health.unknown");
  if (health.status === "ok") return translate("health.ok");
  if (health.status === "fail") return translate("health.fail");
  return translate("health.noPort");
}

export function fmtPct(value: number | null | undefined, digits = 0): string {
  if (value == null || !Number.isFinite(value)) return "—";
  return `${value.toFixed(digits)}%`;
}

export function fmtBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return "—";
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  if (bytes >= 1024 ** 2) return `${Math.round(bytes / 1024 ** 2)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${Math.round(bytes)} B`;
}

export function formatCheckedAt(ts: number | null | undefined): string {
  if (!ts) return "";
  const date = new Date(ts);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleString("pl-PL", { hour: "2-digit", minute: "2-digit", day: "2-digit", month: "2-digit" });
}
