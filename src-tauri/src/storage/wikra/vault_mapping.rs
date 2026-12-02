use std::collections::{BTreeMap, BTreeSet};

use crate::dto::wikra::*;
use crate::vault_config::{is_system_excluded, same_path, save_atomic};

use super::documents::{file_stem, parent_dir};
use super::*;

const STAGE: &str = "vault_config";

impl Storage {
    pub(crate) fn read_vault_config(&self) -> LoadedVaultConfig {
        LoadedVaultConfig::load(
            &self.workspace.files,
            Some(&self.connection),
            &self.capture_dir(),
        )
    }

    pub(crate) fn vault_policy_current(&self) -> bool {
        let active = self.loaded_vault();
        let files = &self.workspace.files;
        let source = files.read_config(&files.config_path());
        let (config, status, _) = crate::vault_config::load_parts(
            files,
            Some(&self.connection),
            &active.config.capture_dir,
            source.as_ref(),
        );
        !status.needs_repair() && active.status == status && active.config == config
    }

    pub(crate) fn get_vault_config(&self) -> Result<VaultConfigStateDto, StorageError> {
        self.vault_config_state(self.read_vault_config())
    }

    fn vault_config_state(
        &self,
        loaded: LoadedVaultConfig,
    ) -> Result<VaultConfigStateDto, StorageError> {
        let files = &self.workspace.files;
        let mut top_level_dirs = Vec::new();
        for entry in fs::read_dir(files.root_path())
            .map_err(|e| source_error(STAGE, e))?
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_system_excluded(&name) && files.directory_key(Path::new(&name)).is_ok() {
                top_level_dirs.push(name);
            }
        }
        top_level_dirs.sort();

        let mut registered = BTreeMap::<String, RegisteredRawDirDto>::new();
        for path in registered_raw_paths(&self.connection)? {
            let path = parent_dir(&path);
            registered
                .entry(path.to_lowercase())
                .or_insert_with(|| RegisteredRawDirDto {
                    path: path.into(),
                    count: 0,
                })
                .count += 1;
        }
        Ok(VaultConfigStateDto {
            config_status: loaded.status,
            config_path: files.relative_config_path(&loaded.path),
            revision: loaded.revision,
            config: VaultConfigDto(loaded.config),
            top_level_dirs,
            registered_raw_dirs: registered.into_values().collect(),
            diagnostics: loaded.diagnostics,
        })
    }

    pub(crate) fn save_vault_config(
        &mut self,
        revision: &str,
        config: VaultConfig,
    ) -> Result<VaultConfigStateDto, StorageError> {
        let saved = self.persist_vault_config(revision, config)?;
        self.vault_config_state(saved)
    }

    pub(crate) fn persist_vault_config(
        &mut self,
        revision: &str,
        config: VaultConfig,
    ) -> Result<LoadedVaultConfig, StorageError> {
        let files = &self.workspace.files;
        let capture = self.capture_dir();
        let db = |e| database_error(STAGE, None, e);
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        let disk = LoadedVaultConfig::load(files, Some(&tx), &capture);
        if disk.revision != revision {
            return Err(conflict(STAGE, "目录角色配置已变更，请刷新后再保存"));
        }
        let config = config
            .normalize()
            .map_err(|err| error("INVALID_INPUT", STAGE, None, false, err.to_string(), err))?;
        for (path, zone) in [
            (config.capture_dir.as_str(), Zone::Raw),
            (config.clips_dir.as_str(), Zone::Raw),
        ]
        .into_iter()
        .chain(
            config
                .type_dirs
                .iter()
                .map(|(_, dir)| dir)
                .chain(config.new_page_dir.as_deref())
                .chain(config.index_path.as_deref())
                .chain(config.log_path.as_deref())
                .map(|path| (path, Zone::Wiki)),
        ) {
            if !files.path_allows(path, &config, |actual| actual == zone) {
                return Err(error(
                    "INVALID_INPUT",
                    STAGE,
                    None,
                    false,
                    format!("这个路径指向所选文件夹范围之外：{path}"),
                    "",
                ));
            }
        }
        if let Some(path) = &config.schema_path
            && !files.path_allows(path, &config, |zone| {
                matches!(zone, Zone::Wiki | Zone::Human)
            })
        {
            return Err(invalid(STAGE, "整理规则文件指向可读取的文件夹范围之外"));
        }
        let mut conflicts = BTreeSet::new();
        for path in registered_raw_paths(&tx)? {
            if config.classify(&path) == Zone::Wiki
                || files.location_key(&path).is_ok_and(|real| {
                    config.classify(&path) != Zone::Exclude && config.classify(&real) == Zone::Wiki
                })
            {
                let parent = parent_dir(&path);
                conflicts.insert(if parent.is_empty() {
                    "(库根)".to_owned()
                } else {
                    parent.to_owned()
                });
            }
        }
        if !conflicts.is_empty() {
            return Err(error(
                "RAW_ORIGIN_CONFLICT",
                STAGE,
                None,
                false,
                format!(
                    "这些文件夹中已有保存的原文，请保留为原文文件夹：{}",
                    conflicts.into_iter().collect::<Vec<_>>().join("、")
                ),
                "",
            ));
        }
        tx.execute(UPSERT_WORKSPACE_SETTING, ["vault_config_migrated", "1"])
            .map_err(db)?;
        super::super::search::forget_excluded(&tx, files, &config)?;
        tx.execute("DELETE FROM search_status", []).map_err(db)?;
        let write_error = |err| {
            error(
                "WRITE_FAILED",
                STAGE,
                None,
                true,
                "无法保存目录角色配置",
                err,
            )
        };
        files.config_parent(&disk.path).map_err(write_error)?;
        let saved = save_atomic(&disk.path, config).map_err(write_error)?;
        *self.workspace.vault.write().unwrap() = saved.clone();
        tx.commit().map_err(db)?;
        Ok(saved)
    }

    pub(crate) fn scan_vault_mapping(
        &self,
        draft_excludes: &[String],
        inspect_dirs: Option<&[String]>,
    ) -> Result<VaultMappingScanDto, StorageError> {
        let mut config = self.read_vault_config().config;
        let normalize =
            |path: &String| normalize_path(path).map_err(|_| invalid(STAGE, "目录路径无效"));
        for path in draft_excludes.iter().map(normalize) {
            let path = path?;
            if !config.exclude_dirs.iter().any(|old| same_path(old, &path)) {
                config.exclude_dirs.push(path);
            }
        }
        let inspect = inspect_dirs
            .map(|paths| paths.iter().map(normalize).collect::<Result<Vec<_>, _>>())
            .transpose()?;
        let mut scan = MappingScan {
            config: &config,
            files: &self.workspace.files,
            inspect: inspect.as_deref(),
            dirs: BTreeMap::new(),
            documents: Vec::new(),
        };
        let (root_md_count, _) = scan.walk("", &mut HashSet::new())?;
        let mut stems: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut schema_candidates = Vec::new();
        for path in &scan.documents {
            let stem = file_stem(path).to_lowercase();
            if stem == "schema" {
                schema_candidates.push(path.clone());
            }
            stems.entry(stem).or_default().push(path.clone());
        }
        for samples in stems.into_values().filter(|paths| paths.len() > 1) {
            let parents: BTreeSet<_> = samples
                .iter()
                .map(|path| parent_dir(path))
                .filter(|path| !path.is_empty())
                .collect();
            for parent in parents {
                scan.risk(
                    parent,
                    "duplicate_stem",
                    "存在同名文档",
                    "双链可能指向多个同名文档",
                    samples.clone(),
                );
            }
        }
        for path in schema_candidates.iter().filter(|path| path.contains('/')) {
            scan.risk(
                parent_dir(path),
                "nested_schema_found",
                "找到子目录规则文件",
                "可将此文件用作整理规则",
                vec![path.clone()],
            );
        }
        schema_candidates.sort_by_key(|path| (path.matches('/').count(), path.to_lowercase()));
        let dirs: Vec<_> = scan.dirs.into_values().collect();
        let recommended = recommend(config, &dirs, &schema_candidates);
        Ok(VaultMappingScanDto {
            dirs,
            root_md_count,
            schema_candidates,
            recommended_config: VaultConfigDto(recommended),
        })
    }
}

pub(super) fn registered_raw_paths(conn: &Connection) -> Result<Vec<String>, StorageError> {
    let db = |e| database_error(STAGE, None, e);
    let mut query = conn.prepare(
        "SELECT relative_path FROM notes WHERE draft_id <> 'manual' UNION ALL SELECT raw_path FROM inbox_items",
    ).map_err(db)?;
    query
        .query_map([], |row| row.get(0))
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)
}

struct MappingScan<'a> {
    config: &'a VaultConfig,
    files: &'a WorkspaceFiles,
    inspect: Option<&'a [String]>,
    dirs: BTreeMap<String, VaultDirCandidateDto>,
    documents: Vec<String>,
}

impl MappingScan<'_> {
    fn walk(
        &mut self,
        dir: &str,
        ancestors: &mut HashSet<String>,
    ) -> Result<(usize, usize), StorageError> {
        let real = self
            .files
            .location_key(dir)
            .map_err(|e| source_error(STAGE, e))?;
        if self.config.is_excluded(&real) || !ancestors.insert(real.to_lowercase()) {
            return Ok((0, 0));
        }
        let mut markdown = 0;
        let mut other = 0;
        let mut subdirs = Vec::new();
        let entries =
            fs::read_dir(self.files.root_path().join(&real)).map_err(|e| source_error(STAGE, e))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if dir.is_empty() {
                name
            } else {
                format!("{dir}/{name}")
            };
            if is_system_excluded(&path) {
                continue;
            }
            if self.config.is_excluded(&path) {
                if entry
                    .file_type()
                    .is_ok_and(|ty| ty.is_dir() || ty.is_symlink())
                {
                    self.dirs.insert(
                        path.clone(),
                        candidate(&path, Zone::Exclude, "已排除，未扫描", None, true),
                    );
                }
                continue;
            }
            let Ok(real_path) = self.files.location_key(&path) else {
                continue;
            };
            if self.config.is_excluded(&real_path) {
                continue;
            }
            let Ok(metadata) = fs::metadata(self.files.root_path().join(&real_path)) else {
                continue;
            };
            if metadata.is_dir() {
                subdirs.push(path);
            } else if metadata.is_file() {
                if path.to_lowercase().ends_with(".md") {
                    markdown += 1;
                    self.documents.push(path);
                } else {
                    other += 1;
                }
            }
        }
        let direct_md = markdown;
        let mut knowledge_children = Vec::new();
        for path in subdirs {
            let inspected = self.inspect.is_none_or(|dirs| {
                dirs.iter()
                    .any(|dir| in_dir(&path, dir) || in_dir(dir, &path))
            });
            if !inspected {
                let (zone, _) = suggest(self.config, &path);
                self.dirs.insert(
                    path.clone(),
                    candidate(&path, zone, "尚未扫描", None, false),
                );
                continue;
            }
            if let Ok((md, non_md)) = self.walk(&path, ancestors) {
                markdown += md;
                other += non_md;
                if md > 0 {
                    knowledge_children.push(path);
                }
            }
        }
        ancestors.remove(&real.to_lowercase());
        if !dir.is_empty() {
            let (zone, reason) = suggest(self.config, dir);
            let mut row = candidate(dir, zone, reason, Some((markdown, other)), false);
            row.suggested_type_dir = (zone == Zone::Wiki).then(|| folder_kind(dir)).flatten();
            self.dirs.insert(dir.into(), row);
            if markdown > 0 && other > 0
                || zone == Zone::Human
                    && !knowledge_children.is_empty()
                    && (direct_md > 0
                        || folder_name(dir) == "projects" && knowledge_children.len() > 1)
            {
                self.risk(
                    dir,
                    "mixed_directory",
                    "目录混放",
                    "包含多类文件或目录，建议先确认角色",
                    knowledge_children.clone(),
                );
            }
            if zone == Zone::Wiki
                && folder_kind(dir).is_none()
                && knowledge_children
                    .iter()
                    .any(|path| !is_draft(path) && folder_kind(path).is_none())
            {
                self.dirs.get_mut(dir).unwrap().suggested_new_page_dir =
                    Some(format!("{dir}/_wikra"));
                self.risk(
                    dir,
                    "domain_bucket_subdirs",
                    "按领域分目录",
                    "建议为自动生成的知识页配置固定落点",
                    knowledge_children,
                );
            }
        }
        Ok((if dir.is_empty() { direct_md } else { markdown }, other))
    }

    fn risk(
        &mut self,
        path: &str,
        kind: &'static str,
        label: &'static str,
        detail: &str,
        mut samples: Vec<String>,
    ) {
        samples.sort_unstable();
        samples.truncate(6);
        for dir in [path, path.split('/').next().unwrap_or(path)] {
            if let Some(row) = self.dirs.get_mut(dir)
                && !row.risks.iter().any(|risk| risk.kind == kind)
            {
                row.risks.push(VaultLayoutRiskDto {
                    kind,
                    label,
                    detail: detail.into(),
                    samples: samples.clone(),
                });
            }
        }
    }
}

fn candidate(
    path: &str,
    zone: Zone,
    reason: &'static str,
    count: Option<(usize, usize)>,
    excluded: bool,
) -> VaultDirCandidateDto {
    let parent = parent_dir(path);
    VaultDirCandidateDto {
        path: path.into(),
        parent_path: (!parent.is_empty()).then(|| parent.into()),
        depth: path.matches('/').count() + 1,
        excluded_by_draft: excluded,
        md_count: count.map(|(md, _)| md),
        non_md_count: count.map(|(_, other)| other),
        suggested_zone: zone,
        reason,
        risks: vec![],
        suggested_type_dir: None,
        suggested_new_page_dir: None,
    }
}

fn folder_name(path: &str) -> String {
    path.rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '-')
        .to_lowercase()
}

fn folder_kind(path: &str) -> Option<&'static str> {
    match folder_name(path).as_str() {
        "concept" | "concepts" => Some("concept"),
        "entity" | "entities" => Some("entity"),
        "decision" | "decisions" => Some("decision"),
        "synthesis" | "syntheses" => Some("synthesis"),
        _ => None,
    }
}

fn is_draft(path: &str) -> bool {
    matches!(
        folder_name(path).as_str(),
        "draft" | "drafts" | "scratch" | "wip"
    )
}

fn suggest(config: &VaultConfig, path: &str) -> (Zone, &'static str) {
    let zone = config.classify(path);
    if zone != Zone::Human {
        return (zone, "沿用当前分区");
    }
    if config.human_dirs.iter().any(|dir| same_path(dir, path)) {
        return (Zone::Human, "沿用当前分区");
    }
    match folder_name(path).as_str() {
        "raw" | "inbox" | "work-weekly" | "clippings" => (Zone::Raw, "目录名称指向原始材料"),
        "wiki" | "knowledge" => (Zone::Wiki, "目录名称指向知识页"),
        "draft" | "drafts" | "scratch" | "wip" => (Zone::Human, "保留人工草稿"),
        "output" => (Zone::Exclude, "目录名称指向生成产物"),
        _ if folder_kind(path).is_some() => (Zone::Wiki, "目录名称对应知识页类型"),
        _ => (Zone::Human, "保留为人工维护目录"),
    }
}

fn recommend(
    mut config: VaultConfig,
    dirs: &[VaultDirCandidateDto],
    schemas: &[String],
) -> VaultConfig {
    for row in dirs.iter().filter(|row| row.md_count.is_some()) {
        let zone = config.classify(&row.path);
        if row.suggested_zone == Zone::Human && zone == Zone::Wiki && is_draft(&row.path) {
            config.human_dirs.push(row.path.clone());
        }
        if zone != Zone::Human {
            continue;
        }
        let destination = match row.suggested_zone {
            Zone::Wiki => &mut config.wiki_roots,
            Zone::Raw => &mut config.raw_dirs,
            Zone::Human => continue,
            Zone::Exclude => &mut config.exclude_dirs,
        };
        destination.push(row.path.clone());
    }
    for row in dirs {
        if config.classify(&row.path) != Zone::Wiki {
            continue;
        }
        let slot = match row.suggested_type_dir {
            Some("concept") => Some(&mut config.type_dirs.concept),
            Some("entity") => Some(&mut config.type_dirs.entity),
            Some("decision") => Some(&mut config.type_dirs.decision),
            Some("synthesis") => Some(&mut config.type_dirs.synthesis),
            _ => None,
        };
        if let Some(slot) = slot {
            slot.get_or_insert_with(|| row.path.clone());
        }
        if config.new_page_dir.is_none() {
            config.new_page_dir = row.suggested_new_page_dir.clone();
        }
    }
    if !schemas.is_empty()
        && config
            .schema_path
            .as_ref()
            .is_none_or(|path| !schemas.iter().any(|candidate| same_path(path, candidate)))
    {
        config.schema_path = schemas
            .iter()
            .find(|path| matches!(config.classify(path), Zone::Human | Zone::Wiki))
            .cloned();
    }
    config
}
