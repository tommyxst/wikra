use serde_json::json;

use crate::dto::AppError;
use crate::dto::wikra::*;

use super::inbox::InboxCompilation;
use super::markdown::Markdown;
use super::*;

pub(crate) mod apply;
mod buffer;
pub(super) mod edit_ops;
mod recall;
pub(super) mod route;

pub(crate) use buffer::{BufferBatch, CaptureMode, schedule_capture};
pub(crate) use edit_ops::CompilationOutput;
pub(crate) use recall::{generate_teachback, local_teachback};

const STAGE: &str = "wikra_organize";

pub(crate) struct Source {
    pub(super) title: String,
    pub(super) path: String,
    pub(super) text: String,
}

pub(crate) struct ModelAccess {
    url: tauri::Url,
    pub(crate) alias: String,
    token: Option<String>,
}

impl ModelAccess {
    pub(crate) fn load(storage: &Storage) -> Result<Option<Self>, AppError> {
        let config = storage
            .model_config()
            .map_err(|_| AppError::invalid(STAGE, "无法读取模型配置，请在设置中重新保存"))?;
        let Some((endpoint, alias, _)) = config.filter(|config| config.2) else {
            return Ok(None);
        };
        let url = crate::model::chat_endpoint(&endpoint)
            .map_err(|message| AppError::invalid(STAGE, message))?;
        let token =
            crate::credential_commands::model_token(storage, crate::model::is_local_or_lan(&url))?;
        Ok(Some(Self { url, alias, token }))
    }

    fn generate<T: serde::de::DeserializeOwned>(
        &self,
        prompt: &str,
        input: serde_json::Value,
    ) -> Result<T, AppError> {
        let output =
            crate::model::generate(&self.url, &self.alias, self.token.as_deref(), prompt, input)
                .map_err(|detail| {
                    let detail = detail.trim();
                    let message = if detail.is_empty() {
                        "模型未完成整理，请检查连接或模型设置后重试".to_owned()
                    } else {
                        format!("模型未完成整理：{detail}")
                    };
                    AppError::from_message("MODEL_FAILED", STAGE, true, message)
                })?;
        serde_json::from_value(output)
            .map_err(|_| AppError::invalid(STAGE, "模型返回格式不符合要求，请重试"))
    }
}

#[derive(Clone, Copy)]
enum Compilation<'a> {
    Inbox(&'a InboxCompilation),
    Buffer(&'a BufferBatch),
    Raw(&'a Source),
}

impl Storage {
    pub(crate) fn prepare_raw_reorganization(
        &self,
        relative_path: &str,
        allow_capture_fulltext: bool,
    ) -> Result<Source, StorageError> {
        let loaded = self.loaded_vault();
        let physical = physical_path(relative_path);
        let (key, file) = self
            .workspace
            .files
            .markdown_file_with(physical, &loaded.config, |zone| zone != Zone::Exclude)
            .map_err(|err| source_error(STAGE, err))?;
        let registered_capture = self.is_capture_path(&key);
        let capture = registered_capture || self.is_in_capture_dir(&key);
        if loaded.config.is_meta_path(&key)
            || !self.allows_model_source(&key)
            || !(loaded.config.classify(&key) == Zone::Raw || registered_capture)
        {
            return Err(invalid(STAGE, "请选择允许发送给模型的原文"));
        }
        if capture && !allow_capture_fulltext {
            return Err(invalid(
                STAGE,
                "随手记全文发送已关闭，可在设置中启用后重新整理",
            ));
        }
        let anchor = relative_path
            .split_once(NOTE_ANCHOR)
            .map(|(_, anchor)| anchor);
        let path = note_locator(&key, anchor);
        let body = String::from_utf8(
            read_source_file(&file, &path).map_err(|err| source_error(STAGE, err))?,
        )
        .map_err(|err| source_error(STAGE, io::Error::other(err)))?;
        let parsed = Markdown::parse(&body);
        let text = body[parsed.content_start..].trim().to_owned();
        if text.is_empty() {
            return Err(invalid(STAGE, "这篇原文还没有可整理的正文"));
        }
        let title = parsed
            .value("title")
            .or(parsed.title.as_deref())
            .unwrap_or_else(|| super::documents::file_stem(&key))
            .to_owned();
        Ok(Source { title, path, text })
    }
}

fn db(err: rusqlite::Error) -> StorageError {
    database_error(STAGE, None, err)
}

fn tidy(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

fn inline_text(text: &str, limit: usize) -> String {
    tidy(text, limit)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace("%%", "&#37;&#37;")
}

fn citation_reference(path: &str, title: &str) -> String {
    let target = citation_target(path);
    let label = inline_text(title, 120).replace(['[', ']'], "");
    format!("[{label}](<{target}>)")
}

fn citation_target(path: &str) -> String {
    let (path, anchor) = path
        .split_once(NOTE_ANCHOR)
        .map_or((path, None), |(path, anchor)| (path, Some(anchor)));
    let mut target = path
        .replace('%', "%25")
        .replace('#', "%23")
        .replace(' ', "%20")
        .replace('[', "%5B")
        .replace(']', "%5D");
    if let Some(anchor) = anchor {
        target.push_str(NOTE_ANCHOR);
        target.push_str(anchor);
    }
    target
}

fn render_synthesis(title: &str) -> String {
    format!(
        "---\ntype: synthesis\nwikra-managed: true\n---\n\n# {}\n",
        inline_text(title, 120)
    )
}

impl Storage {
    pub(crate) fn list_organize_overview(&self) -> Result<OrganizeOverviewDto, StorageError> {
        let changesets = apply::list_changesets(&self.connection)?;
        let dismissed = self.dismissed_suggestion_ids()?;
        let mut suggestions = Vec::new();
        for (page_path, title) in self.orphan_wiki_pages()? {
            let id = format!("orphan:{page_path}");
            if !dismissed.contains(&id) {
                suggestions.push(OrganizeSuggestionDto {
                    id,
                    kind: "orphan",
                    kind_label: "知识孤页",
                    title,
                    detail: "这页还没有双链或引文，可以补充相关页或原文。".to_owned(),
                    action_label: "查看知识页",
                    page_path,
                });
            }
        }
        let buffer_queue = self.buffer_queue()?;
        let buffer_seconds_left = self.buffer_seconds_left()?;
        let paused_error = if !buffer_queue.is_empty() && self.next_buffer_delay()?.is_none() {
            Some("上次后台整理因异常已暂停，可点击「重试整理」继续".to_owned())
        } else {
            None
        };
        Ok(OrganizeOverviewDto {
            conflicts: self.list_conflicts()?,
            changesets,
            suggestions,
            buffer_queue,
            buffer_seconds_left,
            buffer_organizing: false,
            buffer_error: paused_error,
        })
    }

    pub(crate) fn dismiss_suggestion(&self, id: &str) -> Result<(), StorageError> {
        if id.trim().is_empty() {
            return Err(invalid(STAGE, "未找到要忽略的项目"));
        }
        self.connection
            .execute(
                "INSERT OR IGNORE INTO dismissed_suggestions VALUES (?1)",
                [id],
            )
            .map_err(db)?;
        Ok(())
    }

    pub(super) fn dismissed_suggestion_ids(&self) -> Result<HashSet<String>, StorageError> {
        let mut statement = self
            .connection
            .prepare("SELECT id FROM dismissed_suggestions")
            .map_err(db)?;
        statement
            .query_map([], |row| row.get(0))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)
    }
}

fn set_compiled(
    conn: &Connection,
    id: &str,
    positions: &[i64],
    compiled: bool,
) -> Result<(), StorageError> {
    let mut statement = conn
        .prepare("UPDATE inbox_paragraphs SET compiled = ?3 WHERE item_id = ?1 AND position = ?2")
        .map_err(db)?;
    for position in positions {
        statement
            .execute(params![id, position, compiled])
            .map_err(db)?;
    }
    Ok(())
}
