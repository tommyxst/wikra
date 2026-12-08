use std::collections::{HashMap, HashSet};

use crate::dto::wikra::{
    DocBacklinkDto, OverviewCardDto, OverviewHeatmapDayDto, OverviewLinkedPageDto,
    OverviewMcpStatusDto, OverviewQuoteDto, OverviewRawSourceDto, WikraOverviewDto,
};

use super::documents::{Catalog, Document, file_stem, parent_dir, type_label};
use super::markdown::wiki_links;
use super::{ConfigStatus, Connection, Storage, StorageError, Zone, database_error};

const STAGE: &str = "wikra_overview";
const CARD_LIMIT: usize = 24;
const RELATION_LIMIT: usize = 3;
const SUMMARY_LIMIT: usize = 136;

const HEATMAP_SQL: &str = "
WITH RECURSIVE
    clock(today, today_offset) AS (
        SELECT date('now', 'localtime'),
               17 * 7 + (CAST(strftime('%w', 'now', 'localtime') AS INTEGER) + 6) % 7
    ),
    bounds AS (
        SELECT today, today_offset, date(today, printf('-%d days', today_offset)) AS start_day
        FROM clock
    ),
    days(offset, day) AS (
        SELECT 0, start_day FROM bounds
        UNION ALL
        SELECT offset + 1, date(day, '+1 day') FROM days WHERE offset + 1 < 18 * 7
    ),
    activity(day, compiles, citations, dropped) AS (
        SELECT date(c.created_at, 'localtime'), COUNT(*),
               SUM(COALESCE(
                   (SELECT SUM(outcome = 'applied')
                    FROM wikra_changeset_ops WHERE changeset_id = c.id),
                   (SELECT COUNT(*) FROM wikra_changeset_pages
                    WHERE changeset_id = c.id AND state = 'applied')
               )),
               COALESCE(SUM(c.dropped_claims), 0)
        FROM wikra_changesets AS c CROSS JOIN bounds
        WHERE c.status NOT IN ('reverted', 'noop')
          AND date(c.created_at, 'localtime') BETWEEN start_day AND today
        GROUP BY date(c.created_at, 'localtime')
    )
SELECT days.day, offset % 7, offset = today_offset, offset > today_offset,
       COALESCE(compiles, 0), COALESCE(citations, 0), COALESCE(dropped, 0)
FROM days CROSS JOIN bounds LEFT JOIN activity USING (day)
ORDER BY offset";

impl Storage {
    pub(crate) fn get_wikra_overview(&self) -> Result<WikraOverviewDto, StorageError> {
        let catalog = Catalog::load(self)?;
        let integration = self.get_agent_integration()?;
        let wiki_page_count = catalog
            .docs
            .iter()
            .filter(|doc| doc.knowledge_page())
            .count();
        let raw_file_count = catalog.docs.iter().filter(|doc| doc.raw()).count();
        let (open_conflict_count, pending_inbox_count) = self
            .connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM conflicts WHERE status = 'open'),
                        (SELECT COUNT(*) FROM inbox_items WHERE state IN ('unread', 'reading'))",
                [],
                |row| Ok((read_count(row, 0)?, read_count(row, 1)?)),
            )
            .map_err(db)?;
        let heatmap = heatmap(&self.connection)?;
        let total_compiles_18w = heatmap.iter().map(|day| day.compiles).sum();
        let human_fallback =
            integration.config_status == ConfigStatus::Sidecar || wiki_page_count == 0;
        Ok(WikraOverviewDto {
            wiki_page_count,
            raw_file_count,
            open_conflict_count,
            pending_inbox_count,
            cards: cards(&catalog, human_fallback),
            heatmap,
            total_compiles_18w,
            mcp: OverviewMcpStatusDto {
                ready: integration.mcp_exe_exists && !integration.config_status.needs_repair(),
                wiki_folder_count: integration.wiki_roots.len(),
                raw_allow_count: integration.raw_allow.len(),
                mcp_json_snippet: integration.snippets.mcp_json,
            },
        })
    }
}

fn db(err: rusqlite::Error) -> StorageError {
    database_error(STAGE, None, err)
}

fn read_count(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<usize> {
    let count = row.get::<_, i64>(index)?;
    usize::try_from(count).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, count))
}

fn heatmap(conn: &Connection) -> Result<Vec<OverviewHeatmapDayDto>, StorageError> {
    let mut query = conn.prepare(HEATMAP_SQL).map_err(db)?;
    query
        .query_map([], |row| {
            let compiles = read_count(row, 4)?;
            Ok(OverviewHeatmapDayDto {
                date: row.get(0)?,
                weekday: row.get(1)?,
                is_today: row.get(2)?,
                is_future: row.get(3)?,
                compiles,
                citations: read_count(row, 5)?,
                dropped: read_count(row, 6)?,
                level: match compiles {
                    0 => 0,
                    1 => 1,
                    2..=3 => 2,
                    4..=5 => 3,
                    _ => 4,
                },
            })
        })
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)
}

fn cards(catalog: &Catalog, human_fallback: bool) -> Vec<OverviewCardDto> {
    let mut candidates: Vec<_> = catalog
        .docs
        .iter()
        .enumerate()
        .filter(|(_, doc)| {
            if human_fallback {
                doc.zone == Zone::Human && !doc.meta()
            } else {
                doc.knowledge_page()
            }
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_unstable_by(|(_, left), (_, right)| {
        left.pending_conflict_ids
            .is_empty()
            .cmp(&right.pending_conflict_ids.is_empty())
            .then_with(|| right.updated_at.cmp(&left.updated_at))
            .then_with(|| {
                right
                    .parsed
                    .footnotes
                    .len()
                    .cmp(&left.parsed.footnotes.len())
            })
            .then_with(|| left.path.cmp(&right.path))
    });
    let incoming = catalog.incoming(false);
    let mut counts = HashMap::new();
    candidates
        .into_iter()
        .take(CARD_LIMIT)
        .map(|(index, doc)| {
            let prefix = match doc.doc_type.as_str() {
                "decision" => "DEC",
                "synthesis" => "SYN",
                "concept" => "CON",
                "entity" => "ENT",
                _ => "DOC",
            };
            let count = counts.entry(prefix).or_insert(0);
            *count += 1;
            let folder = parent_dir(&doc.path);
            let (raw_sources, quote) = sources(catalog, doc);
            OverviewCardDto {
                path: doc.path.clone(),
                code: format!("{prefix} · {count:02}"),
                doc_type: doc.doc_type.clone(),
                type_label: type_label(&doc.doc_type),
                zone: doc.zone,
                folder: if folder.is_empty() {
                    "根目录"
                } else {
                    folder
                }
                .to_owned(),
                title: doc.title.clone(),
                summary: summary(doc),
                updated_at: doc.updated_at.clone(),
                citation_count: doc.parsed.footnotes.len(),
                has_conflict: !doc.pending_conflict_ids.is_empty(),
                pending_conflict_ids: doc.pending_conflict_ids.clone(),
                raw_sources,
                links: links(catalog, doc, &incoming[index]),
                quote,
            }
        })
        .collect()
}

fn sources(
    catalog: &Catalog,
    doc: &Document,
) -> (Vec<OverviewRawSourceDto>, Option<OverviewQuoteDto>) {
    let mut sources: Vec<OverviewRawSourceDto> = Vec::new();
    let mut quote = None;
    for note in &doc.parsed.footnotes {
        let citation = catalog.citation(doc, note);
        let raw = catalog
            .paths
            .get(&citation.raw_path.to_lowercase())
            .map(|&id| {
                let doc = &catalog.docs[id];
                let (kind, kind_label) = if doc.doc_type == "clip" {
                    ("clip", "收藏")
                } else {
                    ("note", "随手记")
                };
                (doc, kind, kind_label)
            });
        if quote.is_none() && !citation.quote.trim().is_empty() {
            let source_label = match raw {
                Some((raw, _, label)) => format!("{} · {label}", raw.path),
                None => citation.label,
            };
            let verified = raw.is_some_and(|(raw, _, _)| {
                super::markdown::match_quote(&raw.body, &citation.quote).is_some()
            });
            quote = Some(OverviewQuoteDto {
                text: citation.quote,
                source_label,
                raw_path: raw.map(|(raw, _, _)| raw.path.clone()),
                verified,
            });
        }
        if let Some((raw, kind, kind_label)) = raw
            && sources.len() < RELATION_LIMIT
            && !sources.iter().any(|source| source.path == raw.path)
        {
            let name = raw.title.trim();
            let name = if name.is_empty() {
                file_stem(&raw.path)
            } else {
                name
            };
            sources.push(OverviewRawSourceDto {
                path: raw.path.clone(),
                name: name.chars().take(22).collect(),
                kind,
                kind_label,
            });
        }
        if sources.len() == RELATION_LIMIT && quote.is_some() {
            break;
        }
    }
    (sources, quote)
}

fn links(
    catalog: &Catalog,
    doc: &Document,
    incoming: &[DocBacklinkDto],
) -> Vec<OverviewLinkedPageDto> {
    let outgoing = catalog.relations(doc).map(|(to, _, _, _)| to);
    let backlinks = incoming
        .iter()
        .filter_map(|link| catalog.paths.get(&link.page_path.to_lowercase()).copied());
    let mut seen = HashSet::new();
    outgoing
        .chain(backlinks)
        .map(|id| &catalog.docs[id])
        .filter(|target| {
            target.path != doc.path && !target.raw() && !target.meta() && seen.insert(&target.path)
        })
        .take(RELATION_LIMIT)
        .map(|target| OverviewLinkedPageDto {
            path: target.path.clone(),
            title: target.title.clone(),
            short_title: if target.title.chars().nth(12).is_some() {
                target.title.chars().take(11).chain(['…']).collect()
            } else {
                target.title.clone()
            },
        })
        .collect()
}

fn summary(doc: &Document) -> String {
    let mut summary = String::new();
    let mut position = doc.parsed.content_start;
    for raw in doc.body[position..].split_inclusive('\n') {
        let start = position;
        position += raw.len();
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("<!--")
            || line.starts_with("[^")
            || line.starts_with("---")
            || doc
                .parsed
                .opaque
                .iter()
                .any(|span| start >= span.start && start < span.end)
        {
            continue;
        }
        let clean = summary_line(line)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean.is_empty() {
            continue;
        }
        if !summary.is_empty() {
            summary.push(' ');
        }
        summary.push_str(&clean);
        if let Some((end, _)) = summary.char_indices().nth(SUMMARY_LIMIT) {
            summary.truncate(end);
            break;
        }
    }
    summary.truncate(summary.trim_end().len());
    summary
}

fn summary_line(line: &str) -> String {
    let mut labeled = line.to_owned();
    for link in wiki_links(line).into_iter().rev() {
        labeled.replace_range(link.span, &link.label);
    }
    let mut text = String::new();
    let mut rest = labeled.as_str();
    while let Some(start) = rest.find('[') {
        text.push_str(&rest[..start]);
        rest = &rest[start + 1..];
        if let Some((label, tail)) = rest
            .split_once(']')
            .filter(|(label, _)| !label.contains('['))
        {
            if label.starts_with('^') {
                rest = tail;
                continue;
            }
            if let Some((_, after)) = tail.strip_prefix('(').and_then(|url| url.split_once(')')) {
                text.push_str(label);
                rest = after;
                continue;
            }
        }
        text.push('[');
    }
    text.push_str(rest);
    strip_emphasis(&text)
}

fn strip_emphasis(mut rest: &str) -> String {
    let mut text = String::new();
    while let Some(start) = rest.find(['*', '_']) {
        text.push_str(&rest[..start]);
        let marked = &rest[start..];
        let byte = marked.as_bytes()[0];
        let len = marked.bytes().take_while(|&next| next == byte).count();
        let (marker, after) = marked.split_at(len);
        if let Some((content, tail)) = after.split_once(marker)
            && !content.is_empty()
            && !content.starts_with(char::is_whitespace)
            && !content.ends_with(char::is_whitespace)
            && (byte != b'_'
                || !text.ends_with(char::is_alphanumeric)
                    && !tail.starts_with(char::is_alphanumeric))
        {
            text.push_str(content);
            rest = tail;
        } else {
            text.push_str(marker);
            rest = after;
        }
    }
    text.push_str(rest);
    text
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::super::super::tests::TestDir;
    use super::super::tests::standard_vault;
    use super::*;
    use crate::workspace::STATE_DIR;

    fn write(dir: &TestDir, path: &str, body: &str) {
        let file = dir.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, body).unwrap();
    }

    #[test]
    fn overview_empty_vault_has_a_complete_local_calendar() {
        let dir = TestDir::new();
        let storage = standard_vault(&dir);
        let overview = storage.get_wikra_overview().unwrap();
        assert!(overview.cards.is_empty());
        assert_eq!(overview.wiki_page_count, 0);
        assert_eq!(overview.raw_file_count, 0);
        assert_eq!(overview.open_conflict_count, 0);
        assert_eq!(overview.pending_inbox_count, 0);
        assert_eq!(overview.total_compiles_18w, 0);
        assert_eq!(overview.heatmap.len(), 126);
        let todays: Vec<_> = overview
            .heatmap
            .iter()
            .enumerate()
            .filter(|(_, day)| day.is_today)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(todays.len(), 1);
        let today = todays[0];
        assert!(today >= 119);
        for (index, day) in overview.heatmap.iter().enumerate() {
            assert_eq!(day.weekday as usize, index % 7);
            assert_eq!(day.is_future, index > today);
            assert_eq!(
                (day.compiles, day.citations, day.dropped, day.level),
                (0, 0, 0, 0)
            );
        }
        assert!(
            overview
                .heatmap
                .windows(2)
                .all(|days| days[0].date < days[1].date)
        );

        let integration = storage.get_agent_integration().unwrap();
        assert_eq!(overview.mcp.ready, integration.mcp_exe_exists);
        assert_eq!(overview.mcp.wiki_folder_count, 1);
        assert_eq!(overview.mcp.raw_allow_count, 0);
        assert_eq!(overview.mcp.mcp_json_snippet, integration.snippets.mcp_json);
        let json = serde_json::to_value(&overview).unwrap();
        assert_eq!(json["totalCompiles18w"], 0);
        assert_eq!(json["heatmap"][today]["isToday"], true);
        assert!(json["mcp"]["mcpJsonSnippet"].is_string());
    }

    #[test]
    fn overview_keeps_human_documents_visible_in_a_sidecar_vault() {
        let dir = TestDir::new();
        let body = "旧库正文".repeat(40);
        write(&dir, "Existing.md", &format!("# 旧库笔记\n\n{body}"));
        write(&dir, "daily/Note.md", "# 随手记");
        write(&dir, "SCHEMA.md", "# 规则");
        let storage = Storage::open(&dir.0, Path::new("daily"), STATE_DIR).unwrap();

        let overview = storage.get_wikra_overview().unwrap();
        assert_eq!(overview.wiki_page_count, 0);
        assert_eq!(overview.raw_file_count, 1);
        assert_eq!(overview.cards.len(), 1);
        let card = &overview.cards[0];
        assert_eq!(card.path, "Existing.md");
        assert_eq!(card.zone, Zone::Human);
        assert_eq!(card.code, "DOC · 01");
        assert_eq!(card.folder, "根目录");
        assert_eq!(card.summary, "旧库正文".repeat(34));
        assert!(card.quote.is_none());
    }

    #[test]
    fn overview_aggregates_cited_pages_conflicts_and_unreverted_changesets() {
        let dir = TestDir::new();
        let storage = standard_vault(&dir);
        write(
            &dir,
            "wiki/decisions/reconnect.md",
            "---\ntype: decision\nupdated: 2024-01-01\nsummary: 不应进入卡片\n---\n\n\
             # 恢复连接决策\n<!-- 隐藏说明\n第二行说明\n-->\n---\n\
             **断线后恢复**   _原会话_，参考 [[wiki/concepts/session.md|会话概念]]、\
             [检查清单](https://example.com/check)和 [[wiki/index.md|索引]][^first]，保留 raw_path。\n\n\
             [^no-quote]: [[raw/notes/meeting.md|现场记录]]\n\
             [^first]: [[raw/notes/meeting.md|现场记录]] —— “断线后使用原会话重新连接。”\n\
             [^duplicate]: [[raw/notes/meeting.md|重复]] —— “断线后使用原会话重新连接。”\n\
             [^clip]: [[raw/clips/web.md|网页收藏]] —— “使用相同会话可继续进度。”\n",
        );
        write(
            &dir,
            "wiki/concepts/session.md",
            "---\nupdated: 2026-06-01\n---\n# 这是一个超过十二个字的概念页标题\n\n\
             另见 [[wiki/decisions/reconnect.md]]。",
        );
        write(
            &dir,
            "wiki/syntheses/related.md",
            "---\nupdated: 2026-01-01\n---\n# 会话综述\n\n\
             参见 [[wiki/decisions/reconnect.md]]。\n\n[^old]: 手工出处 —— “旧引文”",
        );
        write(&dir, "Private.md", "# 人工笔记");
        write(
            &dir,
            "raw/notes/meeting.md",
            "# 现场记录\n\n断线后使用原会话重新连接。\n\n[[wiki/decisions/reconnect.md]]",
        );
        write(
            &dir,
            "raw/clips/web.md",
            "# 网页收藏\n\n使用相同会话可继续进度。",
        );
        write(&dir, "raw/clips/reading.md", "# 已开始阅读");
        write(&dir, "raw/clips/archived.md", "# 已归档");

        storage.connection.execute_batch(
            "INSERT INTO conflicts (id, topic, current_path, status, created_at) VALUES
                ('conflict', '重连', 'wiki/decisions/reconnect.md', 'open', '2024-01-01'),
                ('closed', '会话', 'wiki/concepts/session.md', 'keep_both', '2024-01-01');
             INSERT INTO inbox_items (id, title, domain, source_type, raw_path, raw_hash,
                                      saved_at, fetch_status, state, word_count) VALUES
                ('web', '网页收藏', '', 'url', 'raw/clips/web.md', '', '2024-01-01', 'full', 'unread', 10),
                ('reading', '已开始阅读', '', 'url', 'raw/clips/reading.md', '', '2024-01-01', 'full', 'reading', 5),
                ('archived', '已归档', '', 'url', 'raw/clips/archived.md', '', '2024-01-01', 'full', 'archived', 3);
             WITH fixtures(id, status, age, dropped) AS (VALUES
                ('modern', 'applied', '-1 day', 2),
                ('legacy', 'applied', '-1 day', 1),
                ('waiting', 'partial', '-1 day', 0),
                ('undone', 'reverted', '-1 day', 9),
                ('future', 'applied', '+1 day', 50),
                ('outside', 'applied', '-140 days', 50)
             )
             INSERT INTO wikra_changesets (id, created_at, trigger, model_alias, status, summary,
                                          target_path, target_title, op_label, after_hash, dropped_claims)
             SELECT id, strftime('%Y-%m-%dT%H:%M:%fZ', date('now', 'localtime', age) || ' 12:00', 'utc'),
                    'manual', '', status, '', 'wiki/decisions/reconnect.md', '', '', '', dropped
             FROM fixtures;
             INSERT INTO wikra_changeset_ops (changeset_id, seq, op, page_path, page_title,
                                             label, payload_json, outcome) VALUES
                ('modern', 1, 'append_section', 'wiki/decisions/reconnect.md', '', '', '{}', 'applied'),
                ('modern', 2, 'append_section', 'wiki/concepts/session.md', '', '', '{}', 'applied'),
                ('modern', 3, 'append_section', 'wiki/concepts/session.md', '', '', '{}', 'dropped'),
                ('waiting', 1, 'append_section', 'wiki/decisions/reconnect.md', '', '', '{}', 'pending_review'),
                ('undone', 1, 'append_section', 'wiki/decisions/reconnect.md', '', '', '{}', 'applied');
             INSERT INTO wikra_changeset_pages (changeset_id, path, title, after_hash, state) VALUES
                ('modern', 'wiki/decisions/reconnect.md', '', '', 'applied'),
                ('legacy', 'wiki/decisions/reconnect.md', '', '', 'applied'),
                ('legacy', 'wiki/concepts/session.md', '', '', 'applied'),
                ('legacy', 'wiki/syntheses/related.md', '', '', 'reverted'),
                ('waiting', 'wiki/decisions/reconnect.md', '', '', 'applied');",
        ).unwrap();

        let overview = storage.get_wikra_overview().unwrap();
        assert_eq!(overview.wiki_page_count, 3);
        assert_eq!(overview.raw_file_count, 4);
        assert_eq!(overview.open_conflict_count, 1);
        assert_eq!(overview.pending_inbox_count, 2);
        assert_eq!(overview.cards.len(), 3);
        let card = &overview.cards[0];
        assert_eq!(card.path, "wiki/decisions/reconnect.md");
        assert_eq!(card.code, "DEC · 01");
        assert_eq!(card.folder, "wiki/decisions");
        assert_eq!(card.type_label, "决策");
        assert_eq!(
            card.summary,
            "断线后恢复 原会话，参考 会话概念、检查清单和 索引，保留 raw_path。"
        );
        assert_eq!(card.citation_count, 4);
        assert!(card.has_conflict);
        assert_eq!(card.pending_conflict_ids, ["conflict"]);
        let quote = card.quote.as_ref().unwrap();
        assert_eq!(quote.raw_path.as_deref(), Some("raw/notes/meeting.md"));
        assert_eq!(quote.text, "断线后使用原会话重新连接。");
        assert_eq!(quote.source_label, "raw/notes/meeting.md · 随手记");
        assert!(quote.verified);
        assert_eq!(
            card.raw_sources
                .iter()
                .map(|source| (
                    source.path.as_str(),
                    source.name.as_str(),
                    source.kind,
                    source.kind_label
                ))
                .collect::<Vec<_>>(),
            [
                ("raw/notes/meeting.md", "现场记录", "note", "随手记"),
                ("raw/clips/web.md", "网页收藏", "clip", "收藏"),
            ]
        );
        assert_eq!(
            card.links
                .iter()
                .map(|link| link.path.as_str())
                .collect::<Vec<_>>(),
            ["wiki/concepts/session.md", "wiki/syntheses/related.md",]
        );
        assert_eq!(card.links[0].short_title, "这是一个超过十二个字的…");
        assert_eq!(overview.cards[1].code, "CON · 01");
        assert_eq!(overview.cards[2].code, "SYN · 01");
        let legacy_quote = overview.cards[2].quote.as_ref().unwrap();
        assert_eq!(legacy_quote.source_label, "手工出处");
        assert_eq!(legacy_quote.raw_path, None);

        assert_eq!(overview.total_compiles_18w, 3);
        let active = overview
            .heatmap
            .iter()
            .find(|day| day.compiles > 0)
            .unwrap();
        let day: String = storage
            .connection
            .query_row(
                "SELECT date(created_at, 'localtime') FROM wikra_changesets WHERE id = 'modern'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(active.date, day);
        assert_eq!(
            (
                active.compiles,
                active.citations,
                active.dropped,
                active.level
            ),
            (3, 4, 3, 2)
        );
        assert!(
            overview
                .heatmap
                .iter()
                .filter(|day| day.is_future)
                .all(|day| {
                    (day.compiles, day.citations, day.dropped, day.level) == (0, 0, 0, 0)
                })
        );
    }
}
