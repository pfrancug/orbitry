import { tPlural } from "../i18n.svelte";
import type { AppWarning, Run } from "../types";

export function dedupeWarnings(warnings: AppWarning[]): AppWarning[] {
  const seen = new Set<string>();
  const out: AppWarning[] = [];
  for (const warning of warnings) {
    const key = [warning.code, warning.port ?? "", warning.partId ?? "", warning.runId ?? "", warning.message].join("|");
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(warning);
  }
  return out;
}

export function warningsForPart(partId: string, runs: Run[], global: AppWarning[] = []): AppWarning[] {
  const fromRuns = runs.flatMap((run) => (run.partId === partId ? (run.warnings ?? []) : []));
  const fromGlobal = global.filter((warning) => warning.partId === partId);
  return dedupeWarnings([...fromRuns, ...fromGlobal]);
}

export function warningsForRun(run: Run | null | undefined, global: AppWarning[] = []): AppWarning[] {
  if (!run) return [];
  const fromRun = run.warnings ?? [];
  const fromGlobal = global.filter(
    (warning) => warning.runId === run.id || (!warning.runId && warning.partId === run.partId),
  );
  return dedupeWarnings([...fromRun, ...fromGlobal]);
}

export function issueWarnings(warnings: AppWarning[]): AppWarning[] {
  return warnings.filter((warning) => warning.severity === "error" || warning.severity === "warning");
}

export function warningCountLabel(warnings: AppWarning[]): string | null {
  const issues = issueWarnings(warnings);
  const infos = warnings.filter((warning) => warning.severity === "info");
  const parts: string[] = [];
  if (issues.length) parts.push(String(issues.length));
  else if (infos.length) parts.push(String(infos.length));
  return parts[0] ?? null;
}

const CONFLICT_CODES = new Set(["port_conflict", "port_occupied_foreign"]);

export type WarningGroup = {
  code: string;
  severity: AppWarning["severity"];
  count: number;
  items: AppWarning[];
};

export function groupWarnings(warnings: AppWarning[]): WarningGroup[] {
  const order: string[] = [];
  const map = new Map<string, AppWarning[]>();
  for (const warning of warnings) {
    const list = map.get(warning.code);
    if (list) {
      list.push(warning);
    } else {
      order.push(warning.code);
      map.set(warning.code, [warning]);
    }
  }
  return order.map((code) => {
    const items = map.get(code) ?? [];
    const severity = items.some((item) => item.severity === "error")
      ? "error"
      : items.some((item) => item.severity === "warning")
        ? "warning"
        : "info";
    return { code, severity, count: items.length, items };
  });
}

export function warningSummaryLabel(warnings: AppWarning[]): string {
  const issues = issueWarnings(warnings);
  const infos = warnings.filter((warning) => warning.severity === "info");
  const conflicts = issues.filter((warning) => CONFLICT_CODES.has(warning.code)).length;
  const other = issues.length - conflicts;
  const parts: string[] = [];
  if (conflicts) parts.push(`${conflicts} ${tPlural("alerts.conflict", conflicts)}`);
  if (other) parts.push(`${other} ${tPlural("alerts.warning", other)}`);
  if (infos.length) parts.push(`${infos.length} ${tPlural("alerts.message", infos.length)}`);
  return parts.join(" · ");
}
