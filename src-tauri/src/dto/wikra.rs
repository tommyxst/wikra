use serde::{Deserialize, Serialize};

use super::ConflictDto;
use crate::vault_config::{ConfigStatus, VaultConfig, VaultTypeDirs, Zone};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LibraryDocSummaryDto {
    pub zone: Zone,
    pub path: String,
    pub title: String,
    pub folder: String,
    pub doc_type: String,
    pub type_label: &'static str,
    pub aliases: Vec<String>,
    pub status: Option<String>,
    pub tags: Vec<String>,
    pub updated_at: Option<String>,
    pub citation_count: usize,
    pub pending_conflict_count: usize,
    pub wikra_core: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawFileSummaryDto {
    pub id: String,
    pub path: String,
    pub title: String,
    pub kind: &'static str,
    pub kind_label: &'static str,
    pub created_at: Option<String>,
    pub source_url: Option<String>,
    pub linked_page_paths: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LibraryTreeDto {
    pub raw_dir: String,
    pub wiki_roots: Vec<String>,
    pub raw_dirs: Vec<String>,
    pub human_dirs: Vec<String>,
    pub wiki_pages: Vec<LibraryDocSummaryDto>,
    pub raw_files: Vec<RawFileSummaryDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewRawSourceDto {
    pub path: String,
    pub name: String,
    pub kind: &'static str,
    pub kind_label: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewLinkedPageDto {
    pub path: String,
    pub title: String,
    pub short_title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewQuoteDto {
    pub text: String,
    pub source_label: String,
    pub raw_path: Option<String>,
    pub verified: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewCardDto {
    pub path: String,
    pub code: String,
    pub doc_type: String,
    pub type_label: &'static str,
    pub zone: Zone,
    pub folder: String,
    pub title: String,
    pub summary: String,
    pub updated_at: Option<String>,
    pub citation_count: usize,
    pub has_conflict: bool,
    pub pending_conflict_ids: Vec<String>,
    pub raw_sources: Vec<OverviewRawSourceDto>,
    pub links: Vec<OverviewLinkedPageDto>,
    pub quote: Option<OverviewQuoteDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewHeatmapDayDto {
    pub date: String,
    pub weekday: u8,
    pub is_today: bool,
    pub is_future: bool,
    pub compiles: usize,
    pub citations: usize,
    pub dropped: usize,
    pub level: u8,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OverviewMcpStatusDto {
    pub ready: bool,
    pub wiki_folder_count: usize,
    pub raw_allow_count: usize,
    pub mcp_json_snippet: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WikraOverviewDto {
    pub wiki_page_count: usize,
    pub raw_file_count: usize,
    pub open_conflict_count: usize,
    pub pending_inbox_count: usize,
    pub cards: Vec<OverviewCardDto>,
    pub heatmap: Vec<OverviewHeatmapDayDto>,
    pub total_compiles_18w: usize,
    pub mcp: OverviewMcpStatusDto,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocCitationDto {
    pub id: String,
    pub ref_label: String,
    pub raw_path: String,
    pub label: String,
    pub quote: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocBacklinkDto {
    pub page_path: String,
    pub title: String,
    pub excerpt: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocTaskItemDto {
    pub id: String,
    pub line_number: usize,
    pub expected_line: String,
    pub text: String,
    pub done: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocumentDetailDto {
    pub zone: Zone,
    pub kind: &'static str,
    pub path: String,
    pub title: String,
    pub body: String,
    pub content_hash: String,
    pub updated_at: Option<String>,
    pub doc_type: String,
    pub type_label: &'static str,
    pub aliases: Vec<String>,
    pub status: Option<String>,
    pub supersedes: Vec<String>,
    pub tags: Vec<String>,
    pub wikra_core: bool,
    pub source_url: Option<String>,
    pub pending_conflict_ids: Vec<String>,
    pub outline: Vec<String>,
    pub tasks: Vec<DocTaskItemDto>,
    pub citations: Vec<DocCitationDto>,
    pub backlinks: Vec<DocBacklinkDto>,
    pub linked_wiki_paths: Vec<String>,
    pub has_protected_section: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxParagraphDto {
    pub id: String,
    pub heading: String,
    pub text: String,
    pub highlighted: bool,
    pub compiled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxItemSummaryDto {
    pub id: String,
    pub title: String,
    pub domain: String,
    pub source_type: String,
    pub url: Option<String>,
    pub raw_path: String,
    pub saved_at: String,
    pub read_time: String,
    pub fetch_status: String,
    pub state: String,
    pub word_count: u32,
    pub highlight_count: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxItemDetailDto {
    #[serde(flatten)]
    pub summary: InboxItemSummaryDto,
    pub summary_points: Vec<String>,
    pub related_page_paths: Vec<String>,
    pub paragraphs: Vec<InboxParagraphDto>,
    pub compile_summary: Option<CompileSummaryDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompileSummaryDto {
    pub changeset_id: String,
    pub applied: usize,
    pub pending: usize,
    pub dropped: usize,
    pub remaining_paragraphs: usize,
    pub noop: bool,
    pub summary: String,
    pub source_paths: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangesetOpDto {
    pub seq: i64,
    pub op: String,
    pub label: String,
    pub target_path: String,
    pub target_title: String,
    pub outcome: String,
    pub reason: String,
    pub conflict_id: Option<String>,
    pub child_changeset_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangesetItemDto {
    pub id: String,
    pub time: String,
    pub trigger: String,
    pub model_alias: String,
    pub status: String,
    pub summary: String,
    pub note: String,
    pub parent_id: Option<String>,
    pub dropped_claims: usize,
    pub source_path: Option<String>,
    pub page_paths: Vec<String>,
    pub pages: Vec<ChangesetPageDto>,
    pub ops: Vec<ChangesetOpDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangesetPageDto {
    pub path: String,
    pub title: String,
    pub state: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangesetPageDiffDto {
    #[serde(flatten)]
    pub page: ChangesetPageDto,
    pub has_pending: bool,
    pub pending_reasons: Vec<String>,
    pub has_protected_section: bool,
    pub before: Option<String>,
    pub after: Option<String>,
    pub current: Option<String>,
    pub externally_modified: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChangesetDetailDto {
    pub changeset: ChangesetItemDto,
    pub pages: Vec<ChangesetPageDiffDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReviewDecision {
    Apply,
    Discard,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RevertChangesetResultDto {
    pub changeset: ChangesetItemDto,
    pub restored: Vec<String>,
    pub kept_modified: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SemanticLintScope {
    Page { path: String },
    Recent { days: Option<u32> },
    Folder { path: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LintFindingFixDto {
    pub kind: String,
    pub label: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LintEvidenceDto {
    pub quote_a: String,
    pub quote_b: String,
    pub path_a: String,
    pub path_b: String,
    pub title_a: String,
    pub title_b: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LintFindingDto {
    pub id: String,
    pub layer: String,
    pub rule: String,
    pub severity: String,
    pub page_path: String,
    pub page_title: String,
    pub line: Option<usize>,
    pub related_paths: Vec<String>,
    pub message: String,
    pub dismissed: bool,
    pub fix: Option<LintFindingFixDto>,
    pub evidence: Option<LintEvidenceDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LintReportDto {
    pub generated_at: String,
    pub page_count: usize,
    pub unreadable: usize,
    pub duration_ms: u64,
    pub findings: Vec<LintFindingDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LintFixResultDto {
    pub changeset: Option<ChangesetItemDto>,
    pub index_rebuilt: bool,
    pub report: LintReportDto,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SemanticLintPreviewDto {
    pub pages: Vec<String>,
    pub page_count: usize,
    pub pair_count: usize,
    pub estimated_chars: usize,
    pub model_alias: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WikilinkCandidateDto {
    pub path: String,
    pub stem: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub folder: String,
    pub type_label: &'static str,
    pub link_text: String,
    pub ambiguous_stem: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WikilinkMatchDto {
    pub path: String,
    pub title: String,
    pub type_label: &'static str,
    pub updated_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WikilinkResolutionDto {
    pub status: &'static str,
    pub matches: Vec<WikilinkMatchDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CitationContextDto {
    pub raw_path: String,
    pub quote: String,
    pub verified: bool,
    pub paragraph: Option<String>,
    pub prev: Option<String>,
    pub next: Option<String>,
    pub reason: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpSnippetsDto {
    pub claude_cli: String,
    pub mcp_json: String,
    pub codex_toml: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RawDirOptionDto {
    pub path: String,
    pub file_count: usize,
    pub is_capture_dir: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentIntegrationDto {
    pub mcp_exe_path: String,
    pub mcp_exe_exists: bool,
    pub vault_root: String,
    pub raw_dir: String,
    pub raw_dirs: Vec<RawDirOptionDto>,
    pub raw_allow: Vec<String>,
    pub snippets: McpSnippetsDto,
    pub skill_path: String,
    pub skill_exists: bool,
    pub config_status: ConfigStatus,
    pub wiki_roots: Vec<String>,
    pub raw_roots: Vec<String>,
    pub exclude_dirs: Vec<String>,
    pub schema_path: Option<String>,
    pub index_path: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", remote = "VaultConfig")]
struct VaultConfigFields {
    version: u32,
    wiki_roots: Vec<String>,
    raw_dirs: Vec<String>,
    human_dirs: Vec<String>,
    exclude_dirs: Vec<String>,
    capture_dir: String,
    clips_dir: String,
    new_page_dir: Option<String>,
    type_dirs: VaultTypeDirs,
    schema_path: Option<String>,
    index_path: Option<String>,
    log_path: Option<String>,
    mcp_raw_allow: Vec<String>,
    #[serde(skip)]
    legacy_schema: bool,
    #[serde(skip)]
    standard_default: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct VaultConfigDto(#[serde(with = "VaultConfigFields")] pub VaultConfig);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RegisteredRawDirDto {
    pub path: String,
    pub count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultConfigStateDto {
    pub config_status: ConfigStatus,
    pub config_path: String,
    pub revision: String,
    pub config: VaultConfigDto,
    pub top_level_dirs: Vec<String>,
    pub registered_raw_dirs: Vec<RegisteredRawDirDto>,
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultLayoutRiskDto {
    pub kind: &'static str,
    pub label: &'static str,
    pub detail: String,
    pub samples: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultDirCandidateDto {
    pub path: String,
    pub parent_path: Option<String>,
    pub depth: usize,
    pub excluded_by_draft: bool,
    pub md_count: Option<usize>,
    pub non_md_count: Option<usize>,
    pub suggested_zone: Zone,
    pub reason: &'static str,
    pub risks: Vec<VaultLayoutRiskDto>,
    pub suggested_type_dir: Option<&'static str>,
    pub suggested_new_page_dir: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultMappingScanDto {
    pub dirs: Vec<VaultDirCandidateDto>,
    pub root_md_count: usize,
    pub schema_candidates: Vec<String>,
    pub recommended_config: VaultConfigDto,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MetadataField {
    Type,
    Created,
}

impl MetadataField {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Type => "type",
            Self::Created => "created",
        }
    }
}

#[derive(Serialize)]
pub(crate) struct MetadataFieldSuggestionDto {
    pub field: MetadataField,
    pub value: String,
    pub reason: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetadataBackfillPageDto {
    pub path: String,
    pub title: String,
    pub wiki_root: String,
    pub expected_hash: String,
    pub has_frontmatter: bool,
    pub has_bom: bool,
    pub line_ending: &'static str,
    pub has_comments_or_custom_fields: bool,
    pub suggestions: Vec<MetadataFieldSuggestionDto>,
    pub missing_manual_notes: Vec<&'static str>,
    pub before_head: String,
    pub after_head: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetadataManualPageDto {
    pub path: String,
    pub title: String,
    pub wiki_root: String,
    pub notes: Vec<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetadataSkippedPageDto {
    pub path: String,
    pub title: String,
    pub wiki_root: String,
    pub reason_kind: &'static str,
    pub reason_label: &'static str,
    pub detail: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetadataBackfillPreviewDto {
    pub config_revision: String,
    pub wiki_roots: Vec<String>,
    pub candidates: Vec<MetadataBackfillPageDto>,
    pub manual_only: Vec<MetadataManualPageDto>,
    pub skipped: Vec<MetadataSkippedPageDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetadataBackfillSelectionDto {
    pub path: String,
    pub expected_hash: String,
    pub fields: Vec<MetadataField>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MetadataBackfillApplyResultDto {
    pub changeset: Option<ChangesetItemDto>,
    pub updated_count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportSkillResultDto {
    pub path: String,
    pub action: &'static str,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpTestResultDto {
    pub ok: bool,
    pub protocol_version: Option<String>,
    pub tools: Vec<String>,
    pub error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BufferQueueItemDto {
    pub id: String,
    pub note_id: String,
    pub path: String,
    pub title: String,
    pub preview: String,
    pub queued_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizeSuggestionDto {
    pub id: String,
    pub kind: &'static str,
    pub kind_label: &'static str,
    pub title: String,
    pub detail: String,
    pub action_label: &'static str,
    pub page_path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizeOverviewDto {
    pub conflicts: Vec<ConflictDto>,
    pub changesets: Vec<ChangesetItemDto>,
    pub suggestions: Vec<OrganizeSuggestionDto>,
    pub buffer_queue: Vec<BufferQueueItemDto>,
    pub buffer_seconds_left: u32,
    pub buffer_organizing: bool,
    pub buffer_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CaptureCommitResultDto {
    pub path: String,
    pub note_id: String,
    pub queued: bool,
    pub buffer_seconds_left: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeachbackTurnDto {
    pub step: u8,
    pub total_steps: u8,
    pub prompt: String,
    pub feedback: String,
    pub suggested_insight: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GlobalSearchHitDto {
    pub kind: &'static str,
    pub kind_label: &'static str,
    pub title: String,
    pub subtitle: String,
    pub target_path: String,
    pub citation_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClipperStatusDto {
    pub enabled: bool,
    pub listening: bool,
    pub port: u16,
    pub bound_port: Option<u16>,
    pub protocol_registered: bool,
    pub protocol_matches_current_exe: bool,
    pub protocol_target_path: Option<String>,
    pub token_linked: bool,
    pub extension_dir_path: String,
    pub extension_dir_exists: bool,
    pub last_error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingClipperPairDto {
    pub pair_id: String,
    pub code: String,
    pub client_name: String,
    pub expires_in_sec: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingClipOpenDto {
    pub vault_root: String,
    pub inbox_id: String,
    pub title: String,
    pub raw_path: String,
    pub duplicated: bool,
    pub stub_completed: bool,
    pub previous_clip_date: Option<String>,
    pub silent: bool,
    pub focus_deferred_reason: Option<String>,
}
