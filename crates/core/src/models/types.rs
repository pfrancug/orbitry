use super::*;

/// Bump when the inventory shape or detection rules change.
pub const MODELS_SCANNER_VERSION: u32 = 6;

pub const OLLAMA_PORT: u16 = 11434;

pub const OLLAMA_HOST: [u8; 4] = [127, 0, 0, 1];

pub const HTTP_TIMEOUT: Duration = Duration::from_millis(800);

pub const BIN_MIN_BYTES: u64 = 2 * 1024 * 1024;

pub const ATTRIB_MAX_FILE_BYTES: u64 = 512 * 1024;

pub const ATTRIB_MAX_FILES: usize = 4000;

pub const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".venv",
    "venv",
    ".git",
    "dist",
    "target",
    "__pycache__",
    ".cache",
    ".svelte-kit",
    ".next",
    ".output",
    ".nuxt",
    "coverage",
    ".turbo",
    ".pnpm-store",
    "backups",
    "backup",
    "archive",
    "archives",
    "datasets",
    "dataset",
    ".huggingface",
    "huggingface",
    ".ollama",
    "lost+found",
];

pub const ATTRIB_SKIP_DIRS: &[&str] = &[
    "data",
    "datasets",
    "dataset",
    "outputs",
    "output",
    "logs",
    "tmp",
    "temp",
    "build",
    "vendor",
];

pub const WEIGHT_EXTS: &[&str] = &[
    "gguf", "ggml", "onnx", "safetensors", "pt", "pth", "ckpt", "joblib", "tflite",
];

pub const LARGE_ONLY_EXTS: &[&str] = &["bin", "pkl"];

pub const TEXT_EXTS: &[&str] = &[
    "py", "pyi", "ipynb", "ts", "tsx", "js", "jsx", "mjs", "cjs", "json", "jsonc", "toml",
    "yml", "yaml", "ini", "cfg", "conf", "env", "md", "rs", "go", "java", "kt", "cs", "rb",
    "php", "sh", "bash", "zsh", "ps1", "bat", "cmd", "svelte", "vue", "txt", "xml", "sql",
    "r", "jl", "lua", "plist",
];

pub const GENERIC_NEEDLES: &[&str] = &[
    "model", "models", "config", "weights", "cache", "hub", "main", "data", "default",
    "test", "vocab", "merges", "index", "license",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelsScanState {
    #[default]
    Idle,
    Scanning,
    Fresh,
    Cached,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsScanStatus {
    pub state: ModelsScanState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanned_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    pub project_id: String,
    pub project_name: String,
    pub project_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModel {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<ModelUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaInventory {
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_path: Option<String>,
    pub service_url: String,
    pub service_reachable: bool,
    pub models_dir: String,
    pub models_dir_bytes: u64,
    /// "api" when listed from the running service, "manifests" when read from disk.
    pub source: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<OllamaModel>,
}

impl Default for OllamaInventory {
    fn default() -> Self {
        Self {
            installed: false,
            version: None,
            install_path: None,
            service_url: format!("http://127.0.0.1:{OLLAMA_PORT}"),
            service_reachable: false,
            models_dir: String::new(),
            models_dir_bytes: 0,
            source: "manifests".into(),
            models: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedModel {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<ModelUsage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheSource {
    pub id: String,
    pub label: String,
    pub path: String,
    pub present: bool,
    pub total_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<CachedModel>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeightFile {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<ModelUsage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectWeights {
    pub project_id: String,
    pub project_name: String,
    pub project_path: String,
    pub total_bytes: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<WeightFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceTotal {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsInventory {
    pub scan: ModelsScanStatus,
    pub ollama: OllamaInventory,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub caches: Vec<CacheSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_files: Vec<ProjectWeights>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub totals: Vec<SourceTotal>,
    pub grand_total_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub scanner_version: u32,
}
