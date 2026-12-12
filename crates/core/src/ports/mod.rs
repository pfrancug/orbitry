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

    fn plugin_script(name: &str, kind: crate::config::ScriptKind, command: &str) -> DetectedScript {
        DetectedScript {
            name: name.into(),
            command: command.into(),
            kind,
            scope: crate::config::ScriptScope::Shared,
            cwd: None,
            source: crate::scripts::ScriptSource::Python,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        }
    }

    #[test]
    fn default_ports_need_server_shape_for_other_scripts() {
        let dir = std::env::temp_dir().join(format!(
            "orbitry-ports-defaults-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A Python project marker; `infer_framework` would report 8000.
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();

        let cli = plugin_script("cli", crate::config::ScriptKind::Other, "python cli.py");
        let ports = detect_static_ports(
            &dir,
            std::slice::from_ref(&cli),
            None,
            Some("python"),
            Some(crate::scripts::ScriptSource::Python),
        );
        assert!(
            ports.is_empty(),
            "a CLI entry point is not a server: {ports:?}"
        );

        let flagged = plugin_script(
            "cli",
            crate::config::ScriptKind::Other,
            "python cli.py --port 9001",
        );
        let ports = detect_static_ports(
            &dir,
            std::slice::from_ref(&flagged),
            None,
            Some("python"),
            Some(crate::scripts::ScriptSource::Python),
        );
        assert_eq!(
            ports.iter().map(|port| port.port).collect::<Vec<_>>(),
            vec![9001],
            "an explicit --port is still detected"
        );

        let dev = plugin_script("app", crate::config::ScriptKind::Dev, "python app.py");
        let ports = detect_static_ports(
            &dir,
            std::slice::from_ref(&dev),
            None,
            Some("python"),
            Some(crate::scripts::ScriptSource::Python),
        );
        assert_eq!(
            ports.iter().map(|port| port.port).collect::<Vec<_>>(),
            vec![8000],
            "a dev script keeps its framework default"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A mixed Node + Python project with the same script name: each source
    /// keeps only its own flags and framework default.
    #[test]
    fn same_name_scripts_keep_source_aware_expected_ports() {
        use crate::config::{ScriptKind, ScriptScope};
        use crate::scripts::{DetectedScript, ScriptSource};

        let dir = std::env::temp_dir().join(format!(
            "orbitry-ports-sources-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"mixed","scripts":{"dev":"cross-env PORT=4401 vite --port 4400"},"dependencies":{"vite":"1"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"mixed\"\n").unwrap();

        let script = |command: &str, source| DetectedScript {
            name: "dev".into(),
            command: command.into(),
            kind: ScriptKind::Dev,
            scope: ScriptScope::Shared,
            cwd: None,
            source,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        };
        let scripts = vec![
            script("cross-env PORT=4401 vite --port 4400", ScriptSource::Package),
            script("python -m pkg.cli", ScriptSource::Python),
        ];

        let node = detect_expected_ports(&dir, &scripts, Some("dev"), None, Some(ScriptSource::Package));
        assert_eq!(
            node.iter().map(|port| port.port).collect::<Vec<_>>(),
            vec![4400, 4401],
            "the Node dev keeps its own --port and inline PORT="
        );

        let python = detect_expected_ports(&dir, &scripts, Some("dev"), None, Some(ScriptSource::Python));
        assert_eq!(
            python.iter().map(|port| port.port).collect::<Vec<_>>(),
            vec![8000],
            "the Python dev must not inherit the Node flags, inline env or the Vite default"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Python script that happens to share the name of a delegating
    /// `package.json` script must not follow that script's composite or
    /// workspace child, and so must not pick up the child's ports. The Node
    /// script of the same name still follows it.
    #[test]
    fn plugin_scripts_never_expand_a_foreign_package_graph() {
        use crate::config::{ScriptKind, ScriptScope};
        use crate::scripts::{DetectedScript, ScriptSource};

        let dir = std::env::temp_dir().join(format!(
            "orbitry-ports-foreign-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"root","scripts":{"dev":"npm --prefix web run dev"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"mixed\"\n").unwrap();
        std::fs::write(
            dir.join("web/package.json"),
            r#"{"name":"web","scripts":{"dev":"vite --port 4501"},"dependencies":{"vite":"1"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("web/.env"), "PORT=4502\n").unwrap();
        std::fs::write(
            dir.join("web/vite.config.ts"),
            "export default { server: { port: 4503 } };\n",
        )
        .unwrap();

        let script = |command: &str, source| DetectedScript {
            name: "dev".into(),
            command: command.into(),
            kind: ScriptKind::Dev,
            scope: ScriptScope::Shared,
            cwd: None,
            source,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        };
        let scripts = vec![
            script("npm --prefix web run dev", ScriptSource::Package),
            script("python -m pkg.cli", ScriptSource::Python),
        ];

        let node = detect_expected_ports(&dir, &scripts, Some("dev"), None, Some(ScriptSource::Package));
        let node_ports: Vec<u16> = node.iter().map(|port| port.port).collect();
        for expected in [4501, 4502, 4503] {
            assert!(
                node_ports.contains(&expected),
                "the Node dev follows its child package and keeps {expected}: {node_ports:?}"
            );
        }

        let python = detect_expected_ports(&dir, &scripts, Some("dev"), None, Some(ScriptSource::Python));
        assert_eq!(
            python.iter().map(|port| port.port).collect::<Vec<_>>(),
            vec![8000],
            "the Python dev never reads the child package's ports: {python:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A plugin `Other` script gets no framework default, because the manager
    /// now passes the resolved script list instead of an empty one.
    #[test]
    fn expected_ports_of_a_plugin_other_script_keep_no_default() {
        let dir = std::env::temp_dir().join(format!(
            "orbitry-ports-other-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();

        let cli = plugin_script("cli", crate::config::ScriptKind::Other, "python cli.py");
        let ports = detect_expected_ports(
            &dir,
            std::slice::from_ref(&cli),
            Some("cli"),
            None,
            Some(crate::scripts::ScriptSource::Python),
        );
        assert!(ports.is_empty(), "a CLI entry point has no default port: {ports:?}");

        let flagged = plugin_script(
            "cli",
            crate::config::ScriptKind::Other,
            "python cli.py --port 9001",
        );
        let ports = detect_expected_ports(
            &dir,
            std::slice::from_ref(&flagged),
            Some("cli"),
            None,
            Some(crate::scripts::ScriptSource::Python),
        );
        assert_eq!(
            ports.iter().map(|port| port.port).collect::<Vec<_>>(),
            vec![9001],
            "an explicit --port is still expected"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
