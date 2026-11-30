use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use crate::vault_config::{LoadedVaultConfig, VaultConfig, Zone};

pub(crate) const STATE_DIR: &str = ".wikra";
pub(crate) const LEGACY_STATE_DIR: &str = ".flash-marking-down";
pub(crate) const DEFAULT_RAW_DIR: &str = "raw";
pub(crate) const STANDARD_CAPTURE_DIR: &str = "raw/notes";
pub(crate) const DEFAULT_CAPTURE_DIR: &str = "notes";
const STATE_DB_NAME: &str = "state.sqlite";
const REPARSE_POINT: u32 = 0x0400;

pub(crate) struct WorkspaceFiles {
    root: PathBuf,
    state: PathBuf,
    database: PathBuf,
    pub(crate) vault: Arc<RwLock<LoadedVaultConfig>>,
}

pub(crate) struct MarkdownEntry {
    pub(crate) relative_path: String,
    pub(crate) mtime_ns: i64,
    pub(crate) file_size: i64,
}

impl WorkspaceFiles {
    pub(crate) fn open(root: &Path, state_dir_name: &str) -> io::Result<Self> {
        Self::open_layout(root, state_dir_name, true)
    }

    pub(crate) fn open_read_only(root: &Path) -> io::Result<Self> {
        Self::open_layout(root, STATE_DIR, false)
    }

    fn open_layout(root: &Path, state_dir_name: &str, create: bool) -> io::Result<Self> {
        validate_component(OsStr::new(state_dir_name))?;
        let root = workspace_root(root)?;
        let missing = |path: &Path| {
            fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
        };
        let state_dir_name = if state_dir_name == STATE_DIR
            && missing(&root.join(STATE_DIR).join(STATE_DB_NAME))
            && !missing(&root.join(LEGACY_STATE_DIR).join(STATE_DB_NAME))
        {
            LEGACY_STATE_DIR
        } else {
            state_dir_name
        };
        let state = root.join(state_dir_name);
        if create {
            match fs::create_dir(&state) {
                Ok(()) => (),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
        }
        let state = match existing_path(&state)? {
            Some(resolved) if resolved.is_dir() => resolved,
            None if !create => state,
            _ => return Err(scope_error("expected a state directory")),
        };
        if state == root || !state.starts_with(&root) {
            return Err(scope_error("state directory is outside the workspace"));
        }
        let mut database = state.join(STATE_DB_NAME);
        if let Some(existing) = existing_path(&database)? {
            if !existing.starts_with(&state) || !existing.is_file() {
                return Err(scope_error("state database is outside the state directory"));
            }
            database = existing;
        }
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut sidecar = database.as_os_str().to_os_string();
            sidecar.push(suffix);
            if existing_path(Path::new(&sidecar))?.is_some_and(|path| !path.starts_with(&state)) {
                return Err(scope_error(
                    "state database sidecar is outside the state directory",
                ));
            }
        }
        Ok(Self {
            root,
            state,
            database,
            vault: Arc::new(RwLock::new(LoadedVaultConfig::unbound())),
        })
    }

    pub(crate) fn root_path(&self) -> &Path {
        &self.root
    }

    pub(crate) fn database_path(&self) -> &Path {
        &self.database
    }

    pub(crate) fn state_dir(&self) -> &Path {
        &self.state
    }

    pub(crate) fn config_path(&self) -> PathBuf {
        let preferred = self.root.join(STATE_DIR).join("config.json");
        if fs::symlink_metadata(&preferred).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            self.state_dir().join("config.json")
        } else {
            preferred
        }
    }

    pub(crate) fn relative_config_path(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .ok()
            .map(|relative| {
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .filter(|relative| !relative.is_empty())
            .unwrap_or_else(|| crate::platform::display_local_path(path))
    }

    pub(crate) fn read_config(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        let Some(resolved) = existing_path(path)? else {
            return Ok(None);
        };
        if !resolved.starts_with(self.config_parent(path)?) {
            return Err(scope_error("configuration is outside the state directory"));
        }
        fs::read(resolved).map(Some)
    }

    pub(crate) fn config_parent(&self, path: &Path) -> io::Result<PathBuf> {
        let parent = path.parent().unwrap().canonicalize()?;
        if !parent.starts_with(&self.root) || parent == self.root {
            return Err(scope_error(
                "configuration directory is outside the workspace",
            ));
        }
        Ok(parent)
    }

    pub(crate) fn existing_database_path(&self) -> io::Result<&Path> {
        if self.database.canonicalize()? != self.database {
            return Err(scope_error("state database path changed"));
        }
        Ok(&self.database)
    }

    pub(crate) fn directory_key(&self, relative: &Path) -> io::Result<String> {
        validate_relative(relative)?;
        let dir = workspace_root(&self.root.join(relative))?;
        if dir == self.root {
            return Err(scope_error("expected a workspace subfolder"));
        }
        self.key(&dir)
    }

    pub(crate) fn initialize_standard_layout(&self) -> io::Result<()> {
        for dir in [
            "wiki/decisions",
            "wiki/concepts",
            "wiki/syntheses",
            "wiki/entities",
            STANDARD_CAPTURE_DIR,
            "raw/clips",
        ] {
            self.ensure_directory(Path::new(dir))?;
        }
        let (_, schema) = self.markdown_target("SCHEMA.md")?;
        if schema.try_exists()? {
            return Ok(());
        }
        match replace_markdown(
            &schema,
            None,
            "# Wikra 知识库\n\n- `wiki/` 保存决策、概念、综述和实体。\n- `raw/` 保存随手记和收藏原文。\n- 知识页可用双链和脚注关联原文。\n".as_bytes(),
        ) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
            result => result,
        }
    }

    fn ensure_directory(&self, relative: &Path) -> io::Result<PathBuf> {
        let loaded = self.vault.read().unwrap();
        self.ensure_directory_filtered(relative, &loaded.config)
    }

    fn ensure_directory_filtered(
        &self,
        relative: &Path,
        config: &VaultConfig,
    ) -> io::Result<PathBuf> {
        if config.is_excluded(&relative_key(relative)?) {
            return Err(scope_error("directory is excluded"));
        }
        if self.root.canonicalize()? != self.root {
            return Err(scope_error("workspace path changed"));
        }
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(segment) = component else {
                continue;
            };
            let next = current.join(segment);
            if !next.try_exists()? {
                match fs::create_dir(&next) {
                    Ok(()) => (),
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error),
                }
            }
            current = workspace_root(&next)?;
            if config.is_excluded(&self.key(&current)?) {
                return Err(scope_error("directory is excluded"));
            }
        }
        Ok(current)
    }

    fn key(&self, resolved: &Path) -> io::Result<String> {
        let relative = in_workspace(&self.root, resolved)?;
        if resolved.starts_with(&self.state) {
            return Err(scope_error(
                "application state is outside the document scope",
            ));
        }
        relative_key(relative)
    }

    pub(crate) fn markdown_paths(&self) -> io::Result<(Vec<String>, usize)> {
        let (entries, skipped) = self.markdown_entries()?;
        Ok((
            entries
                .into_iter()
                .map(|entry| entry.relative_path)
                .collect(),
            skipped,
        ))
    }

    pub(crate) fn markdown_entries(&self) -> io::Result<(Vec<MarkdownEntry>, usize)> {
        self.markdown_entries_filtered(&self.vault.read().unwrap().config)
    }

    pub(crate) fn markdown_entries_filtered(
        &self,
        config: &VaultConfig,
    ) -> io::Result<(Vec<MarkdownEntry>, usize)> {
        self.markdown_entries_scoped(config, None)
    }

    pub(crate) fn markdown_entries_scoped(
        &self,
        config: &VaultConfig,
        roots: Option<&[String]>,
    ) -> io::Result<(Vec<MarkdownEntry>, usize)> {
        if self.root.canonicalize()? != self.root {
            return Err(scope_error("workspace path changed"));
        }
        let mut entries = Vec::new();
        let mut seen = HashSet::from([self.root.clone()]);
        let mut skipped = 0;
        self.collect_markdown(
            &self.root,
            &self.root,
            config,
            roots,
            &mut seen,
            &mut entries,
            &mut skipped,
        )?;
        Ok((entries, skipped))
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_markdown(
        &self,
        directory: &Path,
        logical_dir: &Path,
        config: &VaultConfig,
        roots: Option<&[String]>,
        seen: &mut HashSet<PathBuf>,
        entries: &mut Vec<MarkdownEntry>,
        skipped: &mut usize,
    ) -> io::Result<()> {
        for result in fs::read_dir(directory)? {
            let result = result.and_then(|entry| {
                let name = entry.file_name();
                let logical = logical_dir.join(&name);
                let logical_key = relative_key(logical.strip_prefix(&self.root).unwrap())?;
                if config.is_excluded(&logical_key)
                    || roots.is_some_and(|roots| {
                        !roots.iter().any(|root| {
                            crate::vault_config::in_dir(root, &logical_key)
                                || crate::vault_config::in_dir(&logical_key, root)
                        })
                    })
                {
                    return Ok(());
                }
                let path = entry.path();
                if path == self.state {
                    return Ok(());
                }
                let metadata = entry.metadata()?;
                let (path, metadata) = if metadata.file_attributes() & REPARSE_POINT != 0 {
                    let resolved = path.canonicalize()?;
                    if config.is_excluded(&self.key(&resolved)?) {
                        return Ok(());
                    }
                    let metadata = resolved.metadata()?;
                    (resolved, metadata)
                } else {
                    (path, metadata)
                };
                let key = self.key(&path)?;
                if config.is_excluded(&key) || !seen.insert(path.clone()) {
                    return Ok(());
                }
                if metadata.is_dir() {
                    self.collect_markdown(&path, &logical, config, roots, seen, entries, skipped)?;
                } else if metadata.is_file() && is_markdown(&path) {
                    entries.push(MarkdownEntry {
                        relative_path: key,
                        mtime_ns: metadata.last_write_time().min(i64::MAX as u64) as i64,
                        file_size: metadata.file_size().min(i64::MAX as u64) as i64,
                    });
                }
                Ok(())
            });
            if result.is_err() {
                *skipped += 1;
            }
        }
        Ok(())
    }

    pub(crate) fn read_markdown(&self, relative_path: &str) -> io::Result<Vec<u8>> {
        let loaded = self.vault.read().unwrap();
        self.read_markdown_with(relative_path, &loaded.config)
    }

    pub(crate) fn read_markdown_with(
        &self,
        relative_path: &str,
        config: &VaultConfig,
    ) -> io::Result<Vec<u8>> {
        fs::read(self.markdown_file_with(relative_path, config, visible)?.1)
    }

    pub(crate) fn read_local_image(
        &self,
        base_markdown: Option<&str>,
        image_ref: &str,
    ) -> io::Result<(&'static str, Vec<u8>)> {
        let trimmed = image_ref.trim();
        let raw_path = trimmed
            .split(['#', '?'])
            .next()
            .unwrap_or("")
            .trim()
            .replace('\\', "/");
        if raw_path.is_empty()
            || raw_path.starts_with("//")
            || raw_path.starts_with('/')
            || raw_path
                .split('/')
                .next()
                .is_some_and(|head| head.contains(':'))
        {
            return Err(scope_error("remote or absolute image paths are blocked"));
        }
        let rel = Path::new(&raw_path);
        for component in rel.components() {
            match component {
                Component::CurDir | Component::ParentDir => (),
                Component::Normal(name) if !is_state_directory_name(name) => {
                    validate_component(name)?;
                }
                _ => return Err(scope_error("image path is outside the document scope")),
            }
        }
        let loaded = self.vault.read().unwrap();
        let base_dir = match base_markdown {
            Some(base) if !base.trim().is_empty() => {
                let physical = base.split_once("#fmd-note:").map_or(base, |(path, _)| path);
                let mut parent = self.root.clone();
                validate_relative(Path::new(physical))?;
                if !self.path_allows(physical, &loaded.config, visible) {
                    return Err(scope_error("image base is outside the document scope"));
                }
                if let Some(dir) = Path::new(physical).parent() {
                    parent.push(dir);
                }
                parent
            }
            _ => self.root.clone(),
        };
        let mut logical = PathBuf::from(base_dir.strip_prefix(&self.root).unwrap());
        for component in rel.components() {
            match component {
                Component::ParentDir if !logical.pop() => {
                    return Err(scope_error("image path is outside the workspace"));
                }
                Component::Normal(name) => {
                    logical.push(name);
                    let key = relative_key(&logical)?;
                    if loaded.config.is_excluded(&key) {
                        return Err(scope_error("image path is excluded"));
                    }
                }
                _ => (),
            }
        }
        let resolved = base_dir.join(rel).canonicalize()?;
        self.require_path(&self.key(&resolved)?, &loaded.config, visible)?;
        let meta = resolved.metadata()?;
        if !meta.is_file() {
            return Err(scope_error("expected a regular image file"));
        }
        const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
        if meta.len() > MAX_IMAGE_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "image exceeds 10 MiB limit",
            ));
        }
        let mime = match resolved
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref()
        {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            Some("bmp") => "image/bmp",
            Some("svg") => "image/svg+xml",
            Some("ico") => "image/x-icon",
            _ => return Err(scope_error("unsupported image extension")),
        };
        Ok((mime, fs::read(resolved)?))
    }

    pub(crate) fn markdown_full_path(&self, relative_path: &str) -> io::Result<PathBuf> {
        self.markdown_file(relative_path).map(|(_, path)| path)
    }

    pub(crate) fn markdown_key(&self, relative_path: &str) -> io::Result<String> {
        self.markdown_file(relative_path).map(|(key, _)| key)
    }

    pub(crate) fn markdown_file(&self, relative_path: &str) -> io::Result<(String, PathBuf)> {
        let loaded = self.vault.read().unwrap();
        self.markdown_file_with(relative_path, &loaded.config, visible)
    }

    pub(crate) fn picked_markdown(
        &self,
        selected: &Path,
        allowed: impl Fn(Zone) -> bool,
    ) -> io::Result<(String, PathBuf)> {
        let root = Path::new(&crate::platform::display_local_path(&self.root)).to_path_buf();
        let relative = selected
            .strip_prefix(&self.root)
            .or_else(|_| selected.strip_prefix(root))
            .map_err(|_| scope_error("path is outside the workspace"))?;
        let loaded = self.vault.read().unwrap();
        self.markdown_file_with(&relative_key(relative)?, &loaded.config, allowed)
    }

    pub(crate) fn markdown_file_with(
        &self,
        relative_path: &str,
        config: &VaultConfig,
        allowed: impl Fn(Zone) -> bool,
    ) -> io::Result<(String, PathBuf)> {
        let requested = self.markdown_input(relative_path)?;
        self.require_path(
            &relative_key(requested.strip_prefix(&self.root).unwrap())?,
            config,
            &allowed,
        )?;
        let path = requested.canonicalize()?;
        let key = self.key(&path)?;
        self.require_path(&key, config, allowed)?;
        self.check_markdown(&path)?;
        Ok((key, path))
    }

    pub(crate) fn markdown_target(&self, relative_path: &str) -> io::Result<(String, PathBuf)> {
        let loaded = self.vault.read().unwrap();
        self.markdown_target_with(relative_path, &loaded.config, visible, false)
    }

    pub(crate) fn markdown_target_with(
        &self,
        relative_path: &str,
        config: &VaultConfig,
        allowed: impl Fn(Zone) -> bool,
        create_dirs: bool,
    ) -> io::Result<(String, PathBuf)> {
        let requested = self.markdown_input(relative_path)?;
        self.require_path(
            &relative_key(requested.strip_prefix(&self.root).unwrap())?,
            config,
            &allowed,
        )?;
        if let Some(path) = existing_path(&requested)? {
            let key = self.key(&path)?;
            self.require_path(&key, config, allowed)?;
            self.check_markdown(&path)?;
            return Ok((key, path));
        }
        let parent = Path::new(relative_path)
            .parent()
            .expect("Markdown path has a parent");
        let parent = if create_dirs {
            self.require_path(&self.location_key(relative_path)?, config, &allowed)?;
            self.ensure_directory_filtered(parent, config)?
        } else {
            workspace_root(&self.root.join(parent))?
        };
        let path = parent.join(requested.file_name().expect("Markdown path has a name"));
        let key = self.key(&path)?;
        self.require_path(&key, config, allowed)?;
        Ok((key, path))
    }

    fn check_markdown(&self, path: &Path) -> io::Result<()> {
        if !is_markdown(path) || !path.metadata()?.is_file() {
            return Err(scope_error("expected a regular Markdown file"));
        }
        Ok(())
    }

    fn require_path(
        &self,
        key: &str,
        config: &VaultConfig,
        allowed: impl Fn(Zone) -> bool,
    ) -> io::Result<()> {
        if !allowed(config.classify(key)) {
            return Err(scope_error("path is outside the allowed vault zone"));
        }
        Ok(())
    }

    pub(crate) fn path_allows(
        &self,
        key: &str,
        config: &VaultConfig,
        allowed: impl Fn(Zone) -> bool,
    ) -> bool {
        self.require_path(key, config, &allowed).is_ok()
            && self
                .location_key(key)
                .is_ok_and(|real| self.require_path(&real, config, allowed).is_ok())
    }

    // Resolve through the nearest existing parent so a new file is subject to the same rules.
    pub(crate) fn location_key(&self, key: &str) -> io::Result<String> {
        validate_relative(Path::new(key))?;
        let requested = self.root.join(key);
        for parent in requested.ancestors() {
            if let Some(resolved) = existing_path(parent)? {
                return self.key(&resolved.join(requested.strip_prefix(parent).unwrap()));
            }
        }
        Err(scope_error("path is outside the workspace"))
    }

    fn markdown_input(&self, relative_path: &str) -> io::Result<PathBuf> {
        let path = Path::new(relative_path);
        if !is_markdown(path) {
            return Err(scope_error("expected a Markdown file"));
        }
        validate_relative(path)?;
        Ok(self.root.join(
            path.components()
                .filter(|part| *part != Component::CurDir)
                .collect::<PathBuf>(),
        ))
    }
}

fn visible(zone: Zone) -> bool {
    zone != Zone::Exclude
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        && !path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("~$"))
}

pub(crate) fn workspace_root(root: &Path) -> io::Result<PathBuf> {
    if !root.is_absolute() {
        return Err(scope_error("workspace requires an absolute directory path"));
    }
    let path = root.canonicalize()?;
    if !path.metadata()?.is_dir() {
        return Err(scope_error("expected a directory"));
    }
    Ok(path)
}

pub(crate) fn capture_picker_path(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    validate_relative(relative)?;
    if relative.as_os_str().is_empty() || relative == Path::new(".") {
        return Ok(root.to_owned());
    }
    let capture = match workspace_root(&root.join(relative)) {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(root.to_owned()),
        Err(error) => return Err(error),
    };
    in_workspace(root, &capture)?;
    Ok(capture)
}

pub(crate) fn picked_capture_directory(
    checked_root: &Path,
    current: &str,
    selected: &Path,
) -> io::Result<String> {
    let selected = workspace_root(selected)?;
    let relative = in_workspace(checked_root, &selected)?;
    if relative.as_os_str().is_empty() {
        return Err(scope_error(
            "capture directory must be a subfolder inside the workspace",
        ));
    }
    if capture_picker_path(checked_root, Path::new(current)).is_ok_and(|path| path == selected) {
        return Ok(current.to_owned());
    }
    relative_key(relative)
}

fn in_workspace<'a>(root: &Path, path: &'a Path) -> io::Result<&'a Path> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| scope_error("path is outside the workspace"))?;
    validate_relative(relative)?;
    Ok(relative)
}

fn relative_key(path: &Path) -> io::Result<String> {
    let relative = path
        .to_str()
        .ok_or_else(|| scope_error("path is not Unicode"))?;
    Ok(relative.replace('\\', "/"))
}

pub(crate) fn normalize_workspace_subdir(relative: &Path) -> io::Result<String> {
    validate_relative(relative)?;
    let relative: PathBuf = relative
        .components()
        .filter(|component| *component != Component::CurDir)
        .collect();
    if relative.as_os_str().is_empty() {
        return Err(scope_error(
            "directory must be a subfolder inside the workspace",
        ));
    }
    relative_key(&relative)
}

fn validate_relative(path: &Path) -> io::Result<()> {
    for component in path.components() {
        match component {
            Component::CurDir => (),
            Component::Normal(name) if !is_state_directory_name(name) => validate_component(name)?,
            _ => return Err(scope_error("path is outside the document scope")),
        }
    }
    Ok(())
}

fn is_state_directory_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(STATE_DIR) || name.eq_ignore_ascii_case(LEGACY_STATE_DIR)
}

pub(crate) fn validate_component(name: &OsStr) -> io::Result<()> {
    let text = name
        .to_str()
        .ok_or_else(|| scope_error("path segment is not Unicode"))?;
    let stem = text
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if text.is_empty()
        || text.ends_with([' ', '.'])
        || reserved
        || text
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    {
        return Err(scope_error("path segment is invalid"));
    }
    Ok(())
}

fn existing_path(path: &Path) -> io::Result<Option<PathBuf>> {
    match path.canonicalize() {
        Ok(resolved) => Ok(Some(resolved)),
        Err(error) if error.kind() == ErrorKind::NotFound => match path.symlink_metadata() {
            Err(missing) if missing.kind() == ErrorKind::NotFound => Ok(None),
            _ => Err(error),
        },
        Err(error) => Err(error),
    }
}

fn scope_error(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, message)
}

pub(crate) fn atomic_write(path: &Path, body: &[u8]) -> io::Result<()> {
    replace_file(path, body, |temp| fs::rename(temp, path))
}

pub(crate) fn replace_markdown(
    path: &Path,
    expected: Option<&[u8]>,
    body: &[u8],
) -> io::Result<()> {
    replace_file(path, body, |temp| {
        if expected.is_none() {
            return crate::platform::rename_new_file(temp, path);
        }
        let matching = match fs::read(path) {
            Ok(current) => expected == Some(current.as_slice()),
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        if matching {
            fs::rename(temp, path)
        } else {
            Err(io::Error::new(
                ErrorKind::AlreadyExists,
                "Markdown changed on disk",
            ))
        }
    })
}

fn replace_file(
    path: &Path,
    body: &[u8],
    rename: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_file_name(format!(
        ".fmd-{}-{stamp}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(body)?;
        file.sync_all()?;
        drop(file);
        rename(&temp)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::TestDir;

    #[test]
    fn picker_only_returns_capture_paths_inside_the_workspace() {
        let dir = TestDir::new();
        let root = dir.0.join("workspace");
        let outside = dir.0.join("workspace-other");
        let capture = root.join("笔记").join("随手记");
        let state = root.join(STATE_DIR).join("nested");
        fs::create_dir_all(&capture).unwrap();
        fs::create_dir(&outside).unwrap();
        let checked_root = workspace_root(&root).unwrap();

        for relative in ["", ".", "missing/daily"] {
            assert_eq!(
                capture_picker_path(&checked_root, Path::new(relative)).unwrap(),
                checked_root
            );
        }
        assert!(!root.join("missing").exists());
        assert!(picked_capture_directory(&checked_root, "笔记", &root).is_err());
        assert_eq!(
            picked_capture_directory(&checked_root, "", &capture).unwrap(),
            "笔记/随手记"
        );
        assert_eq!(
            picked_capture_directory(&checked_root, ".\\笔记\\随手记", &capture).unwrap(),
            ".\\笔记\\随手记"
        );
        assert!(!root.join(STATE_DIR).exists());
        fs::create_dir_all(&state).unwrap();
        assert!(picked_capture_directory(&checked_root, "", &state).is_err());
        assert!(picked_capture_directory(&checked_root, "", &outside).is_err());
    }

    #[test]
    fn reads_relative_workspace_images_and_blocks_remote_or_escaping_paths() {
        let dir = TestDir::new();
        let root = dir.0.join("workspace");
        let outside = dir.0.join("outside.png");
        fs::create_dir_all(root.join("daily/assets")).unwrap();
        fs::create_dir_all(root.join(STATE_DIR)).unwrap();
        fs::write(root.join("daily/assets/shot.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(root.join(STATE_DIR).join("secret.png"), b"\x89PNG").unwrap();
        fs::write(&outside, b"\x89PNG").unwrap();

        let files = WorkspaceFiles::open(&root, STATE_DIR).unwrap();
        let (mime, bytes) = files
            .read_local_image(
                Some("daily/2026-11-25.md#fmd-note:abcd1234"),
                "./assets/shot.png",
            )
            .unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\n");

        for blocked in [
            "https://example.com/tracker.png",
            "http://localhost/x.png",
            "data:image/png;base64,AAAA",
            "../outside.png",
            "../../outside.png",
            "../.flash-marking-down/secret.png",
            ".flash-marking-down/secret.png",
            "assets/not-image.txt",
        ] {
            assert!(
                files
                    .read_local_image(Some("daily/2026-11-25.md"), blocked)
                    .is_err(),
                "expected `{blocked}` to be rejected"
            );
        }
    }
}
