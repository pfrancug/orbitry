//! Detect AI-related project signals from manifests (no network).

use std::collections::BTreeSet;
use std::path::Path;

/// Known JS / Python / path signals that mark a project as AI-related.
const JS_AI_PACKAGES: &[&str] = &[
    "openai",
    "@anthropic-ai/sdk",
    "@anthropic-ai/sdk-beta",
    "ai",
    "@ai-sdk/openai",
    "@ai-sdk/anthropic",
    "@ai-sdk/google",
    "@ai-sdk/mistral",
    "langchain",
    "@langchain/core",
    "@langchain/openai",
    "@langchain/anthropic",
    "ollama",
    "transformers",
    "@xenova/transformers",
    "@huggingface/transformers",
    "@google/generative-ai",
    "@mistralai/mistralai",
    "groq-sdk",
    "together-ai",
    "cohere-ai",
    "replicate",
    "llamaindex",
    "langfuse",
];

const SWIFT_AI_PACKAGES: &[&str] = &[
    "mlx",
    "mlx-swift",
    "mlxsmooth",
    "whisperkit",
    "whisper.swift",
    "openai",
    "openai-kit",
    "swiftopenai",
    "langchain",
    "similaritysearchkit",
    "tokenizers",
    "coreml",
    "createml",
];

/// Plugin-produced inputs for AI dependency detection. The JS/Swift
/// package lists and rules below stay core; the Python name collection
/// lives in the python plugin classifier.
#[derive(Debug, Clone, Default)]
pub struct AiDependencyInputs {
    /// All JS dependency names (node plugin), when the manifest parsed.
    pub js_dep_names: Option<Vec<String>>,
    /// AI-filtered Python package names (python plugin classifier).
    pub python_ai_names: Vec<String>,
    /// Swift dependency/URL tokens (swift plugin).
    pub swift_dep_tokens: Vec<String>,
}

/// Detect AI dependency / tooling names under a project directory.
pub fn detect_ai_dependencies(dir: &Path) -> Vec<String> {
    let inputs = AiDependencyInputs {
        js_dep_names: crate::plugins::node::all_dep_names_in(dir),
        python_ai_names: crate::plugins::python::ai_dependency_names_in(dir),
        swift_dep_tokens: crate::plugins::swift::read_swift_dep_tokens(dir),
    };
    detect_ai_dependencies_from_inputs(dir, &inputs)
}

/// Same as [`detect_ai_dependencies`] but consuming plugin-produced inputs
/// (the scan path: disabled plugins contribute nothing).
pub fn detect_ai_dependencies_from_inputs(dir: &Path, inputs: &AiDependencyInputs) -> Vec<String> {
    let mut found = BTreeSet::new();
    collect_js_ai_from_names(inputs.js_dep_names.as_deref(), &mut found);
    for name in &inputs.python_ai_names {
        found.insert(name.clone());
    }
    collect_swift_ai_from_tokens(&inputs.swift_dep_tokens, &mut found);
    collect_path_hints(dir, &mut found);
    found.into_iter().collect()
}

fn collect_swift_ai_from_tokens(tokens: &[String], out: &mut BTreeSet<String>) {
    for token in tokens {
        let lower = token.to_ascii_lowercase();
        if SWIFT_AI_PACKAGES
            .iter()
            .any(|item| lower == *item || lower.contains(item))
        {
            out.insert(token.clone());
        }
    }
}

fn collect_js_ai_from_names(names: Option<&[String]>, out: &mut BTreeSet<String>) {
    let Some(names) = names else {
        return;
    };
    for name in names {
        if is_js_ai_package(name) {
            out.insert(name.clone());
        }
    }
}

fn is_js_ai_package(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if JS_AI_PACKAGES.iter().any(|item| *item == lower) {
        return true;
    }
    lower.starts_with("@ai-sdk/")
        || lower.starts_with("@anthropic-ai/")
        || lower.starts_with("@langchain/")
        || lower.starts_with("@huggingface/")
}

fn collect_path_hints(dir: &Path, out: &mut BTreeSet<String>) {
    let name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.contains("comfyui") || name.contains("comfy-ui") {
        out.insert("comfyui".into());
    }
    // Common ComfyUI / Stable Diffusion layout markers.
    for marker in ["models/checkpoints", "models/loras", "custom_nodes", "ComfyUI"] {
        if dir.join(marker).is_dir() {
            out.insert("comfyui".into());
            break;
        }
    }
}
