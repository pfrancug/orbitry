import { isIgnoredPart, isIgnoredProject } from "../dashboard/visibility.svelte";
import { t, tPlural } from "../i18n.svelte";
import type { AppWarning, RepoGroup, Run } from "../types";
import { findPart, groupNameFor, partTitle } from "./parts";
import { runExitLabel } from "./values";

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

export type ProblemSource = "data" | "run" | "scan";

/**
 * One entry counted by the Overview Problems KPI: an issue warning, a failed
 * run, or a running run whose health failed without a `health_fail` warning.
 * The KPI count is exactly `problemItems(...).length`, so the detail list can
 * never drift from the number. Warnings carry no timestamp in the payload, so
 * `at` stays null for them; run-based items use the run/health timestamps.
 */
export type ProblemItem = {
  key: string;
  source: ProblemSource;
  code: string;
  severity: AppWarning["severity"];
  message: string;
  /** Localized name of the corrupt store for `corrupt_*` warnings. */
  corruptLabel?: string | null;
  hint?: string | null;
  meta?: string | null;
  projectLabel: string;
  partLabel?: string | null;
  partId?: string | null;
  runId?: string | null;
  script?: string | null;
  port?: number | null;
  at?: number | null;
};

const CORRUPT_LABEL_KEYS: Record<string, string> = {
  corrupt_config: "alerts.corrupt.config",
  corrupt_runs: "alerts.corrupt.runs",
  corrupt_scan_cache: "alerts.corrupt.scanCache",
  corrupt_sessions: "alerts.corrupt.sessions",
  corrupt_models_cache: "alerts.corrupt.modelsCache",
};

function corruptLabelFor(code: string): string | null {
  const key = CORRUPT_LABEL_KEYS[code];
  return key ? t(key) : null;
}

export function problemItems(
  warnings: AppWarning[] | null | undefined,
  runs: Run[],
  groups: RepoGroup[],
): ProblemItem[] {
  const deduped = dedupeWarnings(warnings ?? []);
  const items: ProblemItem[] = [];
  // An ignored project is muted on every surface: its run-derived problems
  // must not reach the KPI count or the detail list either.
  const runIgnored = (run: Run): boolean =>
    isIgnoredPart(run.partId) || isIgnoredProject(groupNameFor(run.partId, groups));

  for (const warning of issueWarnings(deduped)) {
    const corruptLabel = corruptLabelFor(warning.code);
    const source: ProblemSource = corruptLabel || warning.code.startsWith("corrupt_")
      ? "data"
      : warning.runId
        ? "run"
        : "scan";
    const part = warning.partId ? findPart(warning.partId, groups) : undefined;
    const run = warning.runId ? runs.find((item) => item.id === warning.runId) : undefined;
    const projectLabel =
      warning.project?.trim() ||
      (warning.partId ? groupNameFor(warning.partId, groups) : "") ||
      (source === "data" ? t("alerts.problems.dataGroup") : "") ||
      warning.partName ||
      t("alerts.problems.other");
    items.push({
      key: `warning:${warning.code}:${warning.port ?? ""}:${warning.partId ?? ""}:${warning.runId ?? ""}:${warning.message}`,
      source,
      code: warning.code,
      severity: warning.severity,
      message: warning.message,
      corruptLabel,
      hint: warning.hint ?? null,
      projectLabel,
      partLabel: warning.partName || (part ? partTitle(part) : null),
      partId: warning.partId ?? null,
      runId: warning.runId ?? null,
      script: run?.script ?? null,
      port: warning.port ?? null,
      at: null,
    });
  }

  for (const run of runs.filter((item) => item.status === "failed" && !runIgnored(item))) {
    const part = findPart(run.partId, groups);
    const partLabel = (part ? partTitle(part) : null) || run.partName;
    items.push({
      key: `failed:${run.id}`,
      source: "run",
      code: "failed_run",
      severity: "error",
      message: t("alerts.problems.failedRun", { name: partLabel, script: run.script }),
      meta: runExitLabel(run, t),
      projectLabel: groupNameFor(run.partId, groups) || run.partName,
      partLabel,
      partId: run.partId,
      runId: run.id,
      script: run.script,
      at: run.endedAt ?? run.startedAt ?? null,
    });
  }

  for (const run of runs.filter(
    (item) => item.status === "running" && item.health?.status === "fail" && !runIgnored(item),
  )) {
    const alreadyWarned = deduped.some(
      (warning) =>
        warning.code === "health_fail" &&
        (warning.runId === run.id || (!warning.runId && warning.partId === run.partId)),
    );
    if (alreadyWarned) continue;
    const part = findPart(run.partId, groups);
    const partLabel = (part ? partTitle(part) : null) || run.partName;
    const failingPorts = (run.health.ports ?? [])
      .filter((port) => port.status === "fail")
      .map((port) => port.port);
    items.push({
      key: `health:${run.id}`,
      source: "run",
      code: "health_fail",
      severity: "warning",
      message: t("alerts.problems.healthFail", { name: partLabel, script: run.script }),
      meta: failingPorts.length ? `${t("overview.col.port")}: ${failingPorts.join(", ")}` : null,
      projectLabel: groupNameFor(run.partId, groups) || run.partName,
      partLabel,
      partId: run.partId,
      runId: run.id,
      script: run.script,
      at: run.health.checkedAt ?? run.startedAt ?? null,
    });
  }

  return items;
}
