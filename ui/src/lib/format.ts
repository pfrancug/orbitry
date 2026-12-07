import type { AppConfig, AppWarning, DatabaseInfo, DetectedScript, HealthInfo, ModelUsage, OpenInKind, OpenInTargets, PartRole, PortInfo, ProjectKind, ProjectPart, RepoGroup, Run, ScanChange, ScanDiff } from "./types";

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

export function normalizeScanDiff(diff?: Partial<ScanDiff> | null): ScanDiff {
  return {
    added: Array.isArray(diff?.added) ? diff.added : [],
    removed: Array.isArray(diff?.removed) ? diff.removed : [],
    changed: Array.isArray(diff?.changed) ? diff.changed : [],
  };
}

export function changeLabel(item: ScanChange): string {
  if (item.kind === "script") return `${item.part ?? item.project} · ${item.script}`;
  if (item.kind === "part") return item.part ? `${item.project} / ${item.part}` : item.project;
  return item.project;
}

export function changeSummary(diff?: Partial<ScanDiff> | null): string {
  const normalized = normalizeScanDiff(diff);
  const parts: string[] = [];
  if (normalized.added.length) parts.push(`${normalized.added.length} new`);
  if (normalized.changed.length) parts.push(`${normalized.changed.length} changed`);
  if (normalized.removed.length) parts.push(`${normalized.removed.length} removed`);
  const names = [...normalized.added, ...normalized.changed, ...normalized.removed].slice(0, 5).map(changeLabel);
  const extra = normalized.added.length + normalized.changed.length + normalized.removed.length - names.length;
  const list = names.join(", ") + (extra > 0 ? ` +${extra}` : "");
  return `${parts.join(", ")}${list ? ` — ${list}` : ""}`;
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

export function shortPath(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  if (parts.length <= 3) return path;
  return parts.slice(-3).join(" / ");
}

export function isJsLike(kind: ProjectKind): boolean {
  // Pure AutoHotkey projects are never js-like (no Install / node_modules).
  return kind === "javascript" || kind === "mixed";
}

export function partTitle(part: ProjectPart): string {
  if (part.relativePath && part.relativePath !== ".") return part.relativePath;
  return part.name;
}

export function roleLabel(role: PartRole): string {
  if (role === "fe") return "FE";
  if (role === "be") return "BE";
  if (role === "shared") return "shared";
  if (role === "lib") return "lib";
  return "app";
}

export function formatPorts(ports: PortInfo[] | undefined): string {
  if (!ports?.length) return "";
  const unique = [...new Set(ports.map((item) => item.port))];
  return unique.map((port) => `:${port}`).join("  ");
}

export function preferredPort(ports: PortInfo[] | undefined): number | null {
  if (!ports?.length) return null;
  const rank = (source: PortInfo["source"]) =>
    source === "process" ? 6 : source === "log" ? 5 : source === "bridge" ? 4 : source === "flag" ? 3 : source === "env" ? 2 : source === "config" ? 1 : 0;
  const sorted = [...ports].sort((a, b) => rank(b.source) - rank(a.source) || a.port - b.port);
  return sorted[0]?.port ?? null;
}

export function portUrl(port: number, url?: string | null): string {
  return url || `http://localhost:${port}`;
}

export function isLivePort(port: PortInfo): boolean {
  return port.source === "process";
}

export function isExpectedSource(source: PortInfo["source"] | undefined): boolean {
  return source === "default" || source === "config" || source === "env" || source === "flag" || source === "bridge";
}

export function portsFor(part: ProjectPart, runs: Run[]): PortInfo[] {
  const live = runs.find((run) => run.status === "running" && run.partId === part.id);
  if (live?.ports?.length) return live.ports;
  const latest = runs.find((run) => run.partId === part.id && run.ports?.length);
  if (latest) return latest.ports;
  return part.ports ?? [];
}


function withPortNames(ports: PortInfo[], known?: PortInfo[] | null): PortInfo[] {
  if (!known?.length) return ports;
  return ports.map((item) => {
    const configNamed = known.find(
      (port) => port.port === item.port && Boolean(port.name?.trim()) && isExpectedSource(port.source),
    );
    if (configNamed?.name?.trim()) return { ...item, name: configNamed.name };
    if (item.name?.trim()) return item;
    const named = known.find((port) => port.port === item.port && Boolean(port.name?.trim()));
    return named ? { ...item, name: named.name } : item;
  });
}

export function pathsEqual(a: string, b: string): boolean {
  const normalize = (value: string) =>
    value.replaceAll("/", "\\").replace(/^\\\\\?\\/, "").replace(/\\+$/, "").toLowerCase();
  return normalize(a) === normalize(b);
}

/** Visible label for a port: its name, the script/role it belongs to, or its source. Never empty. */
export function portLabel(item: PortInfo, part?: ProjectPart | null, script?: string | null): string {
  const named = item.name?.trim();
  if (named) return named;
  const scriptName = script?.trim();
  if (scriptName) {
    const lower = scriptName.toLowerCase();
    if (lower === "dev" || lower.startsWith("dev:") || lower.startsWith("dev-") || lower.startsWith("dev_")) {
      return "dev";
    }
    if (lower.startsWith("preview")) return "preview";
    if (lower === "start" || lower.startsWith("start:") || lower.startsWith("start-")) return "start";
    if (lower.includes("api")) return "api";
    return scriptName;
  }
  if (part?.role === "be") return "api";
  if (part?.role === "fe") return "dev";
  switch (item.source) {
    case "default":
      return "default";
    case "config":
      return "config";
    case "env":
      return "server";
    case "flag":
      return "server";
    case "bridge":
      return "config";
    case "log":
      return "server";
    case "process":
      return "server";
    default:
      return item.source || "server";
  }
}

export function displayPorts(part: ProjectPart | null | undefined, runs: Run[], runningOnly = false): PortInfo[] {
  const live = part ? runs.find((run) => run.status === "running" && run.partId === part.id) : undefined;
  const known = [...(part?.ports ?? []), ...(live?.expectedPorts ?? []), ...(live?.ports ?? [])];
  if (live) {
    const process = (live.ports ?? []).filter((item) => item.source === "process");
    return withPortNames(dedupePorts(process), known);
  }
  if (runningOnly) return [];
  return withPortNames(dedupePorts(part?.ports ?? []), known);
}

export function displayRunPorts(run: Run | null | undefined, part?: ProjectPart | null): PortInfo[] {
  if (!run?.ports?.length) return [];
  const process = (run.ports ?? []).filter((item) => item.source === "process");
  const known = [...(part?.ports ?? []), ...(run.expectedPorts ?? []), ...(run.ports ?? [])];
  return withPortNames(dedupePorts(process), known);
}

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

export function polishCount(n: number, one: string, few: string, many: string): string {
  const abs = Math.abs(n);
  const mod10 = abs % 10;
  const mod100 = abs % 100;
  if (abs === 1) return `${n} ${one}`;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return `${n} ${few}`;
  return `${n} ${many}`;
}

export function warningSummaryLabel(warnings: AppWarning[]): string {
  const issues = issueWarnings(warnings);
  const infos = warnings.filter((warning) => warning.severity === "info");
  const conflicts = issues.filter((warning) => CONFLICT_CODES.has(warning.code)).length;
  const other = issues.length - conflicts;
  const parts: string[] = [];
  if (conflicts) parts.push(polishCount(conflicts, "konflikt", "konflikty", "konfliktów"));
  if (other) parts.push(polishCount(other, "ostrzeżenie", "ostrzeżenia", "ostrzeżeń"));
  if (infos.length) parts.push(polishCount(infos.length, "komunikat", "komunikaty", "komunikatów"));
  return parts.join(" · ");
}

function dedupePorts(ports: PortInfo[]): PortInfo[] {
  const seen = new Set<number>();
  const out: PortInfo[] = [];
  for (const item of ports) {
    if (seen.has(item.port)) continue;
    seen.add(item.port);
    out.push(item);
  }
  return out;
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

export function groupNameFor(partId: string, groups: RepoGroup[]): string {
  const group = groups.find((item) => (item.parts ?? []).some((part) => part.id === partId));
  return group?.name ?? "";
}

export function findPart(partId: string, groups: RepoGroup[]): ProjectPart | undefined {
  for (const group of groups) {
    const part = (group.parts ?? []).find((item) => item.id === partId);
    if (part) return part;
  }
  return undefined;
}

export function groupSearchText(group: RepoGroup): string {
  return [
    group.name,
    group.folder,
    group.path,
    group.framework ?? "",
    group.kind,
    group.git?.branch ?? "",
    ...(group.parts ?? []).flatMap((part) => [
      part.name,
      part.path,
      part.relativePath,
      part.framework ?? "",
      part.role,
      ...(part.scripts ?? []).map((script) => script.name),
      ...(part.ports ?? []).map((item) => String(item.port)),
      ...(part.databases ?? []).flatMap((db) => [
        db.engine,
        db.path ?? "",
        db.port != null ? String(db.port) : "",
      ]),
    ]),
  ]
    .join(" ")
    .toLowerCase();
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

export function isRunKind(kind: DetectedScript["kind"] | null | undefined): boolean {
  return kind === "dev" || kind === "preview";
}

/**
 * Autostart eligibility: run kinds (dev/preview), plus `other` scripts a
 * plugin marked autostart-eligible at registration (`autostartEligible`, see
 * `plugins/`). Build and generic `other` scripts stay ineligible, and a
 * blocked script is never picked. Mirrors `DetectedScript::is_autostart_eligible`
 * in the backend.
 */
export function isAutostartEligible(script: DetectedScript | null | undefined): boolean {
  if (!script || script.blockedReason?.trim()) return false;
  return isRunKind(script.kind) || (script.kind === "other" && script.autostartEligible === true);
}

export function runScripts(part: ProjectPart | null | undefined): DetectedScript[] {
  return allScripts(part).filter((script) => isRunKind(script.kind));
}

/**
 * Scripts eligible for autostart: run kinds (dev/preview) plus plugin-marked
 * `other` scripts, mirroring the backend resolver
 * (`DetectedScript::is_autostart_eligible` in crates/core/src/scripts.rs and
 * `resolve_script` / `default_autostart_script` in
 * crates/core/src/app_autostart.rs). Build, generic `other`, and blocked
 * scripts are excluded. Manual launching is unaffected: run buttons and the
 * script menu use allScripts()/primaryScript() exactly as before.
 */
export function runnableScripts(part: ProjectPart | null | undefined): DetectedScript[] {
  return allScripts(part).filter((script) => isAutostartEligible(script));
}

/**
 * Autostart default pick, mirroring the backend `default_autostart_script`:
 * first dev script, else first preview script, else first plugin-marked
 * script, else null when the part has no autostart-eligible script. There is
 * no fallback to the first script of any kind.
 */
export function defaultAutostartScript(part: ProjectPart | null | undefined): DetectedScript | null {
  const scripts = runnableScripts(part);
  return (
    scripts.find((script) => script.kind === "dev") ??
    scripts.find((script) => script.kind === "preview") ??
    scripts.find((script) => script.kind === "other" && script.autostartEligible === true) ??
    null
  );
}

/** All package.json scripts, collapsing identical command + cwd duplicates. */
export function allScripts(part: ProjectPart | null | undefined): DetectedScript[] {
  const seen = new Map<string, DetectedScript>();
  for (const script of part?.scripts ?? []) {
    const command = (script.command ?? "").trim().toLowerCase();
    const cwd = (script.cwd ?? "").trim().toLowerCase();
    const key = command
      ? `${command}|${cwd}`
      : `name:${script.name}|${cwd}|${script.source ?? ""}`;
    const existing = seen.get(key);
    if (!existing) {
      seen.set(key, script);
      continue;
    }
    // Prefer the app's own package over a workspace copy of the same command.
    if (existing.source === "workspace" && script.source !== "workspace") {
      seen.set(key, script);
    }
  }
  return [...seen.values()];
}

export function primaryScript(part: ProjectPart | null | undefined): DetectedScript | null {
  const scripts = allScripts(part);
  return (
    scripts.find((script) => script.kind === "dev") ??
    scripts.find((script) => script.kind === "preview") ??
    scripts.find((script) => script.kind !== "build") ??
    scripts[0] ??
    null
  );
}

export function scriptSourceDiffers(script: DetectedScript | null | undefined): boolean {
  return script?.source === "workspace" || script?.source === "ahk";
}

export function desktopOs(): "windows" | "mac" | "linux" {
  if (typeof navigator === "undefined") return "linux";
  const value = `${navigator.userAgent} ${navigator.platform}`;
  if (/Mac|iPhone|iPad/i.test(value)) return "mac";
  if (/Win/i.test(value)) return "windows";
  return "linux";
}

export function scriptLabel(script: DetectedScript): string {
  return script.label?.trim() || script.name;
}

/** Stable unique key for script lists. Package and workspace scripts can share a name and kind. */
export function scriptEachKey(script: DetectedScript, prefix = ""): string {
  return JSON.stringify([
    prefix,
    script.source ?? "",
    script.scope ?? "",
    script.kind,
    script.name,
    script.command ?? "",
    script.cwd ?? "",
  ]);
}

export function installCommand(part: ProjectPart | null | undefined): string {
  return `${part?.packageManager || "npm"} install`;
}

export function partDatabases(part: ProjectPart | null | undefined): DatabaseInfo[] {
  if (!part) return [];
  return dedupeDatabases(
    (Array.isArray(part.databases) ? part.databases : []).map((db) => ({
      db,
      basePath: part.path,
    })),
    part.path,
  );
}

export function groupDatabases(group: RepoGroup | null | undefined): DatabaseInfo[] {
  if (!group) return [];
  const items: { db: DatabaseInfo; basePath: string }[] = [];
  for (const part of group.parts ?? []) {
    for (const db of Array.isArray(part.databases) ? part.databases : []) {
      items.push({ db, basePath: part.path });
    }
  }
  return dedupeDatabases(items, group.path);
}

/** Normalize path separators for comparison (case-insensitive on Windows). */
export function normalizePathKey(path: string): string {
  return path
    .replace(/^\\\\\?\\/, "")
    .replace(/\\/g, "/")
    .replace(/\/+/g, "/")
    .replace(/\/$/, "")
    .toLowerCase();
}

function isAbsolutePath(path: string): boolean {
  return /^(?:[a-zA-Z]:[\\/]|\\\\|\/)/.test(path);
}

function joinPaths(base: string, rel: string): string {
  if (!rel) return base;
  if (isAbsolutePath(rel)) return rel;
  const sep = base.includes("\\") && !base.includes("/") ? "\\" : "/";
  return `${base.replace(/[\\/]+$/, "")}${sep}${rel.replace(/^[\\/]+/, "")}`;
}

function pathWithin(child: string, parent: string): boolean {
  const c = normalizePathKey(child);
  const p = normalizePathKey(parent);
  return c === p || c.startsWith(`${p}/`);
}

function relativizeTo(abs: string, root: string): string | null {
  const a = normalizePathKey(abs);
  const r = normalizePathKey(root);
  if (a === r) return "";
  if (!a.startsWith(`${r}/`)) return null;
  // Preserve forward slashes for display.
  return abs
    .replace(/\\/g, "/")
    .slice(root.replace(/\\/g, "/").replace(/\/$/, "").length)
    .replace(/^\//, "");
}

function dbContextScore(db: DatabaseInfo): number {
  let score = 0;
  if (db.path) score += 2 + db.path.length;
  if (db.port != null) score += 3;
  if (db.host) score += 1;
  if (db.detail) score += 1;
  if (db.sizeBytes != null) score += 1;
  const source = String(db.source || "");
  if (source === "file" || source === "env" || source === "compose" || source === "prisma") score += 2;
  if (source === "dependency") score -= 1;
  return score;
}

function preferDatabase(a: DatabaseInfo, b: DatabaseInfo): DatabaseInfo {
  const sa = dbContextScore(a);
  const sb = dbContextScore(b);
  if (sa !== sb) return sa >= sb ? a : b;
  const ap = a.path?.length ?? 0;
  const bp = b.path?.length ?? 0;
  return ap >= bp ? a : b;
}

/**
 * Dedupe databases by canonical absolute file path, or by engine+host+port for
 * server DBs. Keeps the entry with the most context and prefers a path relative
 * to `displayRoot` when one can be derived.
 */
export function dedupeDatabases(
  items: { db: DatabaseInfo; basePath: string }[],
  displayRoot?: string | null,
): DatabaseInfo[] {
  type Slot = { db: DatabaseInfo; abs?: string };
  const byKey = new Map<string, Slot>();

  for (const { db, basePath } of items) {
    const engine = (db.engine || "").toLowerCase();
    let key: string;
    let abs: string | undefined;
    if (db.path) {
      abs = joinPaths(basePath, db.path);
      key = `file:${normalizePathKey(abs)}`;
    } else {
      const host = (db.host || "localhost").toLowerCase();
      key = `server:${engine}|${host}|${db.port ?? ""}`;
    }

    const existing = byKey.get(key);
    if (!existing) {
      byKey.set(key, { db: { ...db }, abs });
      continue;
    }
    const winner = preferDatabase(existing.db, db);
    byKey.set(key, { db: { ...winner }, abs: existing.abs ?? abs });
  }

  const out: DatabaseInfo[] = [];
  for (const slot of byKey.values()) {
    const db = { ...slot.db };
    if (slot.abs && displayRoot) {
      const rel = relativizeTo(slot.abs, displayRoot);
      if (rel != null && rel.length) db.path = rel;
    }
    out.push(db);
  }

  out.sort((a, b) => {
    const ae = (a.engine || "").toLowerCase();
    const be = (b.engine || "").toLowerCase();
    return ae.localeCompare(be) || (a.port ?? 0) - (b.port ?? 0) || (a.path || "").localeCompare(b.path || "");
  });
  return out;
}

/** Map a model usage to the scanned project that owns it, when one exists. */
export function scannedProjectNameForUsage(
  usage: ModelUsage,
  groups: RepoGroup[] | null | undefined,
): string {
  const candidates = [usage.projectPath, usage.projectId, ...(usage.files ?? [])]
    .map((item) => (item ?? "").trim())
    .filter(Boolean);

  let best: { name: string; len: number } | null = null;
  for (const group of groups ?? []) {
    const roots = [group.path, group.id].filter(Boolean);
    for (const candidate of candidates) {
      for (const root of roots) {
        if (pathsEqual(candidate, root) || pathWithin(candidate, root)) {
          const len = normalizePathKey(root).length;
          if (!best || len > best.len) best = { name: group.name, len };
        }
      }
    }
  }
  if (best?.name) return best.name;

  const fallback = (usage.projectPath || usage.projectId || usage.projectName || "").trim();
  if (!fallback) return "";
  const parts = fallback.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts[parts.length - 1] || fallback;
}

export function databaseEngineLabel(engine: string | null | undefined): string {
  const value = (engine || "").toLowerCase();
  switch (value) {
    case "postgres":
    case "postgresql":
      return "Postgres";
    case "mysql":
      return "MySQL";
    case "mariadb":
      return "MariaDB";
    case "mongodb":
    case "mongo":
      return "MongoDB";
    case "redis":
      return "Redis";
    case "sqlite":
      return "SQLite";
    case "sqlserver":
      return "SQL Server";
    case "cockroachdb":
      return "CockroachDB";
    case "clickhouse":
      return "ClickHouse";
    case "elasticsearch":
      return "Elasticsearch";
    default:
      return engine?.trim() || "DB";
  }
}

export function databaseSourceLabel(source: DatabaseInfo["source"] | null | undefined): string {
  switch (source) {
    case "env":
      return "env";
    case "prisma":
      return "prisma";
    case "compose":
      return "compose";
    case "dependency":
      return "deps";
    case "file":
      return "file";
    default:
      return source ? String(source) : "";
  }
}

export function databaseSummary(db: DatabaseInfo): string {
  const bits = [databaseEngineLabel(db.engine)];
  if (db.port) bits.push(`:${db.port}`);
  else if (db.path) bits.push(db.path);
  return bits.join(" ");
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
