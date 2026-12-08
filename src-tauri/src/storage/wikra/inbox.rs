use crate::dto::wikra::{InboxItemDetailDto, InboxItemSummaryDto, InboxParagraphDto};
use crate::platform::parse_http_url;

use super::documents::{Catalog, SearchQuery};
use super::markdown::{CodeFence, Markdown, heading};
use super::organize::Source;
use super::*;

mod web;

pub(super) const STAGE: &str = "wikra_inbox";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompileMode {
    Excerpt,
    Full,
    Archive,
}

impl CompileMode {
    pub(crate) fn parse(mode: &str) -> Result<Self, StorageError> {
        match mode {
            "excerpt" => Ok(Self::Excerpt),
            "full" => Ok(Self::Full),
            "archive" => Ok(Self::Archive),
            _ => Err(invalid(STAGE, "无效的收件箱整理方式")),
        }
    }
}

pub(crate) struct IngestedClip {
    title: String,
    domain: String,
    url: Option<String>,
    body: String,
    full: bool,
}

pub(crate) struct BrowserClipInput {
    pub request_id: String,
    pub url: String,
    pub title: String,
    pub markdown: String,
    pub author: Option<String>,
    pub published: Option<String>,
    pub tags: Vec<String>,
    pub note: Option<String>,
    pub scope: String,
}

pub(crate) struct BrowserClipReceipt {
    pub item: InboxItemDetailDto,
    pub duplicated: bool,
    pub stub_completed: bool,
    pub previous_clip_date: Option<String>,
}

fn is_valid_request_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn sanitize_single_line_unbounded(value: &str) -> String {
    value
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn yaml_quote(value: &str) -> String {
    serde_json::to_string(&sanitize_single_line_unbounded(value))
        .unwrap_or_else(|_| "\"\"".to_owned())
}

fn render_browser_clip_markdown(
    title: &str,
    url: &str,
    author: Option<&str>,
    published: Option<&str>,
    created_date: &str,
    tags: &[String],
    note: Option<&str>,
    markdown_body: &str,
) -> String {
    let clean_title = one_line(title);
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("title: {}\n", yaml_quote(&clean_title)));
    // Preserve full URL without 120-char truncation so source links and re-clip matching stay exact.
    out.push_str(&format!("source: {}\n", yaml_quote(url)));
    if let Some(author) = author.map(one_line).filter(|a| !a.is_empty()) {
        // Plain text author avoids creating orphan [[wikilinks]] in L1 lint.
        out.push_str(&format!("author: {}\n", yaml_quote(&author)));
    }
    if let Some(published) = published.map(one_line).filter(|p| !p.is_empty()) {
        out.push_str(&format!("published: {}\n", yaml_quote(&published)));
    }
    out.push_str(&format!("created: {created_date}\n"));
    let clean_tags: Vec<String> = tags
        .iter()
        .map(|t| one_line(t).trim_start_matches('#').trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    if clean_tags.is_empty() {
        out.push_str("tags:\n  - clippings\n");
    } else {
        out.push_str("tags:\n");
        let mut seen = HashSet::new();
        for tag in clean_tags {
            if seen.insert(tag.to_lowercase()) {
                out.push_str(&format!("  - {}\n", yaml_quote(&tag)));
            }
        }
    }
    out.push_str("---\n\n");
    out.push_str(&format!("# {}\n\n", clean_title));
    if let Some(note) = note.map(str::trim).filter(|n| !n.is_empty()) {
        for (idx, line) in note.lines().enumerate() {
            if idx == 0 {
                out.push_str(&format!("> 批注：{}\n", line.trim_end()));
            } else {
                out.push_str(&format!("> {}\n", line.trim_end()));
            }
        }
        out.push('\n');
    }
    let trimmed_body = markdown_body.trim();
    // Avoid duplicating top H1 if Defuddle/extractor included the exact same heading.
    let expected_h1 = format!("# {}", clean_title);
    let body_without_dup_h1 = trimmed_body
        .lines()
        .next()
        .filter(|first| first.trim() == expected_h1)
        .map(|first| trimmed_body[first.len()..].trim_start())
        .unwrap_or(trimmed_body);
    out.push_str(body_without_dup_h1);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn extract_clip_note(markdown: &str) -> Option<String> {
    let mut lines = Vec::new();
    let mut collecting = false;
    for line in markdown.lines() {
        if !collecting {
            if let Some(rest) = line.strip_prefix("> 批注：") {
                collecting = true;
                lines.push(rest.trim_end().to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("> ") {
            lines.push(rest.trim_end().to_owned());
        } else if line.trim() == ">" {
            lines.push(String::new());
        } else {
            break;
        }
    }
    let joined = lines.join("\n").trim().to_owned();
    (!joined.is_empty()).then_some(joined)
}

pub(crate) fn prepare_clip(
    input: String,
    title_hint: Option<String>,
) -> Result<IngestedClip, StorageError> {
    if input.trim().is_empty() {
        return Err(invalid(STAGE, "请输入网址或要收藏的正文"));
    }
    let title_hint = title_hint
        .as_deref()
        .map(one_line)
        .filter(|title| !title.is_empty());
    let trimmed = input.trim();
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.contains(char::is_whitespace)
    {
        let url = parse_http_url(trimmed)
            .ok_or_else(|| invalid(STAGE, "请输入有效的 HTTP 或 HTTPS 网址"))?;
        let domain = url.host_str().expect("validated HTTP host").to_owned();
        let article = web::fetch(&url);
        let full = article.is_some();
        let title = title_hint
            .or_else(|| {
                article.as_ref().and_then(|article| {
                    if article.title.is_empty() {
                        text_title(&article.body)
                    } else {
                        Some(one_line(&article.title))
                    }
                })
            })
            .unwrap_or_else(|| domain.clone());
        let body = article.map(|article| article.body).unwrap_or_else(|| {
            format!(
                "# {}\n\n原网页：<{}>\n\n正文未获取，可在收件箱粘贴补全。\n",
                title.replace(['<', '>'], ""),
                url,
            )
        });
        return Ok(IngestedClip {
            title,
            domain,
            url: Some(url.into()),
            body,
            full,
        });
    }
    let title = title_hint
        .or_else(|| text_title(&input))
        .unwrap_or_else(|| "收藏原文".to_owned());
    Ok(IngestedClip {
        title,
        domain: "本地文本".to_owned(),
        url: None,
        body: input,
        full: true,
    })
}

fn one_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}

fn text_title(body: &str) -> Option<String> {
    let parsed = Markdown::parse(body);
    parsed
        .value("title")
        .or(parsed.title.as_deref())
        .map(one_line)
        .or_else(|| {
            body[parsed.content_start..]
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(one_line)
        })
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    for ch in title.chars().take(42) {
        if ch.is_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "clip".into()
    } else {
        slug.into()
    }
}

struct Paragraph {
    heading: String,
    text: String,
}

fn paragraphs(body: &str) -> Vec<Paragraph> {
    let parsed = Markdown::parse(body);
    let mut result = Vec::new();
    let mut current_heading = parsed
        .value("title")
        .or(parsed.title.as_deref())
        .unwrap_or("")
        .to_owned();
    let mut block = Vec::new();
    let mut fence = CodeFence::default();
    let flush = |block: &mut Vec<&str>, heading: &str, result: &mut Vec<Paragraph>| {
        if !block.is_empty() {
            let text = block.join("\n");
            block.clear();
            if !text.trim().is_empty() {
                result.push(Paragraph {
                    heading: heading.to_owned(),
                    text,
                });
            }
        }
    };
    for line in body[parsed.content_start..].lines() {
        let in_code = fence.contains(line);
        if !in_code && let Some((_, title)) = heading(line) {
            flush(&mut block, &current_heading, &mut result);
            current_heading = title.to_owned();
        } else if !in_code && line.trim().is_empty() {
            flush(&mut block, &current_heading, &mut result);
        } else {
            block.push(line);
        }
    }
    flush(&mut block, &current_heading, &mut result);
    if result.is_empty() && !body.trim().is_empty() {
        result.push(Paragraph {
            heading: current_heading,
            text: body.trim().to_owned(),
        });
    }
    result
}

fn word_count(body: &str) -> usize {
    let mut in_word = false;
    let mut words = 0;
    for ch in body.chars() {
        let cjk = matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}' | '\u{20000}'..='\u{323af}');
        if cjk || ch.is_alphanumeric() && !in_word {
            words += 1;
        }
        in_word = ch.is_alphanumeric() && !cjk;
    }
    words
}

const ITEM_SUMMARY: &str =
    "SELECT i.id, i.title, i.domain, i.source_type, i.url, i.raw_path, i.saved_at,
            i.fetch_status, i.state, i.word_count,
            (SELECT count(*) FROM inbox_paragraphs p WHERE p.item_id = i.id AND p.highlighted = 1)
     FROM inbox_items i";

fn db(err: rusqlite::Error) -> StorageError {
    database_error(STAGE, None, err)
}

fn map_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<InboxItemSummaryDto> {
    let words: u32 = row.get(9)?;
    let fetch_status: String = row.get(7)?;
    Ok(InboxItemSummaryDto {
        id: row.get(0)?,
        title: row.get(1)?,
        domain: row.get(2)?,
        source_type: row.get(3)?,
        url: row.get(4)?,
        raw_path: row.get(5)?,
        saved_at: row.get(6)?,
        read_time: if fetch_status == "stub" {
            "待贴正文".to_owned()
        } else {
            format!("{} 分钟", words.div_ceil(300).max(1))
        },
        fetch_status,
        state: row.get(8)?,
        word_count: words,
        highlight_count: row.get(10)?,
    })
}

fn item_summary(db_conn: &Connection, id: &str) -> Result<InboxItemSummaryDto, StorageError> {
    db_conn
        .query_row(
            &format!("{ITEM_SUMMARY} WHERE i.id = ?1"),
            [id],
            map_summary,
        )
        .optional()
        .map_err(db)?
        .ok_or_else(|| invalid(STAGE, "找不到这份收件箱原文"))
}

struct SavedParagraph {
    position: i64,
    heading: String,
    text: String,
    highlighted: bool,
    compiled: bool,
}

fn item_paragraphs(db_conn: &Connection, id: &str) -> Result<Vec<SavedParagraph>, StorageError> {
    let mut statement = db_conn.prepare(
        "SELECT position, heading, text, highlighted, compiled FROM inbox_paragraphs WHERE item_id = ?1 ORDER BY position",
    ).map_err(db)?;
    statement
        .query_map([id], |row| {
            Ok(SavedParagraph {
                position: row.get(0)?,
                heading: row.get(1)?,
                text: row.get(2)?,
                highlighted: row.get(3)?,
                compiled: row.get(4)?,
            })
        })
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)
}

fn paragraph_id(id: &str, position: i64) -> String {
    format!("{id}:{position}")
}

fn insert_paragraphs(
    conn: &Connection,
    id: &str,
    paragraphs: &[Paragraph],
) -> Result<(), StorageError> {
    let mut statement = conn.prepare("INSERT INTO inbox_paragraphs(item_id, position, heading, text) VALUES (?1, ?2, ?3, ?4)")
        .map_err(db)?;
    for (position, paragraph) in paragraphs.iter().enumerate() {
        statement
            .execute(params![
                id,
                position as i64,
                paragraph.heading,
                paragraph.text
            ])
            .map_err(db)?;
    }
    Ok(())
}

pub(super) fn sync_edited_inbox_item(
    tx: &Connection,
    path: &str,
    body: &str,
) -> Result<(), StorageError> {
    let existing: Option<(String, String, String)> = tx
        .query_row(
            "SELECT id, title, fetch_status FROM inbox_items WHERE raw_path = ?1",
            [path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(db)?;
    let Some((id, current_title, fetch_status)) = existing else {
        return Ok(());
    };
    let old_paras = item_paragraphs(tx, &id)?;
    let mut flags_by_text: HashMap<String, std::collections::VecDeque<(i64, bool, bool)>> =
        HashMap::new();
    for para in old_paras {
        let key = para.text.split_whitespace().collect::<Vec<_>>().join(" ");
        flags_by_text.entry(key).or_default().push_back((
            para.position,
            para.highlighted,
            para.compiled,
        ));
    }
    let parts = paragraphs(body);
    let words = parts
        .iter()
        .map(|p| word_count(&p.text) as i64)
        .sum::<i64>();
    let parsed_doc = Markdown::parse(body);
    let next_title = parsed_doc
        .value("title")
        .map(one_line)
        .filter(|t| !t.is_empty())
        .or_else(|| text_title(body))
        .unwrap_or(current_title);
    let next_url = ["source_url", "source-url", "sourceurl", "url", "source"]
        .into_iter()
        .filter_map(|key| parsed_doc.value(key))
        .find_map(parse_http_url)
        .map(|u| u.to_string());
    tx.execute(
        "UPDATE inbox_items
         SET title = ?2, raw_hash = ?3, word_count = ?4, url = COALESCE(?5, url)
         WHERE id = ?1",
        params![
            id,
            next_title,
            revision_hash(body.as_bytes()),
            words,
            next_url
        ],
    )
    .map_err(db)?;
    if fetch_status == "stub" {
        tx.execute(
            "INSERT OR REPLACE INTO workspace_settings(key, value) VALUES (?1, '1')",
            [format!("inbox_stub_edited:{id}")],
        )
        .map_err(db)?;
        return Ok(());
    }
    tx.execute("DELETE FROM inbox_paragraphs WHERE item_id = ?1", [&id])
        .map_err(db)?;
    let mut insert = tx
        .prepare(
            "INSERT INTO inbox_paragraphs(item_id, position, heading, text, highlighted, compiled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(db)?;
    let mut pos_map: HashMap<i64, i64> = HashMap::new();
    for (position, paragraph) in parts.iter().enumerate() {
        let key = paragraph
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let new_pos = position as i64;
        let (highlighted, compiled) = flags_by_text
            .get_mut(&key)
            .and_then(|queue| queue.pop_front())
            .map(|(old_pos, h, c)| {
                pos_map.insert(old_pos, new_pos);
                (h, c)
            })
            .unwrap_or((false, false));
        insert
            .execute(params![
                id,
                new_pos,
                paragraph.heading,
                paragraph.text,
                highlighted,
                compiled,
            ])
            .map_err(db)?;
    }
    drop(insert);
    // Keep active changesets' paragraph references aligned after paragraph insertions/deletions.
    let active_changesets: Vec<(String, String)> = {
        let mut stmt = tx
            .prepare(
                "SELECT id, paragraphs_json FROM wikra_changesets
                 WHERE inbox_id = ?1 AND status <> 'reverted'",
            )
            .map_err(db)?;
        stmt.query_map([&id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?
    };
    for (cs_id, raw_positions) in active_changesets {
        let Ok(old_positions) = serde_json::from_str::<Vec<i64>>(&raw_positions) else {
            continue;
        };
        if old_positions.is_empty() {
            continue;
        }
        let remapped: Vec<i64> = old_positions
            .into_iter()
            .filter_map(|old_pos| pos_map.get(&old_pos).copied())
            .collect();
        let next_json = serde_json::to_string(&remapped).unwrap_or_else(|_| "[]".to_owned());
        if next_json != raw_positions {
            tx.execute(
                "UPDATE wikra_changesets SET paragraphs_json = ?2 WHERE id = ?1",
                params![cs_id, next_json],
            )
            .map_err(db)?;
        }
    }
    Ok(())
}

pub(crate) struct InboxCompilation {
    pub(super) id: String,
    raw_path: String,
    expected_hash: String,
    state: String,
    mode: CompileMode,
    pub(super) positions: Vec<i64>,
    pub(crate) sources: Vec<Source>,
}

impl InboxCompilation {
    pub(super) fn verify(
        &self,
        conn: &Connection,
        files: &WorkspaceFiles,
        source_count: usize,
    ) -> Result<(), StorageError> {
        let summary = item_summary(conn, &self.id)?;
        let conflicted = || conflict(STAGE, "收件箱原文、存档状态或选段已有变化，请刷新后重试");
        if summary.fetch_status != "full" || summary.state == "archived" && self.state != "archived"
        {
            return Err(conflicted());
        }
        let bytes = files
            .read_markdown(&self.raw_path)
            .map_err(|err| source_error(STAGE, err))?;
        if revision_hash(&bytes) != self.expected_hash {
            return Err(conflicted());
        }
        let paragraphs = item_paragraphs(conn, &self.id)?;
        for position in &self.positions[..source_count] {
            if !paragraphs.iter().any(|p| {
                p.position == *position
                    && !p.compiled
                    && (self.mode == CompileMode::Full || p.highlighted)
            }) {
                return Err(conflicted());
            }
        }
        Ok(())
    }
}

impl Storage {
    pub(crate) fn list_inbox_items(&self) -> Result<Vec<InboxItemSummaryDto>, StorageError> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "{ITEM_SUMMARY} ORDER BY i.saved_at DESC, i.rowid DESC"
            ))
            .map_err(db)?;
        let items: Vec<InboxItemSummaryDto> = statement
            .query_map([], map_summary)
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        Ok(items
            .into_iter()
            .filter(|item| self.path_is_visible(&item.raw_path))
            .collect())
    }

    pub(crate) fn inbox_item(&self, id: &str) -> Result<InboxItemDetailDto, StorageError> {
        let summary = item_summary(&self.connection, id)?;
        if !self.path_is_visible(&summary.raw_path) {
            return Err(invalid(STAGE, "该原文已被排除"));
        }
        let paragraphs = item_paragraphs(&self.connection, id)?
            .into_iter()
            .map(|p| InboxParagraphDto {
                id: paragraph_id(id, p.position),
                heading: p.heading,
                text: p.text,
                highlighted: p.highlighted,
                compiled: p.compiled,
            })
            .collect::<Vec<_>>();
        let summary_points: Vec<String> = paragraphs
            .iter()
            .take(3)
            .map(|p| {
                p.text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(160)
                    .collect()
            })
            .collect();
        let mut pages = self
            .connection
            .prepare(
                "SELECT DISTINCT p.path FROM wikra_changeset_pages p
             JOIN wikra_changesets c ON c.id = p.changeset_id
             WHERE c.inbox_id = ?1 AND p.state <> 'reverted' ORDER BY p.path",
            )
            .map_err(db)?;
        let recorded_paths: Vec<String> = pages
            .query_map([id], |row| row.get(0))
            .map_err(db)?
            .collect::<Result<_, _>>()
            .map_err(db)?;
        let catalog = Catalog::load(self)?;
        let mut seen = HashSet::new();
        let mut related_page_paths: Vec<_> = recorded_paths
            .iter()
            .filter_map(|path| catalog.paths.get(&path.to_lowercase()).copied())
            .filter(|&index| catalog.docs[index].knowledge_page() && seen.insert(index))
            .take(5)
            .map(|index| catalog.docs[index].path.clone())
            .collect();
        if related_page_paths.len() < 5 {
            let query = SearchQuery::new(
                &std::iter::once(summary.title.as_str())
                    .chain(summary_points.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            let mut matches: Vec<_> = catalog
                .docs
                .iter()
                .enumerate()
                .filter(|(index, doc)| doc.knowledge_page() && !seen.contains(index))
                .filter_map(|(_, doc)| {
                    query
                        .rank_document(doc, &doc.body[doc.parsed.content_start..])
                        .map(|rank| (rank, &doc.path))
                })
                .collect();
            matches.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
            related_page_paths.extend(
                matches
                    .into_iter()
                    .take(5 - related_page_paths.len())
                    .map(|(_, path)| path.clone()),
            );
        }
        Ok(InboxItemDetailDto {
            summary,
            summary_points,
            related_page_paths,
            paragraphs,
            compile_summary: None,
        })
    }

    pub(crate) fn open_inbox_item(&self, id: &str) -> Result<InboxItemDetailDto, StorageError> {
        self.connection
            .execute(
                "UPDATE inbox_items SET state = 'reading' WHERE id = ?1 AND state = 'unread'",
                [id],
            )
            .map_err(db)?;
        self.inbox_item(id)
    }

    pub(crate) fn create_inbox_item(
        &mut self,
        clip: IngestedClip,
    ) -> Result<InboxItemDetailDto, StorageError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        let (id, time) = database_identity(&tx, STAGE)?;
        let loaded = self.workspace.loaded_vault();
        let clips_dir = &loaded.config.clips_dir;
        let month: String = tx
            .query_row("SELECT strftime('%Y/%m','now','localtime')", [], |row| {
                row.get(0)
            })
            .map_err(db)?;
        let relative_path = format!("{clips_dir}/{month}/{}-{}.md", slug(&clip.title), &id[..12]);
        let edit = MarkdownEdit::load_in(
            &self.workspace.files,
            &relative_path,
            true,
            STAGE,
            &loaded.config,
            |zone| zone == Zone::Raw,
        )?;
        if edit.before.is_some() {
            return Err(conflict(
                STAGE,
                "原文目录已被移动或文件已存在，请重新选择工作区",
            ));
        }
        let parts = if clip.full {
            paragraphs(&clip.body)
        } else {
            Vec::new()
        };
        let words = parts
            .iter()
            .map(|p| word_count(&p.text) as i64)
            .sum::<i64>();
        tx.execute(
            "INSERT INTO inbox_items(id, title, domain, source_type, url, raw_path, raw_hash, saved_at, fetch_status, state, word_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'unread', ?10)",
            params![id, clip.title, clip.domain, if clip.url.is_some() { "web" } else { "text" },
                clip.url, edit.key, revision_hash(clip.body.as_bytes()), time, if clip.full { "full" } else { "stub" }, words],
        ).map_err(db)?;
        insert_paragraphs(&tx, &id, &parts)?;
        edit.commit(tx, Some(&clip.body), STAGE)?;
        self.inbox_item(&id)
    }

    pub(crate) fn ingest_browser_clip(
        &mut self,
        input: BrowserClipInput,
    ) -> Result<BrowserClipReceipt, StorageError> {
        let request_id = input.request_id.trim().to_ascii_lowercase();
        if !is_valid_request_id(&request_id) {
            return Err(invalid(STAGE, "剪藏请求编号无效（需为 32 位十六进制）"));
        }
        let parsed_url = parse_http_url(&input.url)
            .ok_or_else(|| invalid(STAGE, "仅支持剪藏 HTTP 或 HTTPS 网页"))?;
        let url_str = parsed_url.to_string();
        let domain = parsed_url
            .host_str()
            .expect("validated HTTP host")
            .to_owned();

        let loaded = self.read_vault_config();
        if loaded.status.needs_repair() {
            return Err(invalid(
                STAGE,
                "当前知识库目录配置异常，请先在 Wikra 中修复文件夹设置后再剪藏",
            ));
        }

        let title = one_line(&input.title);
        let title = if title.is_empty() {
            text_title(&input.markdown).unwrap_or_else(|| domain.clone())
        } else {
            title
        };
        let is_url_only = input.scope == "url_only" || input.markdown.trim().is_empty();
        let stub_placeholder = format!("原网页：<{url_str}>\n\n正文未获取，可在收件箱粘贴补全。");

        // Perform idempotency lookup, untouched-stub auto-completion, or new snapshot insertion
        // inside a single IMMEDIATE transaction to prevent concurrent TOCTOU races.
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;

        // 1a. Strict idempotency by requestId == inbox_items.id primary key.
        let exists_by_id: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id = ?1)",
                [&request_id],
                |row| row.get(0),
            )
            .map_err(db)?;
        if exists_by_id {
            drop(tx);
            let item = self.inbox_item(&request_id)?;
            return Ok(BrowserClipReceipt {
                item,
                duplicated: true,
                stub_completed: false,
                previous_clip_date: None,
            });
        }

        // 1b. Persistent idempotency for prior in-place stub completion across restarts.
        let alias_key = format!("clip_req_target:{request_id}");
        let completed_alias: Option<String> = tx
            .query_row(
                "SELECT value FROM workspace_settings WHERE key = ?1",
                [&alias_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(db)?;
        if let Some(target_id) = completed_alias {
            let target_exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id = ?1)",
                    [&target_id],
                    |row| row.get(0),
                )
                .map_err(db)?;
            if target_exists {
                drop(tx);
                let item = self.inbox_item(&target_id)?;
                return Ok(BrowserClipReceipt {
                    item,
                    duplicated: true,
                    stub_completed: true,
                    previous_clip_date: None,
                });
            }
        }

        let today: String = tx
            .query_row("SELECT date('now', 'localtime')", [], |row| row.get(0))
            .map_err(db)?;

        let rendered_body = render_browser_clip_markdown(
            &title,
            &url_str,
            input.author.as_deref(),
            input.published.as_deref(),
            &today,
            &input.tags,
            input.note.as_deref(),
            if is_url_only {
                &stub_placeholder
            } else {
                &input.markdown
            },
        );

        // 2. If an untouched Zone::Raw stub exists for the same URL and we now have full content,
        // complete it in-place while preserving any stub note if the incoming request has none.
        if !is_url_only {
            let existing_stub: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT id, raw_path, raw_hash FROM inbox_items
                     WHERE url = ?1 AND fetch_status = 'stub'
                     ORDER BY rowid DESC LIMIT 1",
                    [&url_str],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(db)?;
            if let Some((stub_id, stub_path, stub_hash)) = existing_stub {
                let edited_flag: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM workspace_settings WHERE key = ?1)",
                        [format!("inbox_stub_edited:{stub_id}")],
                        |row| row.get(0),
                    )
                    .map_err(db)?;
                let still_in_raw = loaded.config.classify(&stub_path) == Zone::Raw;
                if !edited_flag
                    && still_in_raw
                    && let Ok(edit) = MarkdownEdit::load_in(
                        &self.workspace.files,
                        &stub_path,
                        false,
                        STAGE,
                        &loaded.config,
                        |zone| zone == Zone::Raw,
                    )
                    && edit.key == stub_path
                    && let Some(before_text) = edit.before.as_deref()
                    && revision_hash(before_text.as_bytes()) == stub_hash
                {
                    let preserved_note = input
                        .note
                        .as_deref()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                        .or_else(|| extract_clip_note(before_text));
                    let completed_body = render_browser_clip_markdown(
                        &title,
                        &url_str,
                        input.author.as_deref(),
                        input.published.as_deref(),
                        &today,
                        &input.tags,
                        preserved_note.as_deref(),
                        &input.markdown,
                    );
                    let parts = paragraphs(&completed_body);
                    let words = parts
                        .iter()
                        .map(|p| word_count(&p.text) as i64)
                        .sum::<i64>();
                    tx.execute(
                        "UPDATE inbox_items
                         SET title = ?2, fetch_status = 'full', raw_hash = ?3, word_count = ?4,
                             state = CASE WHEN state = 'unread' THEN 'reading' ELSE state END
                         WHERE id = ?1",
                        params![
                            stub_id,
                            title,
                            revision_hash(completed_body.as_bytes()),
                            words
                        ],
                    )
                    .map_err(db)?;
                    tx.execute(
                        "INSERT OR REPLACE INTO workspace_settings(key, value) VALUES (?1, ?2)",
                        params![alias_key, stub_id],
                    )
                    .map_err(db)?;
                    insert_paragraphs(&tx, &stub_id, &parts)?;
                    edit.commit(tx, Some(&completed_body), STAGE)?;
                    let item = self.inbox_item(&stub_id)?;
                    return Ok(BrowserClipReceipt {
                        item,
                        duplicated: false,
                        stub_completed: true,
                        previous_clip_date: None,
                    });
                }
            }
        }

        // 3. Record whether an earlier clip of the same URL already exists (never overwrite raw/).
        let previous_clip_date: Option<String> = tx
            .query_row(
                "SELECT substr(saved_at, 1, 10) FROM inbox_items
                 WHERE url = ?1 ORDER BY rowid DESC LIMIT 1",
                [&url_str],
                |row| row.get(0),
            )
            .optional()
            .map_err(db)?;

        let (_, time) = database_identity(&tx, STAGE)?;
        let clips_dir = &loaded.config.clips_dir;
        let month: String = tx
            .query_row("SELECT strftime('%Y/%m','now','localtime')", [], |row| {
                row.get(0)
            })
            .map_err(db)?;
        let relative_path = format!(
            "{clips_dir}/{month}/{}-{}.md",
            slug(&title),
            &request_id[..12]
        );
        let edit = MarkdownEdit::load_in(
            &self.workspace.files,
            &relative_path,
            true,
            STAGE,
            &loaded.config,
            |zone| zone == Zone::Raw,
        )?;
        if edit.before.is_some() {
            return Err(conflict(STAGE, "剪藏目标文件已存在，请重试以生成新快照"));
        }
        let full = !is_url_only;
        let parts = if full {
            paragraphs(&rendered_body)
        } else {
            Vec::new()
        };
        let words = parts
            .iter()
            .map(|p| word_count(&p.text) as i64)
            .sum::<i64>();
        tx.execute(
            "INSERT INTO inbox_items(id, title, domain, source_type, url, raw_path, raw_hash, saved_at, fetch_status, state, word_count)
             VALUES (?1, ?2, ?3, 'web', ?4, ?5, ?6, ?7, ?8, 'unread', ?9)",
            params![
                request_id,
                title,
                domain,
                url_str,
                edit.key,
                revision_hash(rendered_body.as_bytes()),
                time,
                if full { "full" } else { "stub" },
                words,
            ],
        )
        .map_err(db)?;
        insert_paragraphs(&tx, &request_id, &parts)?;
        edit.commit(tx, Some(&rendered_body), STAGE)?;
        let item = self.inbox_item(&request_id)?;
        Ok(BrowserClipReceipt {
            item,
            duplicated: false,
            stub_completed: false,
            previous_clip_date,
        })
    }

    pub(crate) fn complete_inbox_stub(
        &mut self,
        id: &str,
        pasted_body: &str,
    ) -> Result<InboxItemDetailDto, StorageError> {
        if pasted_body.trim().is_empty() {
            return Err(invalid(STAGE, "请粘贴要补全的正文"));
        }
        let parts = paragraphs(pasted_body);
        let words = parts
            .iter()
            .map(|p| word_count(&p.text) as i64)
            .sum::<i64>();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db)?;
        let item = item_summary(&tx, id)?;
        if item.fetch_status != "stub" {
            return Err(conflict(STAGE, "原文已经完整，请刷新查看"));
        }
        let expected_hash: String = tx
            .query_row(
                "SELECT raw_hash FROM inbox_items WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .map_err(db)?;
        let edit = MarkdownEdit::load(&self.workspace.files, &item.raw_path, false, STAGE)?;
        if edit.key != item.raw_path
            || edit
                .before
                .as_ref()
                .is_none_or(|text| revision_hash(text.as_bytes()) != expected_hash)
        {
            return Err(conflict(STAGE, "原文收据已在外部被修改，请刷新后重试"));
        }
        tx.execute(
            "UPDATE inbox_items SET fetch_status = 'full', raw_hash = ?2, word_count = ?3,
                    state = CASE WHEN state = 'unread' THEN 'reading' ELSE state END WHERE id = ?1",
            params![id, revision_hash(pasted_body.as_bytes()), words],
        )
        .map_err(db)?;
        insert_paragraphs(&tx, id, &parts)?;
        edit.commit(tx, Some(pasted_body), STAGE)?;
        self.inbox_item(id)
    }

    pub(crate) fn toggle_inbox_paragraph(
        &self,
        id: &str,
        paragraph: &str,
    ) -> Result<InboxItemDetailDto, StorageError> {
        let position = paragraph
            .split_once(':')
            .filter(|(owner, _)| *owner == id)
            .and_then(|(_, position)| position.parse::<i64>().ok())
            .ok_or_else(|| invalid(STAGE, "找不到这个原文段落"))?;
        let updated = self
            .connection
            .execute(
                "UPDATE inbox_paragraphs SET highlighted = 1 - highlighted
             WHERE item_id = ?1 AND position = ?2 AND compiled = 0",
                params![id, position],
            )
            .map_err(db)?;
        if updated == 0 {
            return Err(invalid(
                STAGE,
                "这一段已经提炼过了；如果想重选，请先在「整理」页撤销那次记录",
            ));
        }
        self.open_inbox_item(id)
    }

    pub(crate) fn archive_inbox_item(&self, id: &str) -> Result<InboxItemDetailDto, StorageError> {
        self.connection
            .execute(
                "UPDATE inbox_items SET state = 'archived' WHERE id = ?1",
                [id],
            )
            .map_err(db)?;
        self.inbox_item(id)
    }

    pub(crate) fn prepare_inbox_compile(
        &self,
        id: &str,
        mode: CompileMode,
    ) -> Result<Option<InboxCompilation>, StorageError> {
        let item = item_summary(&self.connection, id)?;
        if !self.workspace.allows_model_source(&item.raw_path) {
            return Err(invalid(STAGE, "该原文已超出当前整理范围"));
        }
        if item.fetch_status == "stub" {
            return Err(invalid(STAGE, "请先在收件箱补全原文再整理"));
        }
        let selected = item_paragraphs(&self.connection, id)?
            .into_iter()
            .filter(|p| !p.compiled && (mode == CompileMode::Full || p.highlighted))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return if mode == CompileMode::Full {
                Ok(None)
            } else {
                Err(invalid(STAGE, "请先标记尚未整理的重点段落"))
            };
        }
        let expected_hash: String = self
            .connection
            .query_row(
                "SELECT raw_hash FROM inbox_items WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .map_err(db)?;
        let body = String::from_utf8(
            self.workspace
                .files
                .read_markdown(&item.raw_path)
                .map_err(|err| source_error(STAGE, err))?,
        )
        .map_err(|err| source_error(STAGE, err))?;
        if revision_hash(body.as_bytes()) != expected_hash {
            return Err(conflict(
                STAGE,
                "收件箱原文已在外部被修改，请刷新后重新收藏",
            ));
        }
        let sources = selected
            .iter()
            .map(|p| Source {
                title: if p.heading.is_empty() {
                    item.title.clone()
                } else {
                    p.heading.clone()
                },
                path: item.raw_path.clone(),
                text: p.text.clone(),
            })
            .collect();
        Ok(Some(InboxCompilation {
            id: id.to_owned(),
            raw_path: item.raw_path,
            expected_hash,
            state: item.state,
            mode,
            positions: selected.into_iter().map(|p| p.position).collect(),
            sources,
        }))
    }
}
