//! Fixture drift check for the `/api/config` response shape.
//!
//! The server (`crates/server/src/server/types.rs`, `ConfigResponse`)
//! returns a flattened `orbitry_core::Config` plus server-added keys.
//! That contract is pinned here without launching the app:
//!
//! - a fully populated `Config` is serialized (non-default values, so no
//!   `skip_serializing_if` field stays hidden), the never-sent
//!   `lanPasswordHash` is dropped (the server clears it before responding),
//!   and the result is unioned with `SERVER_KEYS` below, which mirrors the
//!   extra `ConfigResponse` fields in the server crate;
//! - the sorted union must equal the committed fixture
//!   `fixtures/api-config-keys.json` exactly — adding/renaming a `Config`
//!   field or a server response field without updating the fixture fails.
//!
//! The same fixture is checked against the UI-side `AppConfig` type by
//! `ui/scripts/check-config-fixture.mjs` (`npm run check:config-fixture`).

use std::collections::BTreeSet;

use orbitry_core::{
    AutostartApp, Config, ConfigBridgeMode, OpenInTargets, PortOverride, ScriptKind,
    ScriptPattern, ScriptScope,
};

/// Keys the server adds around the flattened `Config` (see `ConfigResponse`
/// in `crates/server/src/server/types.rs`). Keep in sync with that struct.
const SERVER_KEYS: &[&str] = &[
    "defaultPatterns",
    "bridgeStatus",
    "ahkStatus",
    "plugins",
    "autostart",
    "lanPasswordSet",
    "lanUrls",
    "lanBound",
    "lanRestartRequired",
];

fn fully_populated_config() -> Config {
    Config {
        roots: vec!["/example/roots".to_string()],
        script_patterns: vec![ScriptPattern {
            kind: ScriptKind::Dev,
            scope: ScriptScope::Fe,
            pattern: "dev".to_string(),
        }],
        port_overrides: vec![PortOverride {
            part_id: "example-part".to_string(),
            port: 5173,
            name: Some("dev".to_string()),
            health_url: None,
            ignore: false,
        }],
        config_bridge: ConfigBridgeMode::On,
        bridge_opt_in_roots: vec!["/example/roots".to_string()],
        bridge_opt_in_projects: vec!["/example/roots/example".to_string()],
        auto_check_updates: false,
        log_limit_mb: 5,
        autostart_apps: vec![AutostartApp {
            part_id: "example-part".to_string(),
            script: "dev".to_string(),
            source: None,
        }],
        desktop_notifications: true,
        ignored_projects: vec!["ignored-example".to_string()],
        open_in: OpenInTargets {
            terminal: false,
            vscode: true,
            cursor: true,
            explorer: true,
        },
        models_include_docs: true,
        ahk_plugin: false,
        lang_node: false,
        lang_rust: false,
        lang_python: false,
        lang_docker: false,
        lang_swift: false,
        lang_go: false,
        scan_git_only: false,
        lan_access: true,
        lan_password_hash: "set-but-never-sent".to_string(),
    }
}

#[test]
fn api_config_response_keys_match_fixture() {
    let value = serde_json::to_value(fully_populated_config()).expect("config serializes");
    let object = value.as_object().expect("config serializes to an object");

    let mut keys: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    // The server clears lan_password_hash before responding (and it is
    // skipped when empty), so it is never part of the response contract.
    keys.remove("lanPasswordHash");
    keys.extend(SERVER_KEYS.iter().copied());

    let fixture: Vec<String> = serde_json::from_str(include_str!(
        "fixtures/api-config-keys.json"
    ))
    .expect("fixture parses");
    let expected: BTreeSet<&str> = fixture.iter().map(String::as_str).collect();

    assert!(
        !expected.contains("lanPasswordHash"),
        "fixture must not publish the LAN password hash key"
    );
    assert_eq!(
        keys, expected,
        "/api/config keys drifted from fixtures/api-config-keys.json"
    );
}
