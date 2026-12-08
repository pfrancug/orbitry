# Docker Compose projects plugin

Opt-in/out technology detector plugin for Orbitry, loaded in the same uniform way as the AutoHotkey and config-bridge plugins: one `plugins/registry.toml` entry (toggle `langDocker`, default on, Settings -> Technologies) plus `classifier.rs` here, embedded into core with `include!`.

- `plugin.json` — manifest: toggle id and detection declaration (markers + project kind).
- `classifier.rs` — the classifier implementation the generic core scan dispatches to when the plugin is enabled and a marker matches. Disabling the plugin means the detector does not run; the project falls back to the next matching plugin or the core generic git fallback.
