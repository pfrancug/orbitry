# LAN access

Orbitry’s dashboard listens on loopback by default. Optional LAN access is configured under **Settings → Network**.

## Behaviour

- LAN access stays **off** until you enable it and set a password.
- With LAN on, Orbitry binds all interfaces on its HTTP port when it starts. Changing that preference applies **after you restart Orbitry**.
- Requests from this machine’s loopback address stay password-free.
- Requests from other addresses must sign in. The password is stored as an Argon2 hash. A session cookie (HttpOnly, SameSite=Strict, long expiry) is issued on success. The cookie is not marked Secure, because the LAN dashboard uses plain HTTP.
- Changing or clearing the password invalidates every LAN session.
- The optional MCP endpoint (`/mcp`) does not accept the dashboard session cookie. Non-loopback MCP clients need a separate bearer token from Settings → Plugins → MCP. See [mcp.md](./mcp.md).

## Windows Firewall

On Windows, allow **inbound TCP** on Orbitry’s port for the **Private** profile so other devices on the LAN can reach the dashboard. Without that rule, the browser on another device will not connect even when LAN access is enabled.
