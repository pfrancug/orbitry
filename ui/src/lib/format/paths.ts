export function shortPath(path: string): string {
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  if (parts.length <= 3) return path;
  return parts.slice(-3).join(" / ");
}

export function pathsEqual(a: string, b: string): boolean {
  const normalize = (value: string) =>
    value.replaceAll("/", "\\").replace(/^\\\\\?\\/, "").replace(/\\+$/, "").toLowerCase();
  return normalize(a) === normalize(b);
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

export function isAbsolutePath(path: string): boolean {
  return /^(?:[a-zA-Z]:[\\/]|\\\\|\/)/.test(path);
}

export function joinPaths(base: string, rel: string): string {
  if (!rel) return base;
  if (isAbsolutePath(rel)) return rel;
  const sep = base.includes("\\") && !base.includes("/") ? "\\" : "/";
  return `${base.replace(/[\\/]+$/, "")}${sep}${rel.replace(/^[\\/]+/, "")}`;
}

export function pathWithin(child: string, parent: string): boolean {
  const c = normalizePathKey(child);
  const p = normalizePathKey(parent);
  return c === p || c.startsWith(`${p}/`);
}

export function relativizeTo(abs: string, root: string): string | null {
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
