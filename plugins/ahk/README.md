# AutoHotkey plugin

Opt-in/out technology plugin for Orbitry. Core stays technology-agnostic:
this plugin owns all AutoHotkey-specific script recognition.

- `plugin.json` — manifest: toggle id (`ahkPlugin`, default on, Settings →
  Plugins), the declared script type (`.ahk`, kind `other`, source `ahk`),
  and its autostart eligibility.
- `classifier.rs` — the classifier implementation. It is included into
  `crates/core/src/plugins/ahk.rs` at build time (same embedding pattern as
  `plugins/config-bridge/` in `crates/core/src/plugins/bridge/plugin.rs`) and, at scan
  registration time, marks recognized `Other` scripts with the generic
  `autostartEligible` marker (`DetectedScript.autostart_eligible` in core).
  Core resolver and the UI mirror only read that marker; they contain no
  AutoHotkey strings.

Behavior preserved from the pre-plugin eligibility rules:

- Default autostart pick order: dev → preview → plugin-marked script.
- A named autostart entry resolves a plugin-marked script.
- Build and generic `Other` scripts are never marked.
- Scripts with a `blocked_reason` (required interpreter major missing) are
  never autostart-eligible, on either side; manual-start blocking is
  unchanged.
- Discovery boundary unchanged: only top-level `*.ahk` files in a project
  folder are registered, deeper ones are not.

Disabling the plugin (Settings → Technologies, `ahkPlugin=false`) removes the
marker again, so package scripts that merely invoke an `.ahk` file stay
listed as generic `Other` scripts without autostart eligibility. Top-level
`.ahk` files are then not registered by this plugin at all (existing
`ahk_active` scan behavior, unchanged).
