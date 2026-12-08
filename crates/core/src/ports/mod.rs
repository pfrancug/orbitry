//! Static and live port detection for project parts and running processes.
//!
//! An optional Node config-bridge plugin can later resolve code-based configs
//! exactly. When that plugin is missing (the default today), this module falls
//! back to environment files, CLI flags, regex on config sources, framework
//! defaults, log lines, and the live PID tree.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::{canonical, paths_equal, PortOverride};
use crate::ports_resolve::resolve_script_targets;
use crate::scripts::DetectedScript;
use crate::util::hide_console;

mod types;
mod names;
mod listeners;
mod detect;

pub use types::*;
pub use names::*;
pub use listeners::*;
pub use detect::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn named(port: u16, source: PortSource, name: &str) -> PortInfo {
        PortInfo::named(port, source, Some(name.to_string())).expect("plausible port")
    }

    #[test]
    fn port_assignments_read_env_fallbacks() {
        let samples = [
            "const PORT = Number(process.env.PORT) || 5177;",
            "const PORT = process.env.PORT ?? 5177;",
            "const PORT = parseInt(process.env.PORT || '5177');",
            "const PORT = parseInt(process.env.PORT || \"5177\", 10);",
            "const PORT = parseInt(process.env.PORT, 10) || 5177;",
            "const PORT = 5177;",
        ];
        for sample in samples {
            let found = ports_from_port_assignments(sample);
            assert!(
                found.contains(&5177),
                "expected 5177 in {sample:?}, got {found:?}"
            );
            assert!(
                !found.contains(&10),
                "must not treat parseInt radix 10 as a port in {sample:?}: {found:?}"
            );
        }
        assert_eq!(ports_from_port_assignments("const PORT = parseInt(process.env.PORT, 10);"), Vec::<u16>::new());
    }

    #[test]
    fn log_ports_only_come_from_listen_ready_lines() {
        let listen = ports_from_log("[server] API listening on http://127.0.0.1:5177");
        assert_eq!(listen.len(), 1);
        assert_eq!(listen[0].port, 5177);
        assert_eq!(listen[0].name.as_deref(), Some("server"));

        let vite = ports_from_log("[dashboard]  ➜  Local:   http://127.0.0.1:5178/");
        assert_eq!(vite.len(), 1);
        assert_eq!(vite[0].port, 5178);
        assert_eq!(vite[0].name.as_deref(), Some("dashboard"));

        let mention = ports_from_log("[server] Dashboard: http://127.0.0.1:5178");
        assert!(mention.is_empty(), "mentioned URL must not be a bound port: {mention:?}");

        let proxy = ports_from_log("[dashboard] Proxying /api to http://127.0.0.1:5177");
        assert!(proxy.is_empty(), "proxy mention must not be a bound port: {proxy:?}");
    }

    #[test]
    fn config_name_beats_log_name_for_the_same_port() {
        let mut ports = vec![named(5178, PortSource::Log, "server")];
        merge_ports(&mut ports, [named(5178, PortSource::Config, "dashboard")]);
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].name.as_deref(), Some("dashboard"));

        let mut ports = vec![named(5178, PortSource::Config, "dashboard")];
        merge_ports(&mut ports, [named(5178, PortSource::Log, "server")]);
        assert_eq!(ports[0].name.as_deref(), Some("dashboard"));
    }

    #[test]
    fn preferred_name_uses_config_then_log() {
        let expected = vec![
            named(3000, PortSource::Default, "server"),
            named(5178, PortSource::Config, "dashboard"),
        ];
        let logs = vec![
            named(5177, PortSource::Log, "server"),
            named(5178, PortSource::Log, "server"),
        ];
        let known: Vec<&PortInfo> = expected.iter().chain(logs.iter()).collect();
        assert_eq!(
            preferred_port_name(5178, Some("server"), known.iter().copied()),
            Some("dashboard".into())
        );
        assert_eq!(
            preferred_port_name(5177, Some("server"), known.iter().copied()),
            Some("server".into())
        );
        // A monorepo with explicit backend/frontend names stays correctly attributed.
        let expected = vec![
            named(3190, PortSource::Config, "backend"),
            named(5190, PortSource::Config, "frontend"),
        ];
        let logs = vec![
            named(3190, PortSource::Log, "backend"),
            named(5190, PortSource::Log, "frontend"),
        ];
        let known: Vec<&PortInfo> = expected.iter().chain(logs.iter()).collect();
        assert_eq!(
            preferred_port_name(3190, Some("backend"), known.iter().copied()),
            Some("backend".into())
        );
        assert_eq!(
            preferred_port_name(5190, Some("frontend"), known.iter().copied()),
            Some("frontend".into())
        );
    }

    #[test]
    fn env_value_wins_over_assignment_fallback() {
        let sample = "const PORT = Number(process.env.PORT) || 5177;";
        let mut env = HashMap::new();
        env.insert("port".into(), 4000);
        let found = resolved_port_assignments(sample, &env);
        assert_eq!(found, vec![(4000, PortSource::Env)]);
        assert_eq!(
            resolved_port_assignments(sample, &HashMap::new()),
            vec![(5177, PortSource::Config)]
        );
        assert_eq!(
            resolved_port_assignments("const PORT = process.env['PORT'] ?? 5177;", &env),
            vec![(4000, PortSource::Env)]
        );
        assert_eq!(
            resolved_port_assignments("const PORT = parseInt(process.env.PORT || '5177', 10);", &env),
            vec![(4000, PortSource::Env)]
        );
        // A hardcoded port is not replaced by a different env value.
        assert_eq!(
            resolved_port_assignments("const PORT = 5177;", &env),
            vec![(5177, PortSource::Config)]
        );
    }

    #[test]
    fn inline_script_env_sets_port() {
        let found = bindings_from_inline_env("PORT=4000 tsx watch src/index.ts");
        assert_eq!(found, vec![("port".into(), 4000)]);
        let found = bindings_from_inline_env("cross-env PORT=4000 npm run dev");
        assert_eq!(found, vec![("port".into(), 4000)]);
        let found = bindings_from_env_text("PORT=4000\n# comment\nSECRET=nope\nTIMEOUT=5000\n");
        assert_eq!(found, vec![("port".into(), 4000), ("timeout".into(), 5000)]);
        assert!(is_port_env_key("PORT"));
        assert!(is_port_env_key("api_port"));
        assert!(!is_port_env_key("timeout"));
        assert!(!is_port_env_key("secret"));
    }
}
