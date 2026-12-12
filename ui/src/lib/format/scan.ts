import { t } from "../i18n.svelte";
import type { ScanChange, ScanDiff } from "../types";

export function normalizeScanDiff(diff?: Partial<ScanDiff> | null): ScanDiff {
  return {
    added: Array.isArray(diff?.added) ? diff.added : [],
    removed: Array.isArray(diff?.removed) ? diff.removed : [],
    changed: Array.isArray(diff?.changed) ? diff.changed : [],
  };
}

export function changeLabel(item: ScanChange): string {
  if (item.kind === "script") {
    const label = `${item.part ?? item.project} · ${item.script}`;
    // Same source label recent/running rows use, so added/removed notices
    // distinguish a Node `dev` from a Python `dev`.
    return item.source === "python" ? `${label} · ${t("script.python")}` : label;
  }
  if (item.kind === "part") return item.part ? `${item.project} / ${item.part}` : item.project;
  return item.project;
}

export function changeSummary(diff?: Partial<ScanDiff> | null): string {
  const normalized = normalizeScanDiff(diff);
  const parts: string[] = [];
  if (normalized.added.length) parts.push(t("scan.change.new", { count: normalized.added.length }));
  if (normalized.changed.length) parts.push(t("scan.change.changed", { count: normalized.changed.length }));
  if (normalized.removed.length) parts.push(t("scan.change.removed", { count: normalized.removed.length }));
  const names = [...normalized.added, ...normalized.changed, ...normalized.removed].slice(0, 5).map(changeLabel);
  const extra = normalized.added.length + normalized.changed.length + normalized.removed.length - names.length;
  const list = names.join(", ") + (extra > 0 ? ` +${extra}` : "");
  return `${parts.join(", ")}${list ? ` — ${list}` : ""}`;
}
