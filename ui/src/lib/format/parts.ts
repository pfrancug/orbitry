import type { DetectedScript, PartRole, ProjectKind, ProjectPart, RepoGroup } from "../types";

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
