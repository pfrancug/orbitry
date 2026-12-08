use super::*;

pub fn scan_project_weights(roots: &[String], groups: &[RepoGroup], index: &mut ModelsIndex) -> Vec<ProjectWeights> {
    let mut by_project: BTreeMap<String, ProjectWeights> = BTreeMap::new();
    for root in roots {
        let root_path = PathBuf::from(root);
        if !root_path.exists() {
            continue;
        }
        let mut files = Vec::new();
        if root_path.is_file() {
            if let Ok(meta) = fs::symlink_metadata(&root_path) {
                files.push((root_path, meta.len()));
            }
        } else {
            walk_weights_indexed(&root_path, index, &mut files);
        }
        for (path, size) in files {
            if !is_weight_file(&path, size) {
                continue;
            }
            let (project_id, project_name, project_path) =
                project_for(&path, groups, roots);
            let entry = by_project
                .entry(project_id.clone())
                .or_insert_with(|| ProjectWeights {
                    project_id,
                    project_name,
                    project_path,
                    total_bytes: 0,
                    files: Vec::new(),
                });
            entry.total_bytes += size;
            entry.files.push(WeightFile {
                name: file_name(&path),
                path: display_path(&path),
                size_bytes: size,
                used_by: Vec::new(),
            });
        }
    }
    let mut projects: Vec<ProjectWeights> = by_project.into_values().collect();
    for project in &mut projects {
        project
            .files
            .sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));
    }
    projects.sort_by(|a, b| b.total_bytes.cmp(&a.total_bytes).then_with(|| a.project_name.cmp(&b.project_name)));
    projects
}

pub fn is_weight_file(path: &Path, size: u64) -> bool {
    if is_false_positive(path) {
        return false;
    }
    if has_ext(path, WEIGHT_EXTS) {
        return true;
    }
    has_ext(path, LARGE_ONLY_EXTS) && size > BIN_MIN_BYTES
}

pub fn is_false_positive(path: &Path) -> bool {
    let raw = path.to_string_lossy().to_ascii_lowercase();
    if raw.contains("tokenizer") || raw.contains("tokenisers") {
        return true;
    }
    if raw.contains("put_") && raw.contains("_here") {
        return true;
    }
    if raw.contains("placeholder") || raw.contains("put_loras_here") {
        return true;
    }
    let name = file_name(path).to_ascii_lowercase();
    matches!(name.as_str(), ".gitkeep" | "desktop.ini" | "thumbs.db")
}

pub fn project_for(path: &Path, groups: &[RepoGroup], roots: &[String]) -> (String, String, String) {
    let mut best: Option<(&RepoGroup, usize)> = None;
    for group in groups {
        let group_path = PathBuf::from(&group.path);
        if path_is_within(path, &group_path) {
            let len = normalize_path_str(&group.path).len();
            if best.map(|(_, existing)| len > existing).unwrap_or(true) {
                best = Some((group, len));
            }
        }
    }
    if let Some((group, _)) = best {
        return (
            group.id.clone(),
            group.name.clone(),
            display_path(Path::new(&group.path)),
        );
    }
    if let Some(git_root) = find_git_root(path) {
        let git_disp = display_path(&canonical(&git_root));
        if let Some(group) = groups.iter().find(|group| {
            paths_equal(&group.path, &git_disp) || paths_equal(&group.id, &git_disp)
        }) {
            return (
                group.id.clone(),
                group.name.clone(),
                display_path(Path::new(&group.path)),
            );
        }
        let name = file_name(&git_root);
        return (git_disp.clone(), name, git_disp);
    }
    for root in roots {
        let root_path = PathBuf::from(root);
        if !path_is_within(path, &root_path) {
            continue;
        }
        let root_c = canonical(&root_path);
        let path_c = canonical(path);
        if let Ok(rel) = path_c.strip_prefix(&root_c).or_else(|_| path.strip_prefix(&root_path)) {
            if let Some(first) = rel.iter().next() {
                let folder = root_path.join(first);
                if folder.is_dir() {
                    let folder_disp = display_path(&canonical(&folder));
                    if let Some(group) = groups.iter().find(|group| {
                        paths_equal(&group.path, &folder_disp) || paths_equal(&group.id, &folder_disp)
                    }) {
                        return (
                            group.id.clone(),
                            group.name.clone(),
                            display_path(Path::new(&group.path)),
                        );
                    }
                    let name = first.to_string_lossy().to_string();
                    return (folder_disp.clone(), name, folder_disp);
                }
            }
            let root_disp = display_path(&root_c);
            return (root_disp.clone(), file_name(&root_c), root_disp);
        }
    }
    // Last resort: nearest folder name, not every path segment.
    let parent = path.parent().unwrap_or(path);
    (display_path(parent), file_name(parent), display_path(parent))
}

pub fn path_is_within(path: &Path, root: &Path) -> bool {
    // normalize_path_str rewrites separators to `\` on every platform, so the
    // containment suffix must always be `\` (not the OS native separator).
    let path_l = normalize_path_str(&display_path(&canonical(path))).to_ascii_lowercase();
    let root_l = normalize_path_str(&display_path(&canonical(root))).to_ascii_lowercase();
    if path_l == root_l {
        return true;
    }
    if root_l.is_empty() {
        return false;
    }
    path_l.starts_with(&(root_l + "\\"))
}

pub fn attribute_usages(
    ollama: &mut OllamaInventory,
    caches: &mut [CacheSource],
    project_files: &mut [ProjectWeights],
    roots: &[String],
    groups: &[RepoGroup],
    index: &mut ModelsIndex,
    include_docs: bool,
) {
    let mut needles: Vec<AttribNeedle> = Vec::new();
    for model in &ollama.models {
        push_needles(&mut needles, AttribTarget::Ollama(model.name.clone()), &model.name, None);
    }
    for cache in caches.iter() {
        for model in &cache.models {
            push_needles(
                &mut needles,
                AttribTarget::Cache {
                    source: cache.id.clone(),
                    name: model.name.clone(),
                },
                &model.name,
                Some(&model.path),
            );
        }
    }
    for project in project_files.iter() {
        for file in &project.files {
            push_needles(
                &mut needles,
                AttribTarget::ProjectFile {
                    project_id: project.project_id.clone(),
                    name: file.name.clone(),
                },
                &file.name,
                Some(&file.path),
            );
        }
    }
    if needles.is_empty() {
        return;
    }
    needles.sort_by(|a, b| b.pattern.len().cmp(&a.pattern.len()));
    let needle_fp = attrib_needle_fingerprint(&needles);
    let reuse_attrib = index.attrib_fingerprint.as_deref() == Some(needle_fp.as_str());
    let mut next_attrib: BTreeMap<String, AttribFile> = BTreeMap::new();

    let mut hits: Vec<(AttribTarget, ModelUsage)> = Vec::new();
    for root in roots {
        let root_path = PathBuf::from(root);
        if !root_path.exists() {
            continue;
        }
        let mut files = Vec::new();
        walk_files(&root_path, WalkMode::Attribution, &mut files);
        let mut read = 0_usize;
        for (path, size) in files {
            if size == 0 || size > ATTRIB_MAX_FILE_BYTES || !is_text_file(&path) {
                continue;
            }
            if !include_docs && is_docs_markdown(&path) {
                continue;
            }
            if read >= ATTRIB_MAX_FILES {
                break;
            }
            let key = display_path(&path);
            let mtime = fs::metadata(&path).ok().and_then(|meta| meta_mtime_ms(&meta));
            let cached = reuse_attrib
                .then(|| index.attrib_files.get(&key))
                .flatten()
                .filter(|item| item.size == size && item.mtime == mtime);
            let matched: Vec<String> = if let Some(cached) = cached {
                cached.hits.clone()
            } else {
                let Ok(raw) = fs::read_to_string(&path) else {
                    continue;
                };
                read += 1;
                let lower = raw.to_ascii_lowercase();
                needles
                    .iter()
                    .filter(|needle| lower.contains(&needle.pattern))
                    .map(|needle| needle.pattern.clone())
                    .collect()
            };
            next_attrib.insert(
                key.clone(),
                AttribFile {
                    size,
                    mtime,
                    hits: matched.clone(),
                },
            );
            if matched.is_empty() {
                continue;
            }
            let (project_id, project_name, project_path) = project_for(&path, groups, roots);
            let rel = display_path(&path);
            for needle in &needles {
                if !matched.iter().any(|item| item == &needle.pattern) {
                    continue;
                }
                hits.push((
                    needle.target.clone(),
                    ModelUsage {
                        project_id: project_id.clone(),
                        project_name: project_name.clone(),
                        project_path: project_path.clone(),
                        files: vec![rel.clone()],
                    },
                ));
            }
        }
    }
    index.attrib_fingerprint = Some(needle_fp);
    index.attrib_files = next_attrib;

    for (target, usage) in hits {
        match target {
            AttribTarget::Ollama(name) => {
                if let Some(model) = ollama.models.iter_mut().find(|item| item.name == name) {
                    merge_usage(&mut model.used_by, usage);
                }
            }
            AttribTarget::Cache { source, name } => {
                if let Some(cache) = caches.iter_mut().find(|item| item.id == source) {
                    if let Some(model) = cache.models.iter_mut().find(|item| item.name == name) {
                        merge_usage(&mut model.used_by, usage);
                    }
                }
            }
            AttribTarget::ProjectFile { project_id, name } => {
                if let Some(project) = project_files
                    .iter_mut()
                    .find(|item| item.project_id == project_id)
                {
                    if let Some(file) = project.files.iter_mut().find(|item| item.name == name) {
                        merge_usage(&mut file.used_by, usage);
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
pub enum AttribTarget {
    Ollama(String),
    Cache { source: String, name: String },
    ProjectFile { project_id: String, name: String },
}

pub struct AttribNeedle {
    pub(crate) pattern: String,
    pub(crate) target: AttribTarget,
}

pub fn push_needles(into: &mut Vec<AttribNeedle>, target: AttribTarget, name: &str, path: Option<&str>) {
    let mut seen = BTreeSet::new();
    let mut add = |raw: &str, target: AttribTarget| {
        let pattern = raw.trim().to_ascii_lowercase();
        if !is_useful_needle(&pattern) || !seen.insert(pattern.clone()) {
            return;
        }
        into.push(AttribNeedle { pattern, target });
    };
    add(name, target.clone());
    if let Some(slash) = name.rfind('/') {
        add(&name[slash + 1..], target.clone());
    }
    if let Some(colon) = name.rfind(':') {
        // Full "name:tag" is the primary needle; the untagged name is only used
        // when it stays distinctive.
        let untagged = &name[..colon];
        if untagged.contains('/') || untagged.len() >= 8 {
            add(untagged, target.clone());
        }
    }
    if let Some(path) = path {
        add(&file_name(Path::new(path)), target);
    }
}

pub fn is_useful_needle(pattern: &str) -> bool {
    if pattern.len() < 4 {
        return false;
    }
    if GENERIC_NEEDLES.iter().any(|item| *item == pattern) {
        return false;
    }
    if pattern.len() < 5 && !pattern.contains('/') && !pattern.contains(':') && !pattern.contains('.')
    {
        return false;
    }
    true
}

pub fn merge_usage(slot: &mut Vec<ModelUsage>, usage: ModelUsage) {
    if let Some(existing) = slot
        .iter_mut()
        .find(|item| paths_equal(&item.project_id, &usage.project_id))
    {
        for file in usage.files {
            if !existing
                .files
                .iter()
                .any(|item| paths_equal(item, &file))
            {
                existing.files.push(file);
            }
        }
        return;
    }
    slot.push(usage);
}

#[derive(Clone, Copy)]
pub enum WalkMode {
    Weights,
    Attribution,
}

pub fn walk_files(root: &Path, mode: WalkMode, out: &mut Vec<(PathBuf, u64)>) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if is_skipped_dir(&path, mode) {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if meta.is_file() {
                let size = meta.len();
                if matches!(mode, WalkMode::Weights) && !is_weight_file(&path, size) {
                    continue;
                }
                out.push((path, size));
            }
        }
    }
}

pub fn is_skipped_dir(path: &Path, mode: WalkMode) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if SKIP_DIRS.iter().any(|skip| name.eq_ignore_ascii_case(skip)) {
        return true;
    }
    matches!(mode, WalkMode::Attribution)
        && ATTRIB_SKIP_DIRS
            .iter()
            .any(|skip| name.eq_ignore_ascii_case(skip))
}

pub fn is_text_file(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        if name.starts_with(".env") {
            return true;
        }
    }
    has_ext(path, TEXT_EXTS)
}

/// README*.md and anything under a docs/ folder — skipped unless include_docs.
pub fn is_docs_markdown(path: &Path) -> bool {
    if !has_ext(path, &["md"]) {
        return false;
    }
    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower == "readme.md" || lower.starts_with("readme.") {
            return true;
        }
    }
    path.components().any(|comp| {
        comp.as_os_str()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("docs"))
    })
}

pub fn has_ext(path: &Path, exts: &[&str]) -> bool {
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    exts.iter().any(|item| ext.eq_ignore_ascii_case(item))
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| display_path(path))
}

pub fn rel_name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .filter(|rel| !rel.is_empty())
        .unwrap_or_else(|| file_name(path))
}

pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0_u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let child = entry.path();
            let Ok(meta) = fs::symlink_metadata(&child) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(child);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

pub fn meta_mtime_ms(meta: &fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
}

pub fn home_dir() -> Option<PathBuf> {
    if let Some(path) = dirs::home_dir() {
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    if let Some(path) = env_path("USERPROFILE") {
        return Some(path);
    }
    let drive = std::env::var("HOMEDRIVE").ok();
    let rest = std::env::var("HOMEPATH").ok();
    match (drive, rest) {
        (Some(drive), Some(rest)) if !drive.trim().is_empty() && !rest.trim().is_empty() => {
            Some(PathBuf::from(format!("{drive}{rest}")))
        }
        _ => None,
    }
}

pub fn unix_cache_home() -> Option<PathBuf> {
    if let Some(path) = env_path("XDG_CACHE_HOME") {
        return Some(path);
    }
    home_dir().map(|home| home.join(".cache"))
}

pub fn env_path(key: &str) -> Option<PathBuf> {
    let value = std::env::var(key).ok()?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

pub fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default()
}

pub fn http_get_json(path: &str) -> CoreResult<serde_json::Value> {
    let body = http_get(path)?;
    serde_json::from_str(&body)
        .map_err(|err| CoreError::message(format!("ollama json {path}: {err}")))
}

pub fn http_get(path: &str) -> CoreResult<String> {
    let addr = SocketAddr::from((OLLAMA_HOST, OLLAMA_PORT));
    let mut stream = TcpStream::connect_timeout(&addr, HTTP_TIMEOUT)
        .map_err(|err| CoreError::message(format!("connect 127.0.0.1:{OLLAMA_PORT}: {err}")))?;
    stream.set_read_timeout(Some(HTTP_TIMEOUT))?;
    stream.set_write_timeout(Some(HTTP_TIMEOUT))?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{OLLAMA_PORT}\r\nUser-Agent: Orbitry\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|err| CoreError::message(format!("write {path}: {err}")))?;
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|err| CoreError::message(format!("read {path}: {err}")))?;
    let text = String::from_utf8_lossy(&raw);
    let (header, body) = text.split_once("\r\n\r\n").or_else(|| text.split_once("\n\n")).ok_or_else(|| {
        CoreError::message(format!("ollama {path}: malformed response"))
    })?;
    let status = header
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .nth(1)
        .unwrap_or("");
    if status != "200" {
        return Err(CoreError::message(format!("ollama {path}: HTTP {status}")));
    }
    Ok(body.trim_end_matches('\0').to_string())
}

/// Minimal RFC 3339 / ISO-8601 parser for Ollama's `modified_at` values.
pub fn parse_rfc3339_ms(input: &str) -> Option<i64> {
    let s = input.trim();
    let (date, rest) = s.split_once('T').or_else(|| s.split_once('t'))?;
    let mut date_parts = date.split('-');
    let year: i32 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    let (time, offset) = split_offset(rest)?;
    let mut time_parts = time.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let second_raw = time_parts.next().unwrap_or("0");
    let (second_str, frac) = second_raw
        .split_once('.')
        .unwrap_or((second_raw, "0"));
    let second: i64 = second_str.parse().ok()?;
    let frac_digits: String = frac.chars().filter(|ch| ch.is_ascii_digit()).take(3).collect();
    let millis: i64 = format!("{:0<3}", frac_digits).parse().ok().unwrap_or(0);
    let days = days_from_civil(year, month, day)?;
    let mut total = days * 86_400 + hour * 3600 + minute * 60 + second;
    total -= offset;
    Some(total * 1000 + millis)
}

pub fn split_offset(time: &str) -> Option<(&str, i64)> {
    if let Some(stripped) = time.strip_suffix('Z').or_else(|| time.strip_suffix('z')) {
        return Some((stripped, 0));
    }
    let bytes = time.as_bytes();
    let pos = time.rfind(['+', '-'])?;
    if pos == 0 {
        return None;
    }
    let (clock, offset) = time.split_at(pos);
    let sign = if offset.starts_with('-') { -1 } else { 1 };
    let body = &offset[1..];
    let (oh, om) = if body.contains(':') {
        let (h, m) = body.split_once(':')?;
        (h, m)
    } else if body.len() == 4 {
        (&body[..2], &body[2..])
    } else if body.len() == 2 {
        (body, "0")
    } else {
        return None;
    };
    let hours: i64 = oh.parse().ok()?;
    let minutes: i64 = om.parse().ok().unwrap_or(0);
    let _ = bytes;
    Some((clock, sign * (hours * 3600 + minutes * 60)))
}

pub fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 || day > 31 {
        return None;
    }
    let mut y = year as i64;
    let m = month as i64;
    if m <= 2 {
        y -= 1;
    }
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}
