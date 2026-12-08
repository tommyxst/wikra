use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::workspace::{
    DEFAULT_CAPTURE_DIR, DEFAULT_RAW_DIR, STANDARD_CAPTURE_DIR, WorkspaceFiles, atomic_write,
    validate_component,
};

pub(crate) const SKILL_PATH: &str = "SKILL.md";
const SYSTEM_EXCLUDES: [&str; 5] = [
    ".wikra",
    ".flash-marking-down",
    ".git",
    ".obsidian",
    ".trash",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Zone {
    Exclude,
    Raw,
    Wiki,
    Human,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigStatus {
    Configured,
    StandardDefault,
    Sidecar,
    Corrupt,
    MigratedMissing,
}

impl ConfigStatus {
    pub(crate) fn needs_repair(self) -> bool {
        matches!(self, Self::Corrupt | Self::MigratedMissing)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VaultTypeDirs {
    pub concept: Option<String>,
    pub entity: Option<String>,
    pub decision: Option<String>,
    pub synthesis: Option<String>,
}

impl VaultTypeDirs {
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("concept", self.concept.as_deref()),
            ("entity", self.entity.as_deref()),
            ("decision", self.decision.as_deref()),
            ("synthesis", self.synthesis.as_deref()),
        ]
        .into_iter()
        .filter_map(|(kind, dir)| dir.map(|dir| (kind, dir)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VaultConfig {
    pub version: u32,
    #[serde(default)]
    pub wiki_roots: Vec<String>,
    #[serde(default)]
    pub raw_dirs: Vec<String>,
    #[serde(default)]
    pub human_dirs: Vec<String>,
    #[serde(default)]
    pub exclude_dirs: Vec<String>,
    #[serde(default = "default_capture")]
    pub capture_dir: String,
    #[serde(default)]
    pub clips_dir: String,
    #[serde(default)]
    pub new_page_dir: Option<String>,
    #[serde(default)]
    pub type_dirs: VaultTypeDirs,
    #[serde(default)]
    pub schema_path: Option<String>,
    #[serde(default)]
    pub index_path: Option<String>,
    #[serde(default)]
    pub log_path: Option<String>,
    #[serde(default)]
    pub mcp_raw_allow: Vec<String>,
    #[serde(skip)]
    pub(crate) legacy_schema: bool,
    #[serde(skip)]
    pub(crate) standard_default: bool,
}

fn default_capture() -> String {
    STANDARD_CAPTURE_DIR.into()
}

impl VaultConfig {
    pub(crate) fn unbound(capture_dir: String) -> Self {
        let clips_dir = format!("{capture_dir}/clips");
        Self {
            version: 1,
            wiki_roots: vec![],
            raw_dirs: vec![],
            human_dirs: vec![],
            exclude_dirs: SYSTEM_EXCLUDES[2..].iter().map(|s| (*s).into()).collect(),
            capture_dir,
            clips_dir,
            new_page_dir: None,
            type_dirs: VaultTypeDirs::default(),
            schema_path: None,
            index_path: None,
            log_path: None,
            mcp_raw_allow: vec![],
            legacy_schema: false,
            standard_default: false,
        }
    }

    pub(crate) fn standard() -> Self {
        Self {
            wiki_roots: vec!["wiki".into()],
            raw_dirs: vec![DEFAULT_RAW_DIR.into()],
            clips_dir: "raw/clips".into(),
            type_dirs: VaultTypeDirs {
                concept: Some("wiki/concepts".into()),
                entity: Some("wiki/entities".into()),
                decision: Some("wiki/decisions".into()),
                synthesis: Some("wiki/syntheses".into()),
            },
            schema_path: Some("SCHEMA.md".into()),
            index_path: Some("wiki/index.md".into()),
            log_path: Some("wiki/log.md".into()),
            ..Self::unbound(default_capture())
        }
    }

    pub(crate) fn effective_raw_dirs(&self) -> impl Iterator<Item = &str> {
        self.raw_dirs
            .iter()
            .map(String::as_str)
            .chain([self.capture_dir.as_str(), self.clips_dir.as_str()])
    }

    pub(crate) fn is_excluded(&self, path: &str) -> bool {
        is_system_excluded(path) || self.exclude_dirs.iter().any(|dir| in_dir(path, dir))
    }

    pub(crate) fn classify(&self, path: &str) -> Zone {
        if self.is_excluded(path) {
            return Zone::Exclude;
        }
        if self.effective_raw_dirs().any(|dir| in_dir(path, dir)) {
            return Zone::Raw;
        }
        let wiki = self.wiki_root(path).map_or(0, depth);
        let human = self
            .human_dirs
            .iter()
            .filter(|dir| in_dir(path, dir))
            .map(|dir| depth(dir))
            .max()
            .unwrap_or(0);
        if wiki > human {
            Zone::Wiki
        } else {
            Zone::Human
        }
    }

    pub(crate) fn wiki_root(&self, path: &str) -> Option<&str> {
        self.wiki_roots
            .iter()
            .map(String::as_str)
            .filter(|dir| in_dir(path, dir))
            .max_by_key(|dir| depth(dir))
    }

    pub(crate) fn is_schema_path(&self, path: &str) -> bool {
        let configured = self
            .schema_path
            .as_deref()
            .is_some_and(|meta| same_path(path, meta))
            || self.legacy_schema
                && ["SCHEMA.md", "wiki/SCHEMA.md"]
                    .iter()
                    .any(|meta| same_path(path, meta));
        configured && matches!(self.classify(path), Zone::Wiki | Zone::Human)
    }

    pub(crate) fn is_meta_path(&self, path: &str) -> bool {
        same_path(path, SKILL_PATH)
            || self.legacy_schema
                && ["SCHEMA.md", "wiki/SCHEMA.md"]
                    .iter()
                    .any(|p| same_path(path, p))
            || [&self.schema_path, &self.index_path, &self.log_path]
                .into_iter()
                .flatten()
                .any(|meta| same_path(path, meta))
    }

    pub(crate) fn resolve_new_page_dir(&self, kind: &str) -> Option<&str> {
        self.type_dirs
            .iter()
            .find_map(|(name, dir)| (name == kind).then_some(dir))
            .or(self.new_page_dir.as_deref())
            .or_else(|| {
                self.standard_default.then_some(match kind {
                    "concept" => "wiki/concepts",
                    "entity" => "wiki/entities",
                    "decision" => "wiki/decisions",
                    "synthesis" => "wiki/syntheses",
                    _ => return None,
                })
            })
            .or_else(|| {
                self.wiki_roots
                    .iter()
                    .map(String::as_str)
                    .find(|dir| self.classify(dir) == Zone::Wiki)
            })
    }

    pub(crate) fn is_decision_path(&self, path: &str) -> bool {
        self.type_dirs
            .decision
            .as_deref()
            .is_some_and(|dir| in_dir(path, dir))
            || self.standard_default && in_dir(path, "wiki/decisions")
    }

    pub(crate) fn allows_raw(&self, path: &str) -> bool {
        self.classify(path) == Zone::Raw && self.mcp_raw_allow.iter().any(|dir| in_dir(path, dir))
    }

    pub(crate) fn normalize(self) -> io::Result<Self> {
        self.normalize_roles(true)
    }

    fn normalize_roles(mut self, saving: bool) -> io::Result<Self> {
        if self.version != 1 {
            return Err(invalid("配置版本必须为 1"));
        }
        let mut roles = BTreeMap::new();
        for (paths, zone) in [
            (&mut self.wiki_roots, Zone::Wiki),
            (&mut self.raw_dirs, Zone::Raw),
            (&mut self.human_dirs, Zone::Human),
            (&mut self.exclude_dirs, Zone::Exclude),
        ] {
            normalize_list(paths)?;
            for path in paths {
                if roles
                    .insert(path.to_lowercase(), zone)
                    .is_some_and(|previous| {
                        previous != zone
                            && (saving || (previous, zone) != (Zone::Wiki, Zone::Human))
                    })
                {
                    return Err(invalid(format!("目录角色冲突：{path}")));
                }
            }
        }
        self.capture_dir = normalize_path(&self.capture_dir)?;
        self.clips_dir = if self.clips_dir.trim().is_empty() {
            format!(
                "{}/clips",
                self.raw_dirs.first().unwrap_or(&self.capture_dir)
            )
        } else {
            normalize_path(&self.clips_dir)?
        };
        for path in [&self.capture_dir, &self.clips_dir] {
            if roles
                .get(&path.to_lowercase())
                .is_some_and(|&zone| zone != Zone::Raw)
                || self.classify(path) != Zone::Raw
            {
                return Err(invalid(format!("这处原文文件夹与其他用途冲突：{path}")));
            }
        }
        for dir in [
            &mut self.new_page_dir,
            &mut self.type_dirs.concept,
            &mut self.type_dirs.entity,
            &mut self.type_dirs.decision,
            &mut self.type_dirs.synthesis,
            &mut self.schema_path,
            &mut self.index_path,
            &mut self.log_path,
        ]
        .into_iter()
        .flatten()
        {
            *dir = normalize_path(dir)?;
        }
        for dir in self
            .type_dirs
            .iter()
            .map(|(_, dir)| dir)
            .chain(self.new_page_dir.as_deref())
        {
            if self.classify(dir) != Zone::Wiki {
                return Err(invalid(format!(
                    "新页面的存放位置应位于知识页文件夹内：{dir}"
                )));
            }
        }
        let mut meta = vec![SKILL_PATH];
        for (path, is_schema) in [
            (&self.schema_path, true),
            (&self.index_path, false),
            (&self.log_path, false),
        ] {
            if let Some(path) = path {
                let valid_zone = match self.classify(path) {
                    Zone::Wiki => true,
                    Zone::Human => is_schema,
                    Zone::Raw | Zone::Exclude => false,
                };
                if !valid_zone
                    || !path.to_lowercase().ends_with(".md")
                    || meta.iter().any(|previous| same_path(path, previous))
                {
                    return Err(invalid(format!(
                        "总目录或整理日志的存放位置重叠，或不在知识页文件夹内：{path}"
                    )));
                }
                meta.push(path);
            }
        }
        normalize_list(&mut self.mcp_raw_allow)?;
        let raw_allow = self
            .mcp_raw_allow
            .iter()
            .filter(|dir| self.classify(dir) == Zone::Raw);
        self.mcp_raw_allow = raw_allow.cloned().collect();
        self.standard_default = false;
        self.legacy_schema = false;
        Ok(self)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LoadedVaultConfig {
    pub config: VaultConfig,
    pub status: ConfigStatus,
    pub path: PathBuf,
    pub revision: String,
    pub diagnostics: Vec<String>,
}

impl LoadedVaultConfig {
    pub(crate) fn unbound() -> Self {
        Self {
            config: VaultConfig::unbound(DEFAULT_CAPTURE_DIR.into()),
            status: ConfigStatus::Sidecar,
            path: PathBuf::new(),
            revision: "none".into(),
            diagnostics: vec![],
        }
    }

    pub(crate) fn load(files: &WorkspaceFiles, conn: Option<&Connection>, capture: &str) -> Self {
        let path = files.config_path();
        let source = files.read_config(&path);
        let (config, status, diagnostics) = load_parts(files, conn, capture, source.as_ref());
        let revision = match source {
            Ok(Some(bytes)) => crate::storage::revision_hash(&bytes),
            Ok(None) => "none".into(),
            Err(_) => "unreadable".into(),
        };
        Self {
            config,
            status,
            path,
            revision,
            diagnostics,
        }
    }
}

pub(crate) fn load_parts(
    files: &WorkspaceFiles,
    conn: Option<&Connection>,
    capture: &str,
    source: Result<&Option<Vec<u8>>, &io::Error>,
) -> (VaultConfig, ConfigStatus, Vec<String>) {
    let mut diagnostics = Vec::new();
    let migrated = setting(conn, "vault_config_migrated").as_deref() == Some("1");
    let status = match source {
        Ok(Some(bytes)) => {
            match parse_config(bytes, &mut diagnostics) {
                Ok(config) => return (config, ConfigStatus::Configured, diagnostics),
                Err(err) => diagnostics.insert(0, format!("目录配置无效：{err}")),
            }
            ConfigStatus::Corrupt
        }
        Err(err) => {
            diagnostics.push(format!("无法读取目录配置：{err}"));
            ConfigStatus::Corrupt
        }
        Ok(None) if migrated => {
            diagnostics.push("目录配置文件已缺失，请重新保存目录角色。".into());
            ConfigStatus::MigratedMissing
        }
        Ok(None) if files.directory_key(Path::new("wiki")).is_ok() => ConfigStatus::StandardDefault,
        Ok(None) => ConfigStatus::Sidecar,
    };
    let get_dir = |key: &str| {
        setting(conn, key)
            .and_then(|dir| normalize_path(&dir).ok())
            .filter(|dir| !is_system_excluded(dir))
    };
    let capture = get_dir("capture_dir").unwrap_or_else(|| capture.into());
    let mut config = if status == ConfigStatus::StandardDefault {
        let mut config = VaultConfig::standard();
        config.standard_default = true;
        config.capture_dir = capture;
        let raw = get_dir("raw_dir").unwrap_or_else(|| DEFAULT_RAW_DIR.into());
        config.clips_dir = format!("{raw}/clips");
        config.raw_dirs = vec![raw];
        if config.classify("wiki") != Zone::Wiki {
            config.wiki_roots.clear();
        }
        config
    } else {
        let mut config = VaultConfig::unbound(capture);
        if !status.needs_repair() {
            if let Some(raw) = get_dir("raw_dir") {
                config.clips_dir = format!("{raw}/clips");
                config.raw_dirs = vec![raw];
            } else {
                config.clips_dir = "raw/clips".into();
            }
        }
        config
    };
    if !status.needs_repair() {
        config.legacy_schema = true;
    }
    if status == ConfigStatus::StandardDefault {
        config.mcp_raw_allow = setting(conn, "mcp_raw_allow")
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .unwrap_or_default()
            .iter()
            .filter_map(|path| normalize_path(path).ok())
            .filter(|path| config.classify(path) == Zone::Raw)
            .collect();
    }
    (config, status, diagnostics)
}

pub(crate) fn save_atomic(path: &Path, config: VaultConfig) -> io::Result<LoadedVaultConfig> {
    let mut bytes = serde_json::to_vec_pretty(&config)?;
    bytes.push(b'\n');
    atomic_write(path, &bytes)?;
    Ok(LoadedVaultConfig {
        config,
        status: ConfigStatus::Configured,
        path: path.to_owned(),
        revision: crate::storage::revision_hash(&bytes),
        diagnostics: vec![],
    })
}

fn parse_config(bytes: &[u8], diagnostics: &mut Vec<String>) -> io::Result<VaultConfig> {
    #[derive(Deserialize)]
    struct Disk {
        #[serde(flatten)]
        config: VaultConfig,
        #[serde(flatten)]
        unknown: BTreeMap<String, serde::de::IgnoredAny>,
    }
    let Disk { config, unknown } = serde_json::from_slice(bytes)?;
    diagnostics.extend(unknown.keys().map(|key| format!("忽略未知配置项：{key}")));
    config.normalize_roles(false)
}

pub(crate) fn normalize_path(path: &str) -> io::Result<String> {
    let path = path.trim().replace('\\', "/");
    if path.starts_with('/') {
        return Err(invalid("请使用工作区内的相对路径"));
    }
    let mut segments = Vec::new();
    for segment in path.split('/').filter(|part| !matches!(*part, "" | ".")) {
        validate_component(segment.as_ref())
            .map_err(|_| invalid(format!("路径段无效：{segment}")))?;
        if [".wikra", ".flash-marking-down"]
            .iter()
            .any(|dir| segment.eq_ignore_ascii_case(dir))
        {
            return Err(invalid(format!(
                "不能使用 Wikra 的内部数据文件夹：{segment}"
            )));
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        return Err(invalid("请填写工作区内的相对路径"));
    }
    Ok(segments.join("/"))
}

fn normalize_list(paths: &mut Vec<String>) -> io::Result<()> {
    let mut seen = std::collections::HashSet::new();
    for path in paths.iter_mut() {
        *path = normalize_path(path)?;
    }
    paths.retain(|path| seen.insert(path.to_lowercase()));
    Ok(())
}

pub(crate) fn is_system_excluded(path: &str) -> bool {
    path.split(['/', '\\']).any(|segment| {
        SYSTEM_EXCLUDES
            .iter()
            .any(|name| segment.eq_ignore_ascii_case(name))
    })
}

pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let mut b = segments(b);
    segments(a).all(|part| b.next().is_some_and(|other| same_segment(part, other)))
        && b.next().is_none()
}

pub(crate) fn in_dir(path: &str, dir: &str) -> bool {
    let mut path = segments(path);
    let mut dir = segments(dir).peekable();
    dir.peek().is_some()
        && dir.all(|expected| path.next().is_some_and(|part| same_segment(part, expected)))
}

fn depth(path: &str) -> usize {
    segments(path).count()
}

fn same_segment(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
        || !(a.is_ascii() && b.is_ascii()) && a.to_lowercase() == b.to_lowercase()
}

fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "."))
}

fn setting(conn: Option<&Connection>, key: &str) -> Option<String> {
    conn?
        .query_row(
            "SELECT value FROM workspace_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, message.into())
}
