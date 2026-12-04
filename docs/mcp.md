# Built-in MCP server

Orbitry can expose a Model Context Protocol (MCP) endpoint for agents and tools that speak Streamable HTTP.

## Enable

1. Open **Settings → Plugins → MCP**.
2. Turn on **Enable built-in MCP server** (off by default; older configs stay off).
3. Use the shown MCP URL (`http://127.0.0.1:<port>/mcp`).
4. Optionally generate a bearer token for non-loopback clients.

## Transport

- **HTTP:** `POST /mcp` on the same Orbitry process and port as the dashboard (Streamable HTTP / JSON-RPC).
- **Stdio (optional):** with Orbitry already running, `orbitry mcp` proxies stdio JSON-RPC to that `/mcp` endpoint.

## Auth

- Requests from loopback need no extra credentials.
- Non-loopback clients are only possible when LAN access is on. They must send `Authorization: Bearer <token>`. The token is generated in Settings and stored as an Argon2 hash.
- The dashboard session cookie never authorizes MCP.

## Tools

Read-only tools mirror the dashboard: projects, running apps, recently used, databases, models, logs, and safe settings (secrets redacted).

Action tools start, stop, or restart a **detected** project script (same paths as the UI). Arbitrary commands are not accepted.
