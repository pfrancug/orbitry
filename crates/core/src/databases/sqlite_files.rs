use super::*;

pub fn collect_sqlite_files(dir: &Path, out: &mut Vec<DatabaseInfo>) {
    let mut files = Vec::new();
    walk_sqlite(dir, dir, 0, &mut files);
    for (rel, size) in files {
        out.push(DatabaseInfo {
            engine: "sqlite".into(),
            source: DatabaseSource::File,
            detail: Some(rel.clone()),
            host: None,
            port: None,
            path: Some(rel),
            size_bytes: size,
        });
    }
}

pub fn walk_sqlite(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, Option<u64>)>) {
    if out.len() >= MAX_SQLITE_FILES || depth > MAX_SQLITE_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if out.len() >= MAX_SQLITE_FILES {
            break;
        }
        if path.is_dir() {
            if should_skip_dir(&path) {
                continue;
            }
            walk_sqlite(root, &path, depth + 1, out);
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !SQLITE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            continue;
        }
        // Skip obvious non-DB artifacts.
        if lower.ends_with(".db-journal")
            || lower.ends_with(".db-wal")
            || lower.ends_with(".db-shm")
            || lower.contains("thumbs")
        {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map(|p| display_path(p))
            .unwrap_or_else(|_| display_path(&path));
        let rel = rel.replace('\\', "/");
        if out.iter().any(|(existing, _)| existing == &rel) {
            continue;
        }
        let size = fs::metadata(&path).ok().map(|meta| meta.len());
        out.push((rel, size));
    }
}

pub fn should_skip_dir(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    name.starts_with('.') && name != ".prisma"
        || SKIP_DIRS.iter().any(|skip| *skip == name)
}
