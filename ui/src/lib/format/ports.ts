import type { PortInfo, ProjectPart, Run } from "../types";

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
