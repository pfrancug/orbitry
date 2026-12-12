#!/usr/bin/env node
/**
 * CI UI smoke: serve ui/dist with mock APIs, open every dashboard route in
 * headless Chromium, and assert overlay + scroll behavior.
 *
 * Run from the repo root after `npm run build` in ui/:
 *   node scripts/ui-smoke.mjs
 */
import http from "node:http";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DIST = path.join(ROOT, "ui", "dist");
const ROUTES = ["/", "/projects", "/databases", "/models", "/logs", "/settings"];

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
  ".json": "application/json",
  ".woff2": "font/woff2",
  ".map": "application/json",
};

// Latest snapshot replayed on /api/scan/events connect, mirroring the real
// server's scan_progress_payload() for a finished scan (scanComplete clears
// the UI scan-progress surface; see handle_scan_progress in the Rust server).
const scanCompletePayload = {
  type: "scanProgress",
  phase: "contents",
  catalogsFound: 0,
  catalogsTotal: null,
  catalogsDone: null,
  areas: [
    { key: "applications", state: "done", found: 0, error: null },
    { key: "databases", state: "done", found: 0, error: null },
    { key: "models", state: "done", found: 0, error: null },
  ],
  scanComplete: true,
};

const scanDiff = {
  added: [
    {
      kind: "part",
      project: "demo-app",
      projectId: "demo-app",
      part: "web",
      partId: "demo-app/web",
      detail: "new app",
    },
  ],
  removed: [],
  changed: [],
};

// Representative warnings served identically by /api/projects and /api/runs
// (the real server merges the same inventory/data warnings into both), so
// the Overview Problems KPI must dedupe them, not count them twice. One
// project warning, one conflicting-run warning, and one corrupt_* data
// warning with no project/part identity.
const mockWarnings = [
  {
    code: "port_conflict",
    severity: "error",
    message: "Port 5173 is used by web and server at the same time.",
    hint: "Stop one of the apps or give each a unique port.",
    port: 5173,
    runId: "run-demo-dev",
    partId: "demo-app/web",
    partName: "web",
    project: "demo-app",
  },
  {
    code: "expected_port_missing",
    severity: "warning",
    message: "Configured port 8080 is not listening on inventory-api.",
    hint: "The process may still be starting, or another service took the port.",
    port: 8080,
    partId: "inventory-api",
    partName: "inventory-api",
    project: "inventory-api",
  },
  {
    code: "corrupt_sessions",
    severity: "error",
    message: "Saved sign-in sessions could not be loaded; you may need to sign in again.",
    hint: "sessions file could not be parsed",
  },
];

const models = [];
for (let i = 0; i < 24; i += 1) {
  models.push({
    name: `demo-model-${String(i + 1).padStart(2, "0")}`,
    id: `sha256:${"ab".repeat(8)}${i}`,
    sizeBytes: (24 - i) * 1024 * 1024 * 80,
    modifiedAt: 1_700_000_000_000 - i * 86_400_000,
    usedBy:
      i % 4 === 0
        ? [
            {
              projectId: "demo-app",
              projectName: "demo-app",
              projectPath: "/path/to/projects/demo-app",
              files: ["/path/to/projects/demo-app/src/lib/models.ts"],
            },
          ]
        : i % 4 === 1
          ? [
              {
                projectId: "analytics-pipeline-service",
                projectName: "analytics-pipeline-service-with-a-very-long-name",
                projectPath: "/path/to/projects/analytics-pipeline-service",
              },
            ]
          : [],
  });
}


const configState = {
  roots: ["/path/to/projects"],
  scriptPatterns: [],
  defaultPatterns: [{ kind: "dev", pattern: "dev" }],
  portOverrides: [],
  configBridge: "off",
  autoCheckUpdates: false,
  logLimitMb: 10,
  autostartApps: [{ partId: "demo-app/web", script: "dev" }],
  desktopNotifications: false,
  ignoredProjects: [],
  ahkPlugin: true,
  langNode: true,
  langRust: true,
  langPython: true,
  langDocker: true,
  langSwift: true,
  langGo: true,
  scanGitOnly: true,
  bridgeStatus: { state: "disabled", label: "disabled", available: false, node: true, plugin: true, nodeVersion: "22.11.0", nodePath: "/usr/local/bin/node" },
  ahkStatus: {
    enabled: true,
    available: false,
    windows: false,
    installed: false,
    label: "Windows only",
    state: "windows-only",
    reason: "AutoHotkey runs on Windows only.",
    interpreters: [
      { version: "v1", installed: false, path: null },
      { version: "v2", installed: false, path: null },
    ],
  },
  plugins: [
    {
      id: "config-bridge", uiId: "nodejs", labelKey: "settings.plugin.node", kind: "external-node",
      configKey: "configBridge", windowsOnly: false, directory: "config-bridge",
      enabled: false, available: false, state: "disabled", label: "disabled",
      runtime: { tool: "node", version: "22.11.0", found: true, path: "/usr/local/bin/node" },
      bridge: { mode: "off", state: "disabled", label: "disabled", available: false, node: true, plugin: true, nodeVersion: "22.11.0", nodePath: "/usr/local/bin/node" },
    },
    {
      id: "ahk", uiId: "ahk", labelKey: "settings.plugin.ahk", kind: "native",
      configKey: "ahkPlugin", windowsOnly: true, directory: "ahk",
      enabled: true, available: false, state: "windows-only", label: "Windows only",
      runtime: { tool: "AutoHotkey", version: null, found: false, path: null, detail: "windows-only" },
      ahk: { enabled: true, available: false, windows: false, installed: false, label: "Windows only", state: "windows-only", reason: "AutoHotkey runs on Windows only.", interpreters: [{ version: "v1", installed: false, path: null }, { version: "v2", installed: false, path: null }] },
    },
    ...[
      ["node", "settings.plugin.langNode", "langNode", { tool: "node", version: "22.11.0", found: true, path: null }],
      ["rust", "settings.plugin.langRust", "langRust", { tool: "rustc", version: "1.82.0", found: true, path: null }],
      ["python", "settings.plugin.langPython", "langPython", { tool: "python", version: null, found: false, path: null }],
      // Deliberately absurd path so the smoke test can prove the details
      // disclosure truncates it instead of painting past the card edge.
      ["docker", "settings.plugin.langDocker", "langDocker", { tool: "docker", version: "27.3.1", found: true, path: "/var/lib/docker/overlay2/abcdef0123456789abcdef0123456789/merged/usr/local/bin/docker-with-a-very-long-tail-name", detail: "daemon-unreachable" }],
      ["swift", "settings.plugin.langSwift", "langSwift", null],
      ["go", "settings.plugin.langGo", "langGo", null],
    ].map(([id, labelKey, configKey, runtime]) => ({
      id, uiId: id, labelKey, kind: "native", configKey, windowsOnly: false, directory: id,
      enabled: true, available: true, state: "available", label: "available",
      ...(runtime ? { runtime } : {}),
    })),
  ],
  autostart: { enabled: true, stale: false },
  lanAccess: false,
  lanPasswordSet: false,
  lanUrls: ["http://192.168.1.10:4280"],
  lanBound: false,
  lanRestartRequired: false,
};

function serializeConfig() {
  const body = { ...configState };
  if (!body.ignoredProjects.length) {
    const { ignoredProjects, ...rest } = body;
    return rest;
  }
  return body;
}

function applyConfigPut(body) {
  if (Array.isArray(body.roots)) configState.roots = body.roots;
  if (Array.isArray(body.scriptPatterns)) configState.scriptPatterns = body.scriptPatterns;
  if (Object.prototype.hasOwnProperty.call(body, "ignoredProjects")) {
    configState.ignoredProjects = Array.isArray(body.ignoredProjects) ? body.ignoredProjects : [];
  }
  if (body.configBridge != null) configState.configBridge = body.configBridge;
  if (body.autoCheckUpdates != null) configState.autoCheckUpdates = body.autoCheckUpdates;
  if (body.logLimitMb != null) configState.logLimitMb = body.logLimitMb;
  if (body.desktopNotifications != null) configState.desktopNotifications = body.desktopNotifications;
  if (body.ahkPlugin != null) {
    configState.ahkPlugin = body.ahkPlugin;
    configState.ahkStatus = {
      ...configState.ahkStatus,
      enabled: Boolean(body.ahkPlugin),
      label: body.ahkPlugin ? configState.ahkStatus.label : "disabled",
      state: body.ahkPlugin ? configState.ahkStatus.state : "disabled",
    };
  }
  for (const key of ["langNode", "langRust", "langPython", "langDocker", "langSwift", "langGo", "scanGitOnly"]) {
    if (body[key] != null) {
      configState[key] = Boolean(body[key]);
      const entry = (configState.plugins ?? []).find((item) => item.configKey === key);
      if (entry) {
        entry.enabled = Boolean(body[key]);
        entry.available = Boolean(body[key]);
        entry.state = body[key] ? "available" : "disabled";
        entry.label = body[key] ? "available" : "disabled";
      }
    }
  }
  if (Object.prototype.hasOwnProperty.call(body, "autostartApps")) {
    configState.autostartApps = Array.isArray(body.autostartApps) ? body.autostartApps : [];
  }
}

function part(base) {
  return {
    version: "1.0.0",
    nodeModules: true,
    parent: null,
    relativePath: ".",
    git: { branch: "main", commit: "abc1234", dirty: false },
    build: { built: true, dir: "dist", stale: false, lastBuiltAt: 1_700_000_000_000 },
    scripts: [
      { name: "dev", kind: "dev", scope: "fe", command: "npm run dev", cwd: base.path },
    ],
    ports: [],
    databases: [],
    ...base,
  };
}

const mocks = {
  "GET /api/projects": {
    groups: [
      {
        id: "demo-app",
        path: "/path/to/projects/demo-app",
        name: "demo-app",
        folder: "demo-app",
        version: "1.0.0",
        kind: "node",
        framework: "sveltekit",
        git: { branch: "main", commit: "abc1234", dirty: false },
        build: { built: true, dir: "dist", stale: false, lastBuiltAt: 1_700_000_000_000 },
        nodeModules: true,
        parts: [
          part({
            id: "demo-app/web",
            name: "web",
            path: "/path/to/projects/demo-app",
            role: "fe",
            kind: "node",
            framework: "sveltekit",
            aiDependencies: ["ai", "@ai-sdk/openai", "openai"],
            databases: [
              { engine: "sqlite", source: "file", path: "prisma/dev.db", sizeBytes: 2_458_624 },
              { engine: "postgres", source: "compose", host: "localhost", port: 5432, detail: "compose.yml:db" },
              { engine: "redis", source: "env", host: "localhost", port: 6379 },
            ],
          }),
        ],
      },
      {
        id: "analytics-pipeline-service",
        path: "/path/to/projects/analytics-pipeline-service",
        name: "analytics-pipeline-service-with-a-very-long-name",
        folder: "analytics-pipeline-service",
        version: "2.4.1",
        kind: "node",
        framework: "next",
        git: { branch: "main", commit: "def5678", dirty: true },
        build: { built: true, dir: ".next", stale: false, lastBuiltAt: 1_700_000_000_000 },
        nodeModules: true,
        parts: [
          part({
            id: "analytics-pipeline-service",
            name: "analytics-pipeline-service-with-a-very-long-name",
            path: "/path/to/projects/analytics-pipeline-service",
            role: "root",
            kind: "node",
            framework: "next",
            aiDependencies: ["langchain", "@anthropic-ai/sdk"],
            databases: [
              {
                engine: "sqlite",
                source: "file",
                path: "server/data/tracker.db",
                sizeBytes: 21 * 1024 * 1024,
              },
              {
                engine: "postgres",
                source: "env",
                host: "localhost",
                port: 5433,
                detail: ".env",
              },
              {
                engine: "mongodb",
                source: "compose",
                host: "localhost",
                port: 27017,
                detail: "docker-compose.yml:mongo",
              },
            ],
          }),
          part({
            id: "analytics-pipeline-service/server",
            name: "server",
            path: "/path/to/projects/analytics-pipeline-service/server",
            role: "be",
            kind: "node",
            framework: null,
            relativePath: "server",
            databases: [
              {
                engine: "sqlite",
                source: "file",
                path: "data/tracker.db",
                sizeBytes: 21 * 1024 * 1024,
              },
            ],
          }),
        ],
      },
      {
        id: "inventory-api",
        path: "/path/to/projects/inventory-api",
        name: "inventory-api",
        folder: "inventory-api",
        version: "0.9.0",
        kind: "rust",
        framework: "rust",
        git: { branch: "develop", commit: "cafe001", dirty: false },
        build: { built: true, dir: "target", stale: false, lastBuiltAt: 1_700_000_000_000 },
        nodeModules: false,
        parts: [
          part({
            id: "inventory-api",
            name: "inventory-api",
            path: "/path/to/projects/inventory-api",
            role: "be",
            kind: "rust",
            framework: "rust",
            databases: [
              {
                engine: "sqlite",
                source: "file",
                path: "storage/very/deeply/nested/path/to/production-mirror.sqlite3",
                sizeBytes: 180 * 1024 * 1024,
              },
              { engine: "mysql", source: "env", host: "localhost", port: 3306 },
            ],
          }),
        ],
      },
      {
        id: "notes-desktop",
        path: "/path/to/projects/notes-desktop",
        name: "notes-desktop",
        folder: "notes-desktop",
        version: "3.1.0",
        kind: "node",
        framework: "electron",
        git: { branch: "main", commit: "bead222", dirty: false },
        build: { built: false, dir: "dist", stale: true, lastBuiltAt: null },
        nodeModules: true,
        parts: [
          part({
            id: "notes-desktop",
            name: "notes-desktop",
            path: "/path/to/projects/notes-desktop",
            role: "root",
            kind: "node",
            framework: "electron",
            databases: [
              { engine: "sqlite", source: "file", path: "app.db", sizeBytes: 512_000 },
            ],
          }),
        ],
      },
      {
        id: "ComfyUI",
        path: "C:\\Users\\Piotr\\Projects\\ComfyUI",
        name: "ComfyUI",
        folder: "ComfyUI",
        version: null,
        kind: "python",
        framework: null,
        git: { branch: "master", commit: "c0ffee1", dirty: true },
        build: { built: false, dir: null, stale: false, lastBuiltAt: null },
        nodeModules: false,
        parts: [
          part({
            id: "ComfyUI",
            name: "ComfyUI",
            path: "C:\\Users\\Piotr\\Projects\\ComfyUI",
            role: "root",
            kind: "python",
            framework: null,
            nodeModules: false,
            aiDependencies: ["comfyui", "torch", "diffusers", "transformers"],
            databases: [],
            scripts: [{ name: "main", kind: "dev", scope: "be", command: "python main.py", cwd: "C:\\Users\\Piotr\\Projects\\ComfyUI" }],
          }),
        ],
      },
      {
        id: "orbit-ios",
        path: "/path/to/projects/orbit-ios",
        name: "orbit-ios",
        folder: "orbit-ios",
        version: "1.2.0",
        kind: "swift",
        framework: "xcodegen",
        git: { branch: "main", commit: "a1b2c3d", dirty: false },
        build: { built: false, dir: null, stale: false, lastBuiltAt: null },
        nodeModules: false,
        parts: [
          part({
            id: "orbit-ios",
            name: "orbit-ios",
            path: "/path/to/projects/orbit-ios",
            role: "root",
            kind: "swift",
            framework: "xcodegen",
            nodeModules: false,
            scripts: [],
            databases: [
              {
                engine: "coredata",
                source: "file",
                path: "App/Model.xcdatamodeld",
                detail: "Core Data model",
              },
              { engine: "sqlite", source: "dependency", detail: "package manifest" },
            ],
            aiDependencies: [],
          }),
        ],
      },
      {
        id: "scratch-notes",
        path: "/path/to/projects/scratch-notes",
        name: "scratch-notes",
        folder: "scratch-notes",
        version: null,
        kind: "generic",
        framework: null,
        git: { branch: "main", commit: "deadbeef", dirty: true },
        build: { built: false, dir: null, stale: false, lastBuiltAt: null },
        nodeModules: false,
        parts: [
          part({
            id: "scratch-notes",
            name: "scratch-notes",
            path: "/path/to/projects/scratch-notes",
            role: "root",
            kind: "generic",
            framework: null,
            nodeModules: false,
            scripts: [],
            databases: [],
            aiDependencies: [],
          }),
        ],
      },
    ],
    warnings: mockWarnings,
    scan: {
      state: "fresh",
      stale: false,
      scannedAt: Date.now(),
      startedAt: Date.now() - 1000,
      diff: scanDiff,
      error: null,
    },
    compose: [
      {
        projectId: "demo-app",
        projectName: "demo-app",
        workdir: "/path/to/projects/demo-app",
        file: "/path/to/projects/demo-app/compose.yaml",
        dockerAvailable: false,
        services: [{ name: "web", state: "exited", ports: ["3000:3000"] }],
      },
    ],
  },
  "GET /api/config": null,
  "GET /api/runs": {
    runs: [
      {
        id: "run-demo-dev",
        partId: "demo-app/web",
        partName: "web",
        partPath: "/path/to/projects/demo-app/web",
        script: "dev",
        command: "npm run dev",
        cwd: "/path/to/projects/demo-app/web",
        pid: 4242,
        status: "running",
        exitCode: null,
        startedAt: Date.now() - 60_000,
        endedAt: null,
        ports: [{ port: 5173, source: "default", url: "http://127.0.0.1:5173" }],
        health: { status: "ok", url: "http://127.0.0.1:5173", checkedAt: Date.now() },
      },
      {
        id: "run-demo-build",
        partId: "demo-app/web",
        partName: "web",
        partPath: "/path/to/projects/demo-app/web",
        script: "build",
        command: "npm run build",
        cwd: "/path/to/projects/demo-app/web",
        pid: null,
        status: "exited",
        exitCode: 0,
        stopRequested: true,
        startedAt: Date.now() - 120_000,
        endedAt: Date.now() - 30_000,
        ports: [],
        health: { status: "unknown", url: null, checkedAt: null },
      },
      {
        id: "run-inventory-dev-failed",
        partId: "inventory-api",
        partName: "inventory-api",
        partPath: "/path/to/projects/inventory-api",
        script: "dev",
        command: "cargo run",
        cwd: "/path/to/projects/inventory-api",
        pid: null,
        status: "failed",
        exitCode: 1,
        startedAt: Date.now() - 180_000,
        endedAt: Date.now() - 150_000,
        ports: [],
        health: { status: "unknown", url: null, checkedAt: null },
      },
      {
        id: "run-analytics-server-healthfail",
        partId: "analytics-pipeline-service/server",
        partName: "server",
        partPath: "/path/to/projects/analytics-pipeline-service/server",
        script: "dev",
        command: "npm run dev",
        cwd: "/path/to/projects/analytics-pipeline-service/server",
        pid: 5151,
        status: "running",
        exitCode: null,
        startedAt: Date.now() - 90_000,
        endedAt: null,
        ports: [],
        health: {
          status: "fail",
          url: "http://127.0.0.1:8080",
          checkedAt: Date.now() - 5_000,
          ports: [{ port: 8080, status: "fail", url: "http://127.0.0.1:8080" }],
        },
      },
    ],
    warnings: mockWarnings,
  },
  "GET /api/version": { current: "0.6.0", latest: "0.6.0", updateAvailable: false, dev: true },
  "GET /api/update/status": { current: "0.6.0", latest: "0.6.0", updateAvailable: false, dev: true },
  "GET /api/tools": { vscodeInstalled: false },
  "GET /api/metrics": {
    sampledAt: Date.now(),
    system: { cpuPct: 4, memUsed: 4 * 1024 * 1024 * 1024, memTotal: 16 * 1024 * 1024 * 1024 },
    runs: {},
    history: { cpu: [2, 3, 4, 3], memPct: [20, 21, 22, 21] },
  },
  "GET /api/models": {
    scan: { state: "fresh", scannedAt: Date.now(), stale: false },
    ollama: {
      installed: true,
      version: "0.0.0",
      serviceUrl: "http://127.0.0.1:11434",
      serviceReachable: false,
      modelsDir: "/path/to/models",
      modelsDirBytes: models.reduce((sum, item) => sum + item.sizeBytes, 0),
      source: "mock",
      models,
    },
    caches: [],
    projectFiles: [
      {
        projectId: "ComfyUI",
        projectName: "ComfyUI",
        projectPath: "C:\\Users\\Piotr\\Projects\\ComfyUI",
        totalBytes: 4_200_000_000,
        files: [
          {
            name: "sd_xl_base_1.0.safetensors",
            path: "C:\\Users\\Piotr\\Projects\\ComfyUI\\models\\checkpoints\\sd_xl_base_1.0.safetensors",
            sizeBytes: 4_200_000_000,
            usedBy: [],
          },
        ],
      },
    ],
    totals: [
      { id: "ollama", label: "Ollama", path: "/path/to/models", bytes: models.reduce((sum, item) => sum + item.sizeBytes, 0) },
      {
        id: "project-weights",
        label: "Project weights",
        path: "C:\\Users\\Piotr\\Projects\\ComfyUI",
        bytes: 4_200_000_000,
      },
    ],
    grandTotalBytes: models.reduce((sum, item) => sum + item.sizeBytes, 0) + 4_200_000_000,
  },
  "GET /api/docker": [],
};

/** When set, GET /api/models returns 500 so smoke can assert Projects still works. */
let modelsFailOnce = false;
/** Suppress expected console noise while probing models failure. */
let expectingModelsFailure = false;

function json(res, body, status = 200) {
  const data = JSON.stringify(body);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
    "content-length": Buffer.byteLength(data),
  });
  res.end(data);
}

// --- WebSocket mock -------------------------------------------------------
// The real server accepts WS upgrades on /api/scan/events (replays the
// latest scan-progress snapshot on connect, then stays open) and on
// /api/runs/{id}/logs (replays run + lines, 404 for unknown runs). Answer
// upgrades the same way; a plain HTTP 200 here makes the browser fail the
// handshake ("Unexpected response code: 200") on every page load.
const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

function wsAcceptKey(key) {
  return crypto.createHash("sha1").update(key + WS_GUID).digest("base64");
}

function encodeWsFrame(opcode, payload) {
  const data = Buffer.isBuffer(payload) ? payload : Buffer.from(payload, "utf8");
  let header;
  if (data.length < 126) {
    header = Buffer.from([0x80 | opcode, data.length]);
  } else if (data.length <= 0xffff) {
    header = Buffer.alloc(4);
    header[0] = 0x80 | opcode;
    header[1] = 126;
    header.writeUInt16BE(data.length, 2);
  } else {
    header = Buffer.alloc(10);
    header[0] = 0x80 | opcode;
    header[1] = 127;
    header.writeBigUInt64BE(BigInt(data.length), 2);
  }
  return Buffer.concat([header, data]);
}

/** Minimal frame pump: close -> close+end, ping -> pong, anything else ignored. */
function handleWsFrames(socket, head) {
  let buffer = head && head.length ? Buffer.from(head) : Buffer.alloc(0);
  let closed = false;
  const drain = () => {
    while (!closed) {
      if (buffer.length < 2) return;
      const opcode = buffer[0] & 0x0f;
      const masked = (buffer[1] & 0x80) !== 0;
      let length = buffer[1] & 0x7f;
      let offset = 2;
      if (length === 126) {
        if (buffer.length < offset + 2) return;
        length = buffer.readUInt16BE(offset);
        offset += 2;
      } else if (length === 127) {
        if (buffer.length < offset + 8) return;
        const big = buffer.readBigUInt64BE(offset);
        offset += 8;
        if (big > 1024 * 1024) {
          closed = true;
          socket.destroy();
          return;
        }
        length = Number(big);
      }
      let maskKey = null;
      if (masked) {
        if (buffer.length < offset + 4) return;
        maskKey = buffer.subarray(offset, offset + 4);
        offset += 4;
      }
      if (buffer.length < offset + length) return;
      const payload = Buffer.from(buffer.subarray(offset, offset + length));
      buffer = buffer.subarray(offset + length);
      if (maskKey) {
        for (let i = 0; i < payload.length; i += 1) payload[i] ^= maskKey[i % 4];
      }
      if (opcode === 0x8) {
        closed = true;
        socket.write(encodeWsFrame(0x8, payload.subarray(0, 125)));
        socket.end();
        return;
      }
      if (opcode === 0x9) socket.write(encodeWsFrame(0xa, payload));
    }
  };
  socket.on("data", (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    drain();
  });
  drain();
}

function handleUpgrade(req, socket, head) {
  socket.on("error", () => {});
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const isScanEvents = url.pathname === "/api/scan/events";
  const logsMatch = url.pathname.match(/^\/api\/runs\/([^/]+)\/logs$/);
  if (!isScanEvents && !logsMatch) {
    socket.write("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
    socket.destroy();
    return;
  }
  let firstPayload;
  if (logsMatch) {
    const runId = decodeURIComponent(logsMatch[1]);
    const run = (mocks["GET /api/runs"]?.runs ?? []).find((item) => item.id === runId);
    if (!run) {
      socket.write("HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\nrun not found");
      socket.destroy();
      return;
    }
    firstPayload = JSON.stringify({ type: "replay", run, lines: [] });
  } else {
    firstPayload = JSON.stringify(scanCompletePayload);
  }
  const key = req.headers["sec-websocket-key"];
  if (!key) {
    socket.destroy();
    return;
  }
  socket.write(
    [
      "HTTP/1.1 101 Switching Protocols",
      "Upgrade: websocket",
      "Connection: Upgrade",
      `Sec-WebSocket-Accept: ${wsAcceptKey(key)}`,
      "",
      "",
    ].join("\r\n"),
  );
  socket.setTimeout(0);
  handleWsFrames(socket, head);
  socket.write(encodeWsFrame(0x1, firstPayload));
}

function serveStatic(req, res) {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  let rel = decodeURIComponent(url.pathname);
  if (rel === "/") rel = "/index.html";
  const filePath = path.join(DIST, rel);
  if (!filePath.startsWith(DIST)) {
    res.writeHead(403).end("forbidden");
    return;
  }
  fs.readFile(filePath, (err, data) => {
    if (err) {
      fs.readFile(path.join(DIST, "index.html"), (fallbackErr, html) => {
        if (fallbackErr) {
          res.writeHead(404).end("not found");
          return;
        }
        res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        res.end(html);
      });
      return;
    }
    const type = MIME[path.extname(filePath).toLowerCase()] ?? "application/octet-stream";
    res.writeHead(200, { "content-type": type });
    res.end(data);
  });
}

function handler(req, res) {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const key = `${req.method} ${url.pathname}`;
  if (url.pathname === "/api/config") {
    if (req.method === "GET") {
      json(res, serializeConfig());
      return;
    }
    if (req.method === "PUT") {
      const chunks = [];
      req.on("data", (chunk) => chunks.push(chunk));
      req.on("end", () => {
        let body = {};
        const raw = Buffer.concat(chunks).toString("utf8");
        if (raw) {
          try {
            body = JSON.parse(raw);
          } catch {
            json(res, { error: "invalid json" }, 400);
            return;
          }
        }
        applyConfigPut(body);
        json(res, serializeConfig());
      });
      return;
    }
  }
  if (url.pathname.startsWith("/api/")) {
    if (url.pathname === "/api/models" && req.method === "GET" && modelsFailOnce) {
      modelsFailOnce = false;
      json(res, { error: "models unavailable" }, 500);
      return;
    }
    if (mocks[key] !== undefined && mocks[key] !== null) {
      json(res, mocks[key]);
      return;
    }
    if (req.method === "POST" || req.method === "PUT") {
      json(res, mocks[`GET ${url.pathname}`] ?? {});
      return;
    }
    json(res, {});
    return;
  }
  serveStatic(req, res);
}

async function loadPlaywright() {
  const candidates = [
    "playwright",
    pathToFileURL(path.join(ROOT, "ui", "node_modules", "playwright", "index.js")).href,
    pathToFileURL(path.join(ROOT, "node_modules", "playwright", "index.js")).href,
  ];
  let last;
  for (const spec of candidates) {
    try {
      const mod = await import(spec);
      const chromium = mod.chromium ?? mod.default?.chromium;
      if (chromium) return { chromium };
    } catch (err) {
      last = err;
    }
  }
  throw last ?? new Error("playwright is not installed");
}

async function runSmoke(base) {
  const { chromium } = await loadPlaywright();
  const executablePath = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH || undefined;
  const browser = await chromium.launch({ headless: true, executablePath });
  const errors = [];
  try {
    // Pin en-US: smoke asserts English labels, so the run must not depend on
    // the host browser's UI language (CI runners default to en, dev hosts may not).
    const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, locale: "en-US" });
    page.on("pageerror", (err) => errors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() !== "error") return;
      const text = msg.text();
      // Expected during the models-failure resilience check.
      if (expectingModelsFailure && /500|Failed to load resource/i.test(text)) return;
      // Unknown run ids get a 404 WS handshake from the mock (like the real
      // server); known runs upgrade and replay. Filter only that 404 noise.
      if (/WebSocket connection to .*\/api\/runs\/.+\/logs/i.test(text)) return;
      errors.push(`console: ${text}`);
    });

    for (const route of ROUTES) {
      const response = await page.goto(`${base}${route}`, { waitUntil: "networkidle" });
      if (!response || response.status() >= 400) {
        errors.push(`${route} HTTP ${response ? response.status() : "no response"}`);
      }
      const errorPage = await page.locator("text=Internal Error").count().catch(() => 0);
      if (errorPage) errors.push(`${route} rendered an error page`);
      await page.waitForSelector("[data-main-scroll]", { timeout: 10_000 });
    }

    await page.goto(`${base}/`, { waitUntil: "networkidle" });
    await page.waitForSelector(".change-banner", { timeout: 10_000 });
    const withNotice = await page.locator("[data-main-scroll]").evaluate((el) => el.getBoundingClientRect().top);
    await page.locator(".change-banner button").click();
    await page.waitForSelector(".change-banner", { state: "detached", timeout: 10_000 });
    const withoutNotice = await page.locator("[data-main-scroll]").evaluate((el) => el.getBoundingClientRect().top);
    if (withNotice !== withoutNotice) {
      errors.push(`main content top offset changed with notices: ${withNotice} vs ${withoutNotice}`);
    }

    // Overview running row: icon-only Logs / Restart / Stop (no ActionMenu, no text labels).
    await page.waitForSelector(".run-table .row-actions", { timeout: 10_000 });
    const runningActions = await page.locator(".run-table tbody tr").first().locator(".row-actions button").evaluateAll((buttons) =>
      buttons.map((btn) => {
        const rect = btn.getBoundingClientRect();
        return {
          title: btn.getAttribute("title") || "",
          aria: btn.getAttribute("aria-label") || "",
          text: (btn.textContent || "").replace(/\s+/g, " ").trim(),
          hasSvg: Boolean(btn.querySelector("svg.icon")),
          width: Math.round(rect.width),
          height: Math.round(rect.height),
          classes: btn.className,
        };
      }),
    );
    if (runningActions.length < 3) {
      errors.push(`overview running row expected 3 action buttons, got ${runningActions.length}`);
    } else {
      const [logsBtn, restartBtn, stopBtn] = runningActions;
      if (!/log/i.test(logsBtn.title || logsBtn.aria) || !logsBtn.hasSvg || logsBtn.text) {
        errors.push(`overview logs button broken: ${JSON.stringify(logsBtn)}`);
      }
      if (!/restart|ponownie/i.test(restartBtn.title || restartBtn.aria) || !restartBtn.hasSvg || restartBtn.text) {
        errors.push(`overview restart button broken: ${JSON.stringify(restartBtn)}`);
      }
      if (!/stop|zatrzymaj/i.test(stopBtn.title || stopBtn.aria) || !stopBtn.hasSvg || stopBtn.text) {
        errors.push(`overview stop button broken: ${JSON.stringify(stopBtn)}`);
      }
      if (!stopBtn.classes.includes("danger")) {
        errors.push(`overview stop button missing danger class: ${stopBtn.classes}`);
      }
      const sizes = runningActions.map((btn) => `${btn.width}x${btn.height}`);
      if (new Set(sizes).size !== 1) {
        errors.push(`overview running action buttons unequal size: ${sizes.join(", ")}`);
      }
    }
    // Consolidated recently-used list (no status/exit labels).
    const recentHeading = await page.locator(".section-head h2", { hasText: /Recently used|Ostatnio używane/i }).count();
    if (!recentHeading) {
      // Empty recent is fine when the mock has no localStorage history; ensure the stopped list is gone.
      const stoppedHeading = await page.locator(".section-head h2", { hasText: /Recently stopped|Ostatnio zatrzymane/i }).count();
      if (stoppedHeading) errors.push("overview still shows the old recently-stopped section");
    } else {
      const statusCol = await page.locator(".section .run-table.compact thead th", { hasText: /Status|Stan/i }).count();
      if (statusCol) errors.push("recently-used table should not show a status column");
    }

    // Regression: a running script belongs only in Running processes, not
    // also in Recently used. Seed localStorage the way the launch stamps do
    // (running demo-app/web dev at its run startedAt, stopped demo-app/web
    // build from the exited mock run), reload, and assert the two lists
    // coexist without overlap: dev stays only in the running table, build
    // still shows in Recently used.
    await page.evaluate(() => {
      const now = Date.now();
      localStorage.setItem(
        "orbitry.recent",
        JSON.stringify([
          { partId: "demo-app/web", partName: "web", groupName: "demo-app", script: "dev", at: now - 60_000 },
          { partId: "demo-app/web", partName: "web", groupName: "demo-app", script: "build", at: now - 120_000 },
        ]),
      );
    });
    await page.goto(`${base}/`, { waitUntil: "networkidle" });
    await page.waitForSelector(".run-table.compact tbody tr", { timeout: 10_000 });
    const cellTexts = (rows) =>
      rows.map((row) => [...row.querySelectorAll("td")].map((cell) => (cell.textContent || "").replace(/\s+/g, " ").trim()));
    const runningRows = await page.locator(".run-table:not(.compact) tbody tr").evaluateAll(cellTexts);
    const recentRows = await page.locator(".run-table.compact tbody tr").evaluateAll(cellTexts);
    // Columns: project | app | script | ...
    if (!runningRows.some((row) => row[2] === "dev")) {
      errors.push("overview running table missing running demo-app/web dev (precondition for recently-used exclusion)");
    }
    if (recentRows.some((row) => row[2] === "dev" && /web/.test(row[1] || ""))) {
      errors.push("running demo-app/web dev also appears in Recently used table while running");
    }
    if (!recentRows.some((row) => row[2] === "build")) {
      errors.push("stopped demo-app/web build missing from Recently used while dev is running");
    }

    // Regression: the Overview Problems KPI opens a MODAL listing EVERY
    // counted problem — deduped issue warnings (served by both payloads),
    // the failed run, and the health-fail run — grouped by app, with the
    // corrupt_* warning in a separate "Orbitry data" section first. The
    // KPI, the dialog header and the listed rows must all match.
    const expectedProblems = mockWarnings.length + 1 + 1; // + failed run, + health-fail run
    const kpiTrigger = page.locator("button[data-problems-kpi]");
    if ((await page.locator("[data-problems-kpi]").evaluate((el) => el.tagName)) !== "BUTTON") {
      errors.push("overview Problems KPI is not a button");
    }
    const kpiCountText = await page.locator("button[data-problems-kpi] b").innerText().catch(() => "");
    if (Number(kpiCountText) !== expectedProblems) {
      errors.push(`overview Problems KPI count ${kpiCountText} !== expected ${expectedProblems}`);
    }
    const kpiAttrs = await kpiTrigger.evaluate((el) => ({
      haspopup: el.getAttribute("aria-haspopup"),
      expanded: el.getAttribute("aria-expanded"),
    }));
    if (kpiAttrs.haspopup !== "dialog" || kpiAttrs.expanded !== "false") {
      errors.push(`problems KPI trigger attrs wrong before open: ${JSON.stringify(kpiAttrs)}`);
    }
    await kpiTrigger.click();
    await page.waitForSelector("#overview-problems-dialog", { timeout: 10_000 });
    const dialogAttrs = await page.locator("#overview-problems-dialog").evaluate((el) => ({
      role: el.getAttribute("role"),
      modal: el.getAttribute("aria-modal"),
    }));
    if (dialogAttrs.role !== "dialog" || dialogAttrs.modal !== "true") {
      errors.push(`problems dialog is not an accessible modal: ${JSON.stringify(dialogAttrs)}`);
    }
    const openAttrs = await kpiTrigger.evaluate((el) => ({
      expanded: el.getAttribute("aria-expanded"),
      controls: el.getAttribute("aria-controls"),
    }));
    if (openAttrs.expanded !== "true" || openAttrs.controls !== "overview-problems-dialog") {
      errors.push(`problems KPI trigger attrs wrong while open: ${JSON.stringify(openAttrs)}`);
    }
    const initialFocus = await page.evaluate(() => document.activeElement?.getAttribute("aria-label") ?? "");
    if (initialFocus !== "Close") {
      errors.push(`problems dialog initial focus is "${initialFocus}", expected the close button`);
    }
    await page.waitForSelector("[data-problem-item]", { timeout: 10_000 });
    const problemItems = await page
      .locator("[data-problem-item]")
      .evaluateAll((els) => els.map((el) => (el.textContent || "").replace(/\s+/g, " ").trim()));
    if (problemItems.length !== expectedProblems) {
      errors.push(`problems dialog lists ${problemItems.length} items, KPI counted ${expectedProblems}`);
    }
    const popCountText = await page.locator("[data-problems-count]").innerText().catch(() => "");
    if (Number(popCountText) !== expectedProblems) {
      errors.push(`problems dialog header count ${popCountText} !== expected ${expectedProblems}`);
    }
    const problemGroupLabels = await page
      .locator("[data-problem-group]")
      .evaluateAll((els) => els.map((el) => el.getAttribute("data-problem-group") || ""));
    if (problemGroupLabels[0] !== "Orbitry data") {
      errors.push(`problems dialog must lead with the Orbitry data section (groups: ${problemGroupLabels.join(", ")})`);
    }
    for (const label of ["demo-app", "inventory-api", "Orbitry data"]) {
      if (!problemGroupLabels.includes(label)) {
        errors.push(`problems dialog missing group for ${label} (groups: ${problemGroupLabels.join(", ")})`);
      }
    }
    const allProblemText = problemItems.join("\n");
    for (const needle of [
      "Port 5173 is used by web and server at the same time.",
      "Stop one of the apps or give each a unique port.",
      "Configured port 8080 is not listening on inventory-api.",
      "inventory-api · dev failed",
      "health check failed",
      "Sign-in sessions",
      "Saved sign-in sessions could not be loaded",
      "Port 5173",
    ]) {
      if (!allProblemText.includes(needle)) {
        errors.push(`problems dialog missing "${needle}"`);
      }
    }
    if (!(await page.locator("#overview-problems-dialog", { hasText: "Still present" }).count())) {
      errors.push("problems dialog missing still-present/latest-state line");
    }
    // A corrupt_* data problem carries no app identity: it is listed and
    // counted, but must not offer navigation.
    const corruptNav = await page
      .locator('[data-problem-item][data-problem-code="corrupt_sessions"] button, [data-problem-item][data-problem-code="corrupt_sessions"] a')
      .count();
    if (corruptNav) {
      errors.push("corrupt data problem offers a navigation control");
    }
    await page.keyboard.press("Escape");
    await page.waitForSelector("#overview-problems-dialog", { state: "detached", timeout: 10_000 }).catch(() => {
      errors.push("problems dialog did not close on Escape");
    });
    const focusBackOnKpi = await page.evaluate(() => {
      const el = document.activeElement;
      return Boolean(el?.hasAttribute?.("data-problems-kpi"));
    });
    if (!focusBackOnKpi) errors.push("Escape from problems dialog did not return focus to the KPI");

    // Clicking a problem row navigates: the failed run opens its persisted
    // log tab at /logs?run=<id>.
    await page.locator("button[data-problems-kpi]").click();
    await page.waitForSelector("#overview-problems-dialog", { timeout: 10_000 });
    await page.locator('[data-problem-item][data-problem-code="failed_run"]').click();
    await page.waitForURL(/\/logs\?run=run-inventory-dev-failed/, { timeout: 10_000 }).catch(() => {
      errors.push(`clicking the failed-run problem did not open its logs (url ${page.url()})`);
    });

    // Regression (B1): an ignored project is muted on the Problems KPI too.
    // Seed a project with a failed run AND a health-fail run, prove the
    // fixture is live (both counted while not ignored), then mute it through
    // config and assert the count drops back and the popover lists nothing of
    // it — the ignore list must not leak through the run-derived items.
    const mutedProjects = mocks["GET /api/projects"];
    const mutedRuns = mocks["GET /api/runs"];
    const mutedRunIds = ["run-muted-lab-failed", "run-muted-lab-healthfail"];
    mutedProjects.groups.push({
      id: "muted-lab",
      path: "/path/to/projects/muted-lab",
      name: "muted-lab",
      folder: "muted-lab",
      version: "0.1.0",
      kind: "node",
      framework: null,
      git: { branch: "main", commit: "cafe999", dirty: false },
      build: { built: false, dir: null, stale: false, lastBuiltAt: null },
      nodeModules: true,
      parts: [
        part({
          id: "muted-lab/api",
          name: "api",
          path: "/path/to/projects/muted-lab",
          role: "be",
          kind: "node",
          framework: null,
          scripts: [
            { name: "dev", kind: "dev", scope: "be", command: "npm run dev", cwd: "/path/to/projects/muted-lab" },
          ],
        }),
      ],
    });
    mutedRuns.runs.push(
      {
        id: mutedRunIds[0],
        partId: "muted-lab/api",
        partName: "api",
        partPath: "/path/to/projects/muted-lab",
        script: "dev",
        command: "npm run dev",
        cwd: "/path/to/projects/muted-lab",
        pid: null,
        status: "failed",
        exitCode: 1,
        startedAt: Date.now() - 240_000,
        endedAt: Date.now() - 200_000,
        ports: [],
        health: { status: "unknown", url: null, checkedAt: null },
      },
      {
        id: mutedRunIds[1],
        partId: "muted-lab/api",
        partName: "api",
        partPath: "/path/to/projects/muted-lab",
        script: "dev",
        command: "npm run dev",
        cwd: "/path/to/projects/muted-lab",
        pid: 6161,
        status: "running",
        exitCode: null,
        startedAt: Date.now() - 120_000,
        endedAt: null,
        ports: [],
        health: { status: "fail", url: "http://127.0.0.1:9090", checkedAt: Date.now() - 5_000, ports: [] },
      },
    );
    try {
      // Fixture liveness: while the project is not ignored it contributes the
      // failed run and the health-fail run to the count.
      await page.goto(`${base}/`, { waitUntil: "networkidle" });
      await page.waitForSelector("button[data-problems-kpi] b", { timeout: 10_000 });
      const liveCountText = await page.locator("button[data-problems-kpi] b").innerText();
      if (Number(liveCountText) !== expectedProblems + 2) {
        errors.push(
          `ignored-project fixture not live: KPI count ${liveCountText} !== ${expectedProblems + 2} before ignoring muted-lab`,
        );
      }

      configState.ignoredProjects = ["muted-lab"];
      await page.goto(`${base}/`, { waitUntil: "networkidle" });
      await page.waitForSelector("button[data-problems-kpi] b", { timeout: 10_000 });
      const mutedCountText = await page.locator("button[data-problems-kpi] b").innerText();
      if (Number(mutedCountText) !== expectedProblems) {
        errors.push(
          `ignored project still counted in Problems KPI: ${mutedCountText} !== ${expectedProblems}`,
        );
      }
      await page.locator("button[data-problems-kpi]").click();
      await page.waitForSelector("[data-problem-item]", { timeout: 10_000 });
      const mutedItems = await page
        .locator("[data-problem-item]")
        .evaluateAll((els) => els.map((el) => (el.textContent || "").replace(/\s+/g, " ").trim()));
      if (mutedItems.length !== expectedProblems) {
        errors.push(
          `problems detail lists ${mutedItems.length} items with an ignored project, expected ${expectedProblems}`,
        );
      }
      if (mutedItems.some((text) => text.includes("muted-lab"))) {
        errors.push("problems detail lists a row of the ignored project muted-lab");
      }
      const mutedGroups = await page
        .locator("[data-problem-group]")
        .evaluateAll((els) => els.map((el) => el.getAttribute("data-problem-group") || ""));
      if (mutedGroups.includes("muted-lab")) {
        errors.push(`problems detail shows a group for the ignored project (groups: ${mutedGroups.join(", ")})`);
      }
      await page.keyboard.press("Escape");
      await page.waitForSelector("#overview-problems-dialog", { state: "detached", timeout: 10_000 }).catch(() => {
        errors.push("problems dialog did not close on Escape after the ignored-project case");
      });
    } finally {
      configState.ignoredProjects = [];
      mutedProjects.groups = mutedProjects.groups.filter((group) => group.id !== "muted-lab");
      mutedRuns.runs = mutedRuns.runs.filter((run) => !mutedRunIds.includes(run.id));
    }

    await page.goto(`${base}/models`, { waitUntil: "networkidle" });
    await page.waitForSelector(".data-table .grid-row", { timeout: 10_000 });
    const before = await page.locator("[data-main-scroll]").evaluate((el) => el.scrollTop);
    await page.locator(".data-table").hover();
    await page.mouse.wheel(0, 800);
    const after = await page.locator("[data-main-scroll]").evaluate((el) => el.scrollTop);
    if (after <= before) {
      errors.push(`wheel over models table did not scroll .list-pane (scrollTop ${before} -> ${after})`);
    }

    // AI tag: appears right after the project name for deps + model attribution.
    await page.goto(`${base}/projects`, { waitUntil: "networkidle" });
    await page.waitForSelector(".project-row .title-row", { timeout: 10_000 });
    const aiPlacement = await page.evaluate(() => {
      // Badges sit in .project-badges, siblings of the project-row <button>
      // inside .project-head (never nested inside a <button>); the name and
      // the badge are compared at head level: badge must follow the name.
      const rows = [...document.querySelectorAll("section.project .project-head")];
      const findings = [];
      for (const row of rows) {
        const h2 = row.querySelector("h2");
        const badge = row.querySelector(".ai-badge");
        if (!h2 || !badge) continue;
        const kids = [...row.children];
        const nameIdx = kids.findIndex((el) => el === h2 || el.contains(h2));
        const badgeIdx = kids.findIndex((el) => el === badge || el.contains(badge));
        const trigger = badge.closest(".hover-popover-trigger");
        findings.push({
          name: h2.textContent?.trim() ?? "",
          nameIdx,
          badgeIdx,
          // HoverPopover puts the accessible name on its trigger button.
          label: trigger?.getAttribute("aria-label") ?? badge.getAttribute("aria-label") ?? "",
          nativeTitle:
            badge.getAttribute("title") ?? trigger?.getAttribute("title") ?? "",
        });
      }
      return findings;
    });
    if (!aiPlacement.length) {
      errors.push("no AI badges rendered next to project names");
    } else {
      for (const item of aiPlacement) {
        // Pulse/run-count may sit between the name and the AI tag; require badge after name.
        if (item.nameIdx < 0 || item.badgeIdx < 0 || item.badgeIdx <= item.nameIdx) {
          errors.push(
            `AI badge for ${item.name} is not after the project name (nameIdx=${item.nameIdx} badgeIdx=${item.badgeIdx})`,
          );
        }
        if (!item.label) {
          errors.push(`AI badge for ${item.name} has empty aria-label`);
        }
        if (item.nativeTitle) {
          errors.push(`AI badge for ${item.name} still has a native title tooltip`);
        }
      }
      const demo = aiPlacement.find((item) => item.name === "demo-app");
      if (!demo) errors.push("demo-app missing AI badge (expected model + dependency signals)");
      else if (!/openai|ai|demo-model/i.test(demo.label)) {
        errors.push(`demo-app AI tooltip missing expected reasons: ${demo.label}`);
      }
      const comfy = aiPlacement.find((item) => item.name === "ComfyUI");
      if (!comfy) errors.push("ComfyUI missing AI badge (expected deps and/or local weights)");
      else if (!/comfyui|torch|diffusers|safetensors/i.test(comfy.label)) {
        errors.push(`ComfyUI AI tooltip missing expected reasons: ${comfy.label}`);
      }
    }

    // Projects must not show crash/fail dots — only running indicators.
    const failDots = await page.locator(".project-head .dot.fail, .app-row .status-dot.fail").count();
    if (failDots) errors.push(`Projects page still shows ${failDots} fail indicator(s)`);

    // Swift + bare-git projects: tech tag, empty scripts, no crash.
    const projectNames = await page.locator(".project-row h2").allTextContents();
    if (!projectNames.some((name) => /orbit-ios/i.test(name))) errors.push("orbit-ios Swift project missing from list");
    if (!projectNames.some((name) => /scratch-notes/i.test(name))) errors.push("scratch-notes generic project missing from list");
    const swiftBadge = await page.locator(".project-head .tech-badge.tech-swift").count();
    if (!swiftBadge) errors.push("Swift tech badge missing on Projects page");
    for (const label of ["orbit-ios", "scratch-notes"]) {
      const row = page.locator(".project-row", { hasText: label }).first();
      if (await row.count()) {
        await row.click();
        await page.waitForTimeout(80);
      }
    }
    const noScripts = await page.locator(".app-row", { hasText: "orbit-ios" }).locator("text=/No runnable scripts|Brak uruchamialnych/i").count();
    const genericEmpty = await page.locator(".app-row", { hasText: "scratch-notes" }).locator("text=/No runnable scripts|Brak uruchamialnych/i").count();
    if (!noScripts) errors.push("Swift project missing empty runnable-scripts state");
    if (!genericEmpty) errors.push("Generic git project missing empty runnable-scripts state");

    // Autostart: only for projects with runnable scripts; script picker when enabled.
    await page.goto(`${base}/projects`, { waitUntil: "networkidle" });
    await page.waitForSelector(".project-row", { timeout: 10_000 });
    // Close any panel left open from Overview so togglePart opens rather than closes.
    await page.keyboard.press("Escape");
    await page.waitForTimeout(80);
    async function openAppPanel(projectLabel, appLabel) {
      const project = page.locator("button.project-row", { hasText: projectLabel }).first();
      if (await project.count()) {
        if ((await project.getAttribute("aria-expanded")) !== "true") {
          await project.click();
        }
        await page.waitForFunction(
          (label) => {
            const btn = [...document.querySelectorAll("button.project-row")].find((el) =>
              (el.textContent || "").includes(label),
            );
            return btn?.getAttribute("aria-expanded") === "true";
          },
          projectLabel,
          { timeout: 3_000 },
        ).catch(() => null);
        await page.waitForTimeout(220);
      }
      const clicked = await page.evaluate(({ projectLabel: project, appLabel: app }) => {
        const section = [...document.querySelectorAll("section.project")].find((el) => {
          const title = el.querySelector("button.project-row h2")?.textContent?.trim() ?? "";
          return title === project || title.includes(project);
        });
        if (!section) return { ok: false, reason: "section-missing" };
        const button = [...section.querySelectorAll("button.app-main")].find((el) =>
          (el.textContent || "").includes(app),
        );
        if (!button) return { ok: false, reason: "app-missing", html: section.className };
        button.click();
        return { ok: true, text: (button.textContent || "").replace(/\s+/g, " ").trim().slice(0, 80) };
      }, { projectLabel, appLabel });
      if (!clicked?.ok) {
        errors.push(`openAppPanel failed for ${projectLabel}/${appLabel}: ${JSON.stringify(clicked)}`);
      }
      await page.waitForSelector(".control-panel .panel-tabs", { timeout: 3_000 }).catch(() => null);
      if (!(await page.locator(".control-panel .panel-tabs").count())) {
        await page.evaluate(({ projectLabel: project, appLabel: app }) => {
          const section = [...document.querySelectorAll("section.project")].find((el) => {
            const title = el.querySelector("button.project-row h2")?.textContent?.trim() ?? "";
            return title === project || title.includes(project);
          });
          const button = section && [...section.querySelectorAll("button.app-main")].find((el) =>
            (el.textContent || "").includes(app),
          );
          button?.click();
        }, { projectLabel, appLabel });
        await page.waitForSelector(".control-panel .panel-tabs", { timeout: 3_000 }).catch(() => null);
      }
      const detailsTab = page.locator(".control-panel .panel-tab").first();
      if (await detailsTab.count()) await detailsTab.click();
      await page.waitForTimeout(80);
    }
    await openAppPanel("demo-app", "web");
    await page.waitForSelector(".control-panel [data-autostart-section]", { timeout: 5_000 }).catch(() => null);
    const runnableAutostart = await page.locator(".control-panel [data-autostart-section]").count();
    if (!runnableAutostart) errors.push("Autostart section missing for runnable demo-app/web");
    const autoScriptSelect = await page.locator(".control-panel [data-autostart-section] select").count();
    if (!autoScriptSelect) errors.push("Autostart script picker missing when autostart is enabled");
    const autoChecked = await page.locator(".control-panel [data-autostart-section] input[type='checkbox']").isChecked().catch(() => false);
    if (!autoChecked) errors.push("Autostart checkbox should be checked for demo-app/web mock entry");
    await openAppPanel("orbit-ios", "orbit-ios");
    const swiftAutostart = await page.locator(".control-panel [data-autostart-section]").count();
    if (swiftAutostart) errors.push("Autostart section should be hidden for Swift projects with no scripts");
    await openAppPanel("scratch-notes", "scratch-notes");
    const gitAutostart = await page.locator(".control-panel [data-autostart-section]").count();
    if (gitAutostart) errors.push("Autostart section should be hidden for git-only projects with no scripts");

    // Settings categories + Technologies / Appearance.
    await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
    await page.waitForSelector(".settings-nav", { timeout: 10_000 });
    const settingsNav = await page.locator(".settings-nav-btn").allTextContents();
    for (const label of ["General", "Network", "Appearance", "Open in", "Scanning", "Technologies", "About"]) {
      if (!settingsNav.some((text) => text.trim() === label)) {
        errors.push(`Settings missing category nav button: ${label}`);
      }
    }
    await page.locator(".settings-nav-btn", { hasText: "Network" }).click();
    await page.waitForSelector('[data-settings="network"]', { timeout: 5_000 });
    const networkCard = await page.locator('[data-settings="network"]').textContent().catch(() => "");
    if (!/LAN|password|hasło|Sieć|restart/i.test(networkCard || "")) {
      errors.push(`Network settings card missing expected content: ${networkCard}`);
    }
    await page.locator(".settings-nav-btn", { hasText: "Technologies" }).click();
    await page.waitForSelector('[data-plugin="node"]', { timeout: 5_000 });
    const nodeCard = await page.locator('[data-plugin="node"]').textContent().catch(() => "");
    // One plugin, one switch: the card states the whole coverage in plain words.
    for (const fragment of [
      "Node.js",
      "Vite",
      "Next.js",
      "Astro",
      "Node.js projects, plus dev ports read from Vite, Next.js and Astro config files.",
    ]) {
      if (!(nodeCard || "").includes(fragment)) {
        errors.push(`Node.js plugin card missing "${fragment}": ${nodeCard}`);
      }
    }
    // No split between detection and ports, and no internal wording, is
    // allowed anywhere on the card.
    if (/\bbridge\b|\bmostek\b|detection|wykryw/i.test(nodeCard || "")) {
      errors.push(`Node.js plugin card still exposes a detection/ports split: ${nodeCard}`);
    }
    if (/\bAuto\b/.test(nodeCard || "") && /segmented/.test(await page.locator('[data-plugin="node"]').innerHTML().catch(() => ""))) {
      errors.push(`Node.js plugin card still exposes Auto mode: ${nodeCard}`);
    }
    const nodeCheckboxes = await page.locator('[data-plugin="node"] input[type="checkbox"]').count();
    if (nodeCheckboxes !== 1) {
      errors.push(`Node.js plugin card must have exactly one switch, got ${nodeCheckboxes}`);
    }
    const splitControls = await page
      .locator('[data-plugin="node"] [data-bridge], [data-plugin="node"] [data-bridge-toggle], [data-plugin="node"] [data-bridge-list]')
      .count();
    if (splitControls) errors.push("Node.js card still exposes a separate ports/detection control");
    const nodeCover = await page.locator('[data-plugin="node"] [data-node-cover]').textContent().catch(() => "");
    if (!/Vite/.test(nodeCover || "")) errors.push(`Node.js coverage line missing: ${nodeCover}`);
    const nodeSwitch = page.locator('[data-plugin="node"] .plugin-toggle input[type="checkbox"]');
    if (!(await nodeSwitch.count())) {
      errors.push("Node.js plugin card missing on/off toggle");
    } else if (await nodeSwitch.isChecked()) {
      // Fixture is a legacy mixed state (one key on, the other off): the card
      // must read as off until the first toggle normalises both keys.
      errors.push("Node.js card must read as off while langNode and configBridge disagree");
    } else if (await nodeSwitch.isDisabled()) {
      errors.push("Node.js switch should be enabled when Node.js is present");
    }

    const ahkCard = await page.locator('[data-plugin="ahk"]').textContent().catch(() => "");
    if (!/AutoHotkey/i.test(ahkCard || "")) {
      errors.push(`AutoHotkey plugin card missing: ${ahkCard}`);
    }
    if (!/Windows only|available|not installed|disabled|Not installed|Nie zainstalowany/i.test(ahkCard || "")) {
      errors.push(`AutoHotkey plugin card missing status: ${ahkCard}`);
    }
    if (!(await page.locator('[data-plugin="ahk"] [data-details-toggle]').count())) {
      errors.push(`AutoHotkey plugin card missing the details dialog trigger: ${ahkCard}`);
    }
    const ahkToggle = page.locator('[data-plugin="ahk"] input[type="checkbox"]');
    if (!(await ahkToggle.count())) errors.push("AutoHotkey plugin card missing on/off toggle");
    else if (!(await ahkToggle.isDisabled())) {
      errors.push("AutoHotkey toggle should be disabled on non-Windows smoke host");
    }
    for (const techId of ["node", "rust", "python", "docker", "swift", "go"]) {
      const techCard = await page.locator(`[data-plugin="${techId}"]`).textContent().catch(() => "");
      if (!techCard) {
        errors.push(`Technology plugin card missing: ${techId}`);
        continue;
      }
      if (!/available|disabled|Not detected|Daemon unreachable|Windows only|unknown/i.test(techCard)) {
        errors.push(`Technology plugin card missing status (${techId}): ${techCard}`);
      }
      const techToggle = page.locator(`[data-plugin="${techId}"] .plugin-toggle input[type="checkbox"]`);
      if (!(await techToggle.count())) {
        errors.push(`Technology plugin card missing on/off toggle (${techId})`);
      } else if (techId === "node") {
        // Mixed legacy fixture state: off until the single switch normalises it.
        if (await techToggle.isChecked()) {
          errors.push("Technology plugin card should start off in the fixture's mixed Node state (node)");
        }
      } else if (!(await techToggle.isChecked())) {
        errors.push(`Technology plugin card should start enabled (${techId})`);
      }
    }

    // Technologies redesign: title, grid, uniform anatomy, runtime rows,
    // official links, local brand icons, details disclosures.
    const pluginsTitle = await page.locator("[data-plugins-title]").textContent().catch(() => "");
    if ((pluginsTitle || "").trim() !== "Technologies") {
      errors.push(`Technologies section title mismatch: ${pluginsTitle}`);
    }
    const gridCardCount = await page.locator(".plugin-grid [data-plugin]").count();
    // The config-bridge entry is part of the Node.js plugin, not a card of its
    // own, so the wall has one card fewer than the registry payload.
    const fixturePluginCount = (configState.plugins ?? []).filter((item) => item.id !== "config-bridge").length;
    if (gridCardCount !== fixturePluginCount) {
      errors.push(`Plugin grid card count ${gridCardCount} != plugins payload count ${fixturePluginCount}`);
    }
    const cardOffsets = await page.evaluate(() =>
      [...document.querySelectorAll(".plugin-grid [data-plugin]")].map((el) =>
        Math.round(el.getBoundingClientRect().top),
      ),
    );
    if (cardOffsets.length >= 4) {
      if (cardOffsets[0] !== cardOffsets[1]) {
        errors.push(`Plugin grid first two cards not in same row: ${cardOffsets.join(",")}`);
      }
      if (!(cardOffsets[3] > cardOffsets[0])) {
        errors.push(`Plugin grid fourth card did not wrap to a later row: ${cardOffsets.join(",")}`);
      }
    } else {
      errors.push(`Plugin grid cards missing for offset check: ${cardOffsets.join(",")}`);
    }
    const gridNoOverflow = await page.evaluate(
      () => document.scrollingElement.scrollWidth <= document.scrollingElement.clientWidth,
    );
    if (!gridNoOverflow) errors.push("Plugin grid overflows viewport horizontally");
    const expectedRuntime = {
      ahk: ["Windows only"],
      node: ["22.11.0"],
      rust: ["rustc", "1.82.0"],
      python: ["Not detected"],
      docker: ["27.3.1"],
      swift: ["unknown"],
      go: ["unknown"],
    };
    const expectedState = {
      ahk: "Windows only",
      python: "Not detected",
      docker: "Daemon unreachable",
    };
    for (const [cardId, fragments] of Object.entries(expectedRuntime)) {
      const runtimeText = await page
        .locator(`[data-plugin="${cardId}"] [data-runtime]`)
        .textContent()
        .catch(() => "");
      for (const fragment of fragments) {
        if (!(runtimeText || "").includes(fragment)) {
          errors.push(`Runtime row (${cardId}) missing "${fragment}": ${runtimeText}`);
        }
      }
      const stateText = await page
        .locator(`[data-plugin="${cardId}"] [data-plugin-state]`)
        .textContent()
        .catch(() => "");
      if (!(stateText || "").trim()) errors.push(`Plugin card (${cardId}) missing header state text`);
      const expected = expectedState[cardId];
      if (expected && !(stateText || "").includes(expected)) {
        errors.push(`Header state (${cardId}) missing "${expected}": ${stateText}`);
      }
      const toggles = await page.locator(`[data-plugin="${cardId}"] input[type="checkbox"]`).count();
      // One plugin, one switch — every card has exactly one checkbox.
      // own on/off switch.
      const expectedToggles = 1;
      if (toggles !== expectedToggles) {
        errors.push(`Plugin card (${cardId}) should have ${expectedToggles} toggle(s), got ${toggles}`);
      }
      const iconSvg = await page.locator(`[data-plugin="${cardId}"] .plugin-icon svg`).count();
      if (!iconSvg) errors.push(`Plugin card (${cardId}) missing local brand icon svg`);
    }
    const externalIcons = await page.locator('.plugin-grid .plugin-icon img[src^="http"]').count();
    if (externalIcons) errors.push(`Plugin icons must be vendored locally, found ${externalIcons} external icon(s)`);
    const officialLinks = page.locator(".plugin-grid a[data-official-link]");
    const officialCount = await officialLinks.count();
    if (officialCount !== 7) errors.push(`Expected 7 official-site links, got ${officialCount}`);
    const officialHrefs = await officialLinks.evaluateAll((els) => els.map((el) => el.getAttribute("href")));
    for (const href of [
      "https://nodejs.org",
      "https://www.rust-lang.org",
      "https://www.python.org",
      "https://www.docker.com",
      "https://www.swift.org",
      "https://www.autohotkey.com",
      "https://go.dev",
    ]) {
      if (!officialHrefs.includes(href)) {
        errors.push(`Official link missing href ${href}: ${officialHrefs.join(",")}`);
      }
    }
    const linkAttrsOk = await officialLinks.evaluateAll((els) =>
      els.every(
        (el) => el.getAttribute("target") === "_blank" && (el.getAttribute("rel") || "").includes("noopener"),
      ),
    );
    if (!linkAttrsOk) errors.push("Official links must use target=_blank and rel containing noopener");
    // The Node.js card keeps its single official link; the plugin adds none.
    const nodeLinks = await page.locator('[data-plugin="node"] a[data-official-link]').count();
    if (nodeLinks !== 1) errors.push(`Node.js card should keep exactly one official-site link, got ${nodeLinks}`);
    for (const cardId of ["node", "ahk", "docker"]) {
      const btn = page.locator(`[data-plugin="${cardId}"] [data-details-toggle]`);
      if (!(await btn.count())) {
        errors.push(`Details disclosure missing (${cardId})`);
      } else if ((await btn.getAttribute("aria-expanded")) !== "false") {
        errors.push(`Details disclosure should start collapsed (${cardId})`);
      }
    }
    for (const cardId of ["rust", "python"]) {
      const btnCount = await page.locator(`[data-plugin="${cardId}"] [data-details-toggle]`).count();
      if (!btnCount) errors.push(`Details button missing on a card with a detected runtime (${cardId})`);
    }
    const swiftDetails = await page.locator('[data-plugin="swift"] [data-details-toggle]').count();
    if (swiftDetails) errors.push(`Details button should be absent with nothing to show (swift)`);
    // Details open a real modal dialog, not an inline layer: the card is never
    // reflowed, content is readable in labelled rows, and the keyboard works.
    const inlineLayer = await page.locator("[data-details-layer], .plugin-details-layer").count();
    if (inlineLayer) errors.push(`Details must not render an inline layer (found ${inlineLayer})`);
    const openDetails = async (cardId) => {
      await page.locator(`[data-plugin="${cardId}"] [data-details-toggle]`).click();
      await page
        .waitForSelector('[data-details-modal] [role="dialog"]', { timeout: 3_000 })
        .catch(() => null);
      await page.waitForTimeout(240);
    };
    const clickBackdrop = async () => {
      await page.mouse.click(4, 4);
      await page.waitForTimeout(200);
    };
    await openDetails("ahk");
    const ahkExpanded = await page
      .locator('[data-plugin="ahk"] [data-details-toggle]')
      .getAttribute("aria-expanded");
    if (ahkExpanded !== "true") errors.push(`AHK details did not open: ${ahkExpanded}`);
    const modalA11y = await page.evaluate(() => {
      const layer = document.querySelector("[data-details-modal]");
      const dialog = layer?.querySelector('[role="dialog"]');
      if (!dialog) return null;
      const labelId = dialog.getAttribute("aria-labelledby");
      const label = labelId ? document.getElementById(labelId) : null;
      return {
        ariaModal: dialog.getAttribute("aria-modal"),
        role: dialog.getAttribute("role"),
        label: label?.textContent?.trim() ?? null,
        focusedInside: Boolean(dialog.contains(document.activeElement)),
        rows: [...dialog.querySelectorAll("dl dt")].map((el) => el.textContent.trim()),
        text: (dialog.textContent || "").replace(/\s+/g, " "),
      };
    });
    if (!modalA11y) {
      errors.push("Details modal missing");
    } else {
      if (modalA11y.ariaModal !== "true") {
        errors.push(`Details modal must be aria-modal="true", got ${modalA11y.ariaModal}`);
      }
      if (modalA11y.role !== "dialog") {
        errors.push(`Details modal must have role="dialog", got ${modalA11y.role}`);
      }
      if (!modalA11y.label || !/AutoHotkey/.test(modalA11y.label)) {
        errors.push(`Details modal label must name the plugin: ${modalA11y.label}`);
      }
      if (!modalA11y.focusedInside) errors.push("Focus must move into the details modal on open");
      for (const label of ["Status", "Runtime", "Version", "Interpreters"]) {
        if (!modalA11y.rows.includes(label)) {
          errors.push(`AHK details modal missing labelled row "${label}": ${modalA11y.rows}`);
        }
      }
      if (!/AutoHotkey v1/.test(modalA11y.text) || !/AutoHotkey v2/.test(modalA11y.text)) {
        errors.push(`AHK details modal missing interpreter rows: ${modalA11y.text}`);
      }
    }
    // Escape closes the dialog and returns focus to the trigger.
    await page.keyboard.press("Escape");
    await page.waitForTimeout(220);
    if (await page.locator("[data-details-modal]").count()) {
      errors.push("Escape did not close the details modal");
    }
    const focusReturned = await page.evaluate(() => {
      const trigger = document.querySelector('[data-plugin="ahk"] [data-details-toggle]');
      return Boolean(trigger && document.activeElement === trigger);
    });
    if (!focusReturned) errors.push("Focus did not return to the details trigger after close");
    await openDetails("node");
    const nodeModalText = await page
      .locator('[data-details-modal] [role="dialog"]')
      .textContent()
      .catch(() => "");
    if (!/\/usr\/local\/bin\/node/.test(nodeModalText || "")) {
      errors.push(`Node details modal missing node path: ${nodeModalText}`);
    }
    for (const label of ["Ports from project configs", "Coverage"]) {
      const rowCount = await page
        .locator('[data-details-modal] dt', { hasText: label })
        .count();
      if (!rowCount) errors.push(`Node details modal missing "${label}" row`);
    }
    // The word "bridge" is banned from the UI: the modal must not surface it,
    // not even through a raw payload label.
    if (/\bbridge\b/i.test(nodeModalText || "")) {
      errors.push(`Node details modal must not contain "bridge": ${nodeModalText}`);
    }
    // Backdrop click closes without leaving anything behind.
    await clickBackdrop();
    if (await page.locator("[data-details-modal]").count()) {
      errors.push("Backdrop click did not close the details modal");
    }
    await openDetails("docker");
    const dockerModalText = await page
      .locator('[data-details-modal] [role="dialog"]')
      .textContent()
      .catch(() => "");
    if (!/\/var\/lib\/docker\/overlay2\//.test(dockerModalText || "")) {
      errors.push(`Docker details modal missing long path: ${dockerModalText}`);
    }
    if (!/Docker daemon/.test(dockerModalText || "") || !/Daemon unreachable/.test(dockerModalText || "")) {
      errors.push(`Docker details modal missing daemon state: ${dockerModalText}`);
    }
    await clickBackdrop();
    // The Node.js plugin is one switch: it writes both existing config keys
    // (langNode and configBridge) in the same config PUT, in both directions.
    const nodeSwitchToggle = page.locator('[data-plugin="node"] .plugin-toggle input[type="checkbox"]');
    const nodePut = page.waitForRequest(
      (req) => req.method() === "PUT" && new URL(req.url()).pathname === "/api/config",
      { timeout: 5_000 },
    ).catch(() => null);
    await nodeSwitchToggle.click();
    const nodeRequest = await nodePut;
    if (!nodeRequest) {
      errors.push("Toggling the Node.js switch did not save config");
    } else {
      const nodeBody = JSON.parse(nodeRequest.postData() || "{}");
      if (nodeBody.langNode !== true || nodeBody.configBridge !== "on") {
        errors.push(
          `Node switch on must send langNode=true and configBridge=on, got ${JSON.stringify({ langNode: nodeBody.langNode, configBridge: nodeBody.configBridge })}`,
        );
      }
    }
    if (configState.langNode !== true || configState.configBridge !== "on") {
      errors.push(`Node switch did not persist both keys on: ${configState.langNode}/${configState.configBridge}`);
    }
    await page.waitForTimeout(200);
    if (!(await nodeSwitchToggle.isChecked())) errors.push("Node.js switch did not read back as on after saving");
    const nodePutOff = page.waitForRequest(
      (req) => req.method() === "PUT" && new URL(req.url()).pathname === "/api/config",
      { timeout: 5_000 },
    ).catch(() => null);
    await nodeSwitchToggle.click();
    const nodeOffRequest = await nodePutOff;
    if (!nodeOffRequest) {
      errors.push("Toggling the Node.js switch off did not save config");
    } else {
      const nodeOffBody = JSON.parse(nodeOffRequest.postData() || "{}");
      if (nodeOffBody.langNode !== false || nodeOffBody.configBridge !== "off") {
        errors.push(
          `Node switch off must send langNode=false and configBridge=off, got ${JSON.stringify({ langNode: nodeOffBody.langNode, configBridge: nodeOffBody.configBridge })}`,
        );
      }
    }
    if (configState.langNode !== false || configState.configBridge !== "off") {
      errors.push(`Node switch did not persist both keys off: ${configState.langNode}/${configState.configBridge}`);
    }

    // Scan lock: while a scan is running no plugin switch may be enabled and no
    // stale click may queue a config write. The projects snapshot is switched
    // to "scanning" and the settings page reloads on that snapshot.
    const projectsScanSnapshot = mocks["GET /api/projects"].scan;
    // Baseline: how many switches are disabled for their own (non-scan) reason.
    const baselineDisabled = await page.locator(".plugin-grid [data-plugin-switch][disabled]").count();
    mocks["GET /api/projects"].scan = {
      ...projectsScanSnapshot,
      state: "scanning",
      scannedAt: null,
      startedAt: Date.now(),
    };
    await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
    await page.locator(".settings-nav-btn", { hasText: "Technologies" }).click();
    await page.waitForSelector('[data-plugin="node"]', { timeout: 5_000 });
    const lockedState = await page.evaluate(() => {
      const cards = [...document.querySelectorAll(".plugin-grid [data-plugin]")];
      return {
        cards: cards.length,
        lockedCards: cards.filter((card) => card.getAttribute("data-scan-locked") === "true").length,
        disabled: cards.filter((card) => card.querySelector("[data-plugin-switch]")?.disabled).length,
        reasons: cards.map((card) => (card.querySelector("[data-plugin-reason]")?.textContent || "").trim()),
      };
    });
    if (!lockedState.cards) errors.push("Scan lock: no plugin cards rendered");
    if (lockedState.lockedCards !== lockedState.cards) {
      errors.push(`Scan lock: ${lockedState.lockedCards}/${lockedState.cards} cards marked locked`);
    }
    if (lockedState.disabled !== lockedState.cards) {
      errors.push(`Scan lock: ${lockedState.disabled}/${lockedState.cards} switches disabled`);
    }
    const wrongScanReason = lockedState.reasons.filter((text) => text !== "Scan in progress");
    if (wrongScanReason.length) {
      errors.push(`Scan lock reason must be "Scan in progress" on every card: ${JSON.stringify(wrongScanReason)}`);
    }
    // A stale change event dispatched straight at the disabled input must be
    // refused by the handler: no PUT, and the input snaps back to its value.
    let putsDuringScan = 0;
    const countScanPut = (req) => {
      if (req.method() === "PUT" && new URL(req.url()).pathname === "/api/config") putsDuringScan += 1;
    };
    page.on("request", countScanPut);
    const rustBeforeScan = configState.langRust;
    await page.evaluate(() => {
      const input = document.querySelector('[data-plugin="rust"] [data-plugin-switch]');
      input.checked = !input.checked;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await page.waitForTimeout(400);
    page.off("request", countScanPut);
    if (putsDuringScan) errors.push(`Scan lock: ${putsDuringScan} config PUT(s) queued while scanning`);
    if (configState.langRust !== rustBeforeScan) {
      errors.push(`Scan lock: config value changed while scanning (${rustBeforeScan} -> ${configState.langRust})`);
    }
    const rustInputAfter = await page.evaluate(() => {
      const input = document.querySelector('[data-plugin="rust"] [data-plugin-switch]');
      return { checked: input.checked, disabled: input.disabled };
    });
    if (!rustInputAfter.disabled) errors.push("Scan lock: switch re-enabled without the scan finishing");
    if (rustInputAfter.checked !== rustBeforeScan) {
      errors.push("Scan lock: stale click left the switch out of sync with its saved value");
    }
    // When the scan finishes the switches return to normal without a reload of
    // the app: the next poll (700 ms) carries a finished snapshot.
    mocks["GET /api/projects"].scan = projectsScanSnapshot;
    await page.waitForTimeout(1600);
    const unlockedState = await page.evaluate(() => {
      const cards = [...document.querySelectorAll(".plugin-grid [data-plugin]")];
      return {
        cards: cards.length,
        lockedCards: cards.filter((card) => card.getAttribute("data-scan-locked") === "true").length,
        disabled: cards.filter((card) => card.querySelector("[data-plugin-switch]")?.disabled).length,
        reasons: cards.map((card) => (card.querySelector("[data-plugin-reason]")?.textContent || "").trim()),
      };
    });
    if (unlockedState.cards !== lockedState.cards) {
      errors.push(`Scan lock release remounted the cards (${lockedState.cards} -> ${unlockedState.cards})`);
    }
    if (unlockedState.lockedCards) {
      errors.push(`Scan lock not released after the scan finished: ${unlockedState.lockedCards} cards still locked`);
    }
    if (unlockedState.disabled !== baselineDisabled) {
      errors.push(
        `Scan lock release left switches disabled: ${unlockedState.disabled} (baseline ${baselineDisabled})`,
      );
    }
    const lingeringReasons = unlockedState.reasons.filter((text) => text === "Scan in progress");
    if (lingeringReasons.length) errors.push("Scan lock reason still shown after the scan finished");
    console.log(
      `scan lock: ${lockedState.cards} cards, ${lockedState.lockedCards} locked, ${lockedState.disabled} switches disabled, reason "${lockedState.reasons[0] ?? ""}", ${putsDuringScan} config PUT(s) | released: ${unlockedState.disabled} disabled (baseline ${baselineDisabled})`,
    );
    const rustPutAfterScan = page
      .waitForRequest(
        (req) => req.method() === "PUT" && new URL(req.url()).pathname === "/api/config",
        { timeout: 5_000 },
      )
      .catch(() => null);
    await page.locator('[data-plugin="rust"] [data-plugin-switch]').click();
    const rustRequestAfterScan = await rustPutAfterScan;
    if (!rustRequestAfterScan) {
      errors.push("Switch did not save config after the scan finished");
    } else {
      const body = JSON.parse(rustRequestAfterScan.postData() || "{}");
      if (body.langRust !== false) errors.push(`Switch off after scan must send langRust=false, got ${JSON.stringify(body.langRust)}`);
    }
    await page.waitForTimeout(200);
    // Put the fixture back in its default state for the remaining checks.
    configState.langRust = true;


    // Databases project headers should be distinct from child rows.
    await page.goto(`${base}/databases`, { waitUntil: "networkidle" });
    await page.waitForSelector(".grid-row.project", { timeout: 10_000 });
    const dbHeaders = await page.locator(".grid-row.project .project-name strong").count();
    const dbChildren = await page.locator(".grid-row.child").count();
    if (!dbHeaders) errors.push("Databases page missing project header rows");
    if (!dbChildren) errors.push("Databases page missing indented database rows");

    // Failed models fetch must not break the projects page.
    expectingModelsFailure = true;
    modelsFailOnce = true;
    try {
      await page.goto(`${base}/projects`, { waitUntil: "networkidle" });
      await page.waitForSelector(".project-row", { timeout: 10_000 });
      const projectsOk = await page.locator(".project-row").count();
      const crashed = await page.locator("text=Internal Error").count().catch(() => 0);
      if (!projectsOk) errors.push("projects page empty after models fetch failure");
      if (crashed) errors.push("projects page crashed after models fetch failure");
      // Still expect AI badges from aiDependencies even without models inventory.
      const depOnly = await page.locator(".project-head .ai-badge").count();
      if (!depOnly) {
        errors.push("AI badges from aiDependencies missing after models fetch failure");
      }
    } finally {
      expectingModelsFailure = false;
      modelsFailOnce = false;
    }

    await page.goto(`${base}/`, { waitUntil: "networkidle" });
    await page.waitForSelector(".sidebar-nav .nav-item .nav-icon", { timeout: 10_000 });
    // Overview running-count badge: the mock has one running app, so the
    // badge must render and clear the nav item's right edge (not sit flush
    // against it / clipped by the sidebar's overflow-x).
    const navBadge = await page.evaluate(() => {
      const item = document.querySelector('.sidebar-nav .nav-item[href="/"]');
      const badge = item?.querySelector(".nav-badge");
      if (!item || !badge) return null;
      const itemRect = item.getBoundingClientRect();
      const badgeRect = badge.getBoundingClientRect();
      return {
        text: (badge.textContent || "").trim(),
        offset: itemRect.right - badgeRect.right,
        width: badgeRect.width,
        opacity: getComputedStyle(badge).opacity,
      };
    });
    if (!navBadge) {
      errors.push("Overview nav running-count badge missing (mock has a running app)");
    } else {
      if (!/^\d+$/.test(navBadge.text)) {
        errors.push(`Overview nav badge has no running count: ${JSON.stringify(navBadge.text)}`);
      }
      if (navBadge.width <= 0 || navBadge.opacity !== "1") {
        errors.push(`Overview nav badge not visibly rendered: ${JSON.stringify(navBadge)}`);
      }
      if (navBadge.offset < 8) {
        errors.push(
          `Overview nav badge sits flush with the nav item right edge (offset=${navBadge.offset.toFixed(2)}px, expected >= 8px)`,
        );
      }
    }
    const boxesOf = (selector) =>
      page.$$eval(selector, (els) =>
        els.map((el) => {
          const r = el.getBoundingClientRect();
          return { x: r.x, y: r.y };
        }),
      );
    const iconSel = ".sidebar-nav .nav-item .nav-icon";
    const beforeIcons = await boxesOf(iconSel);
    const beforeToggle = await page.locator(".sidebar-toggle .nav-icon").evaluate((el) => {
      const r = el.getBoundingClientRect();
      return { x: r.x, y: r.y };
    });
    await page.locator(".sidebar-toggle").click();
    await page.locator(".sidebar").evaluate((el) => {
      const shell = el.closest(".app-shell");
      return new Promise((resolve) => {
        const done = () => resolve();
        const target = shell ?? el;
        const timeout = setTimeout(done, 400);
        target.addEventListener(
          "transitionend",
          (event) => {
            if (event.propertyName === "grid-template-columns" || event.propertyName === "width") {
              clearTimeout(timeout);
              done();
            }
          },
          { once: true },
        );
      });
    });
    await page.waitForTimeout(50);
    const afterIcons = await boxesOf(iconSel);
    const afterToggle = await page.locator(".sidebar-toggle .nav-icon").evaluate((el) => {
      const r = el.getBoundingClientRect();
      return { x: r.x, y: r.y };
    });
    if (!beforeIcons.length) errors.push("no sidebar nav icons found");
    if (beforeIcons.length !== afterIcons.length) {
      errors.push(`sidebar icon count changed: ${beforeIcons.length} -> ${afterIcons.length}`);
    }
    for (let i = 0; i < Math.min(beforeIcons.length, afterIcons.length); i += 1) {
      const dx = Math.abs(beforeIcons[i].x - afterIcons[i].x);
      const dy = Math.abs(beforeIcons[i].y - afterIcons[i].y);
      if (dx > 1 || dy > 1) {
        errors.push(`sidebar icon ${i} jumped by dx=${dx.toFixed(2)} dy=${dy.toFixed(2)}`);
      }
    }
    if (Math.abs(beforeToggle.x - afterToggle.x) > 1 || Math.abs(beforeToggle.y - afterToggle.y) > 1) {
      errors.push(
        `sidebar toggle icon jumped by dx=${Math.abs(beforeToggle.x - afterToggle.x).toFixed(2)} dy=${Math.abs(beforeToggle.y - afterToggle.y).toFixed(2)}`,
      );
    }

    await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
    await page.waitForSelector("#ignore-project", { timeout: 10_000 });
    const ignoreValues = await page.locator("#ignore-project option").evaluateAll((opts) =>
      opts.map((opt) => opt.value).filter(Boolean),
    );
    if (!ignoreValues.length) {
      errors.push("settings ignore list has no projects to add");
    } else {
      await page.locator("#ignore-project").selectOption(ignoreValues[0]);
      await page.locator("[data-ignore-add]").click();
      try {
        await page.waitForSelector("[data-ignore-chip]", { timeout: 10_000 });
      } catch {
        errors.push("adding a project to the ignore list did not show a chip");
      }
      const added = await page.locator("[data-ignore-chip]").count();
      if (added !== 1) {
        errors.push(`expected 1 ignore chip after add, got ${added}`);
      }
      if (added > 0) {
        await page.locator("[data-ignore-chip]").first().click();
        try {
          await page.waitForFunction(() => document.querySelectorAll("[data-ignore-chip]").length === 0, {
            timeout: 10_000,
          });
        } catch {
          errors.push("removing a project from the ignore list did not clear the chip");
        }
      }
      await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
      await page.waitForSelector("#ignore-project", { timeout: 10_000 });
      const afterReload = await page.locator("[data-ignore-chip]").count();
      if (afterReload !== 0) {
        errors.push(`ignore removal did not persist after reload (chips=${afterReload})`);
      }
      const ignoredAfter = await page.evaluate(async () => {
        const response = await fetch("/api/config");
        const body = await response.json();
        return body.ignoredProjects ?? [];
      });
      if (!Array.isArray(ignoredAfter) || ignoredAfter.length !== 0) {
        errors.push(`GET /api/config ignoredProjects after remove+reload was ${JSON.stringify(ignoredAfter)}`);
      }
    }

    // Global width cap: the app is designed for laptops up to 1920x1080. At
    // 2560 nothing may grow past the width the shell has at a 1920 viewport;
    // below 1920 the shell fills the window; at 1366x768 nothing scrolls
    // sideways.
    const measureWidths = () =>
      page.evaluate(() => {
        const shell = document.querySelector(".app-shell");
        const rect = shell.getBoundingClientRect();
        let widest = rect.right;
        for (const el of document.querySelectorAll(".app-shell *")) {
          const box = el.getBoundingClientRect();
          if (box.width > 0 && box.right > widest) widest = box.right;
        }
        const scroller = document.querySelector(".list-pane");
        return {
          left: rect.left,
          width: rect.width,
          right: rect.right,
          widest,
          docScroll: document.scrollingElement.scrollWidth,
          docClient: document.scrollingElement.clientWidth,
          paneScroll: scroller ? scroller.scrollWidth : 0,
          paneClient: scroller ? scroller.clientWidth : 0,
        };
      });

    await page.setViewportSize({ width: 2560, height: 1440 });
    await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
    const wide = await measureWidths();
    if (wide.width > 1920.5) {
      errors.push(`Shell must stop at 1920px on a 2560 viewport, got ${wide.width.toFixed(1)}`);
    }
    if (wide.widest > 1920.5) {
      errors.push(`An element grows past the 1920px shell at a 2560 viewport (right=${wide.widest.toFixed(1)})`);
    }
    if (wide.left !== 0) {
      errors.push(`Capped shell must stay left aligned, got left=${wide.left.toFixed(1)}`);
    }
    if (wide.width < 1919) {
      errors.push(`Shell lost width below the 1920 cap: ${wide.width.toFixed(1)}`);
    }

    await page.setViewportSize({ width: 1920, height: 1080 });
    const full = await measureWidths();
    if (Math.abs(full.width - 1920) > 1) {
      errors.push(`Shell must fill a 1920 viewport, got ${full.width.toFixed(1)}`);
    }

    await page.setViewportSize({ width: 1366, height: 768 });
    const small = await measureWidths();
    if (Math.abs(small.width - 1366) > 1) {
      errors.push(`Shell must fill a 1366 viewport, got ${small.width.toFixed(1)}`);
    }
    if (small.docScroll > small.docClient) {
      errors.push(`Horizontal scroll at 1366x768: ${small.docScroll} > ${small.docClient}`);
    }
    if (small.paneScroll > small.paneClient) {
      errors.push(`List pane scrolls sideways at 1366x768: ${small.paneScroll} > ${small.paneClient}`);
    }
    // Plugin card geometry: the details layer is absolute, so a card keeps its
    // height closed, open, and re-closed; the switch sits at the same offset in
    // every card; no card scrolls sideways and no layer leaves the card or the
    // viewport at any supported width.
    const pluginGeometry = () =>
      page.evaluate(() => {
        const out = { cards: {}, switches: {}, cardOverflow: 0 };
        const grid = document.querySelector(".plugin-grid");
        if (!grid) return out;
        for (const card of grid.querySelectorAll("[data-plugin]")) {
          const id = card.dataset.plugin;
          const box = card.getBoundingClientRect();
          out.cards[id] = Math.round(box.height * 10) / 10;
          const sw = card.querySelector(".plugin-toggle");
          if (sw) {
            out.switches[id] = Math.round((sw.getBoundingClientRect().top - box.top) * 10) / 10;
          }
          out.cardOverflow = Math.max(out.cardOverflow, card.scrollWidth - card.clientWidth);
        }
        out.docOverflow = document.scrollingElement.scrollWidth - document.scrollingElement.clientWidth;
        return out;
      });
    const modalGeometry = () =>
      page.evaluate(() => {
        const dialog = document.querySelector('[data-details-modal] [role="dialog"]');
        if (!dialog) return null;
        const r = dialog.getBoundingClientRect();
        const body = dialog.querySelector("[data-details-body]");
        return {
          width: Math.round(r.width * 10) / 10,
          height: Math.round(r.height * 10) / 10,
          centerX: Math.round((r.left + r.width / 2) * 10) / 10,
          centerY: Math.round((r.top + r.height / 2) * 10) / 10,
          insideViewport:
            r.left >= -0.5 &&
            r.top >= -0.5 &&
            r.right <= window.innerWidth + 0.5 &&
            r.bottom <= window.innerHeight + 0.5,
          scrollsY: body ? body.scrollHeight > body.clientHeight + 1 : false,
          overflowX: document.scrollingElement.scrollWidth - document.scrollingElement.clientWidth,
        };
      });
    const pluginWidths = [
      [1920, 1080],
      [1440, 900],
      [1366, 768],
      [1280, 720],
      [760, 900],
      [721, 900],
    ];
    for (const [width, height] of pluginWidths) {
      await page.setViewportSize({ width, height });
      await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
      await page.locator(".settings-nav-btn", { hasText: "Technologies" }).click();
      await page.waitForSelector('[data-plugin="node"]', { timeout: 5_000 });
      const closed = await pluginGeometry();
      const heightList = Object.values(closed.cards);
      if (!heightList.length) {
        errors.push(`Plugin cards missing at ${width}x${height}`);
        continue;
      }
      if (Math.max(...heightList) - Math.min(...heightList) > 0.5) {
        errors.push(`Plugin cards differ in height at ${width}x${height}: ${JSON.stringify(closed.cards)}`);
      }
      const switchList = Object.values(closed.switches);
      if (Math.max(...switchList) - Math.min(...switchList) > 0.5) {
        errors.push(`Plugin switches sit at different offsets at ${width}x${height}: ${JSON.stringify(closed.switches)}`);
      }
      if (closed.cardOverflow > 0 || closed.docOverflow > 0) {
        errors.push(`Plugin card grid scrolls sideways at ${width}x${height}: ${JSON.stringify({ card: closed.cardOverflow, doc: closed.docOverflow })}`);
      }
      const row = [];
      const pad = width <= 760 ? 16 : 32;
      const expectedModalWidth = width <= 760 ? width - pad : Math.min(640, width - pad);
      for (const cardId of ["ahk", "node", "docker"]) {
        const closedHeight = closed.cards[cardId];
        const closedSwitch = closed.switches[cardId];
        await page.locator(`[data-plugin="${cardId}"] [data-details-toggle]`).click();
        await page.waitForTimeout(240);
        const modal = await modalGeometry();
        const open = await pluginGeometry();
        if (open.cards[cardId] !== closedHeight) {
          errors.push(`Card ${cardId} grew when details opened at ${width}x${height}: ${closedHeight} -> ${open.cards[cardId]}`);
        }
        if (open.switches[cardId] !== closedSwitch) {
          errors.push(`Switch ${cardId} moved when details opened at ${width}x${height}: ${closedSwitch} -> ${open.switches[cardId]}`);
        }
        if (!modal) {
          errors.push(`Details modal ${cardId} did not open at ${width}x${height}`);
        } else {
          if (!modal.insideViewport) errors.push(`Details modal ${cardId} escapes the viewport at ${width}x${height}`);
          if (Math.abs(modal.width - expectedModalWidth) > 1) {
            errors.push(
              `Details modal width at ${width}x${height} should be ${expectedModalWidth}px, got ${modal.width}`,
            );
          }
          if (Math.abs(modal.centerX - width / 2) > 1) {
            errors.push(`Details modal not horizontally centred at ${width}x${height}: ${modal.centerX}`);
          }
          if (Math.abs(modal.centerY - height / 2) > 1) {
            errors.push(`Details modal not vertically centred at ${width}x${height}: ${modal.centerY}`);
          }
          if (modal.overflowX > 0) {
            errors.push(`Details modal causes horizontal page scroll at ${width}x${height}: ${modal.overflowX}px`);
          }
          if (modal.scrollsY) {
            errors.push(`Details modal content scrolls at ${width}x${height} although it should fit`);
          }
        }
        await page.keyboard.press("Escape");
        await page.waitForTimeout(240);
        const reclosed = await pluginGeometry();
        if (reclosed.cards[cardId] !== closedHeight) {
          errors.push(`Card ${cardId} did not return to its closed height at ${width}x${height}: ${closedHeight} -> ${reclosed.cards[cardId]}`);
        }
        if (JSON.stringify(reclosed.cards) !== JSON.stringify(closed.cards)) {
          errors.push(`Card heights changed after opening details at ${width}x${height}: ${JSON.stringify(closed.cards)} -> ${JSON.stringify(reclosed.cards)}`);
        }
        if (JSON.stringify(reclosed.switches) !== JSON.stringify(closed.switches)) {
          errors.push(`Switch offsets changed after opening details at ${width}x${height}: ${JSON.stringify(closed.switches)} -> ${JSON.stringify(reclosed.switches)}`);
        }
        row.push(
          `${cardId} ${closedHeight}/${open.cards[cardId]}/${reclosed.cards[cardId]} modal ${modal?.width}x${modal?.height}`,
        );
      }
      console.log(`plugin geometry ${width}x${height}: height closed/open/re-closed ${row.join(", ")} | switches at ${switchList[0]}px`);
    }
    // Phone width renders the start/stop page only, so there are no cards to
    // measure there.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${base}/settings`, { waitUntil: "networkidle" });
    await page.waitForTimeout(300);
    const phoneCards = await page.locator(".plugin-grid [data-plugin]").count();
    if (phoneCards !== 0) errors.push(`Phone width must render the start/stop page, found ${phoneCards} plugin cards`);
    console.log(`plugin geometry 390x844: ${phoneCards} cards (mobile start/stop page by design)`);
    await page.setViewportSize({ width: 1280, height: 720 });
  } finally {
    await browser.close();
  }
  return errors;
}

if (!fs.existsSync(path.join(DIST, "index.html"))) {
  console.error(`Missing UI build at ${DIST}. Run npm run build in ui/ first.`);
  process.exit(1);
}

const serveOnly = process.env.ORBITRY_SMOKE_SERVE_ONLY === "1";
const preferredPort = Number(process.env.ORBITRY_SMOKE_PORT || "0") || 0;
const server = http.createServer(handler);
server.on("upgrade", handleUpgrade);
await new Promise((resolve) => server.listen(preferredPort, "127.0.0.1", resolve));
const { port } = server.address();
const base = `http://127.0.0.1:${port}`;
console.log(`UI smoke server on ${base}`);

if (serveOnly) {
  await new Promise(() => {
    // Keep serving until the parent kills this process.
  });
}

let errors;
try {
  errors = await runSmoke(base);
} catch (err) {
  errors = [`smoke crashed: ${err instanceof Error ? err.stack ?? err.message : String(err)}`];
} finally {
  server.close();
}

if (errors.length) {
  console.error("UI smoke failed:");
  for (const line of errors) console.error(`- ${line}`);
  process.exit(1);
}
console.log("UI smoke passed.");
