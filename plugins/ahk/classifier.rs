// AutoHotkey plugin classifier.
//
// This file is the plugin implementation and lives in `plugins/ahk/`; it is
// included into `crates/core/src/plugins/ahk.rs` with `include!`, the same embedding
// pattern the config-bridge plugin uses in `crates/core/src/plugins/bridge/plugin.rs`.
// Core knows nothing about AutoHotkey: at scan registration time this
// classifier marks the scripts it recognizes with the generic
// `autostart_eligible` marker on `DetectedScript`, and core plus the UI only
// ever read that marker.

/// True when a registered script is clearly AutoHotkey: registered by this
/// plugin (`source == Ahk`), or its command ends in `.ahk`, or it invokes
/// AutoHotkey for a `.ahk` target.
pub(crate) fn is_ahk_script(source_is_ahk: bool, command: &str) -> bool {
    if source_is_ahk {
        return true;
    }
    let command = command.trim().to_ascii_lowercase();
    let command =
        command.trim_end_matches(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\'');
    command.ends_with(".ahk") || (command.contains("autohotkey") && command.contains(".ahk"))
}

/// Mark every already-registered `Other` script this plugin recognizes with
/// the generic autostart marker. Called from the scan only when the plugin
/// toggle is on, so disabling the plugin removes the marker (and with it
/// autostart eligibility) while already-listed scripts stay listed.
pub(crate) fn apply_autostart_markers(scripts: &mut [DetectedScript]) {
    for script in scripts {
        if script.kind == ScriptKind::Other
            && is_ahk_script(script.source == ScriptSource::Ahk, &script.command)
        {
            script.autostart_eligible = true;
        }
    }
}
