//! Repository-scoped search (spec §6.5, D34): the pure query behind the
//! `search` tool — Rust `regex` patterns over tasks and handovers, an
//! optional leading `field:` token, task filters, canonical order,
//! bounded snippets and a hard cap.
//!
//! **Query logic only.** The wire parses the tool's arguments, resolves
//! the repo and translates this answer; the pattern compile, the field
//! vocabulary, the filters, the ordering and the snippet rule live here,
//! beside the other `Graph` reads (§2: selection and ordering logic
//! lives in `todo-domain` and nowhere else).
//!
//! # The grammar
//!
//! `query` is a [`regex::Regex`] — unanchored and case-sensitive by
//! default, inline flags available (`(?i)`). A leading `field:` token is
//! recognized only in [the exact spellings](SearchField::as_str); any
//! other leading text is part of the pattern. The prefix is stripped
//! before compilation, so its colon never enters the regex.
//!
//! A bare pattern searches every field of both kinds. A prefixed pattern
//! searches one field; a field the kind does not carry never matches, so
//! `workspace:` narrows `scope: all` to handovers and `title:` narrows
//! it to tasks. Matched field names are reported in each kind's canonical
//! order — tasks `title`, `body`, `note`, `evidence`, `ref`, `id`;
//! handovers `workspace`, `landed`, `next_step`, `blocked_on`,
//! `unverified`, `id` — never in discovery or hash order.
//!
//! `ref` is the one multi-valued field: the reference entries' citation
//! text, read in their canonical `(kind, target, note)` order, each
//! entry's target before its note. The first matching citation is the
//! field's snippet source; the field is reported once.
//!
//! # The filters and the halves
//!
//! [`SearchScope`] selects the task half, the handover half or both.
//! Tasks include every status unless `status` or `kind` narrows them.
//! `epic` and `wave` narrow tasks by membership and AND; they narrow the
//! handover half by its own scope — an epic filter keeps only
//! epic-scoped recordings for that epic, a wave filter only wave-scoped
//! recordings for that wave, and both together keep none, because a
//! handover's scope is exactly one of the two (D33). `status` and `kind`
//! never touch the handover half.
//!
//! # Order, snippet and cap
//!
//! Hits are grouped tasks then handovers, with no relevance ranking.
//! Tasks keep the §5.2 canonical order — the epic's induced order when
//! an epic filter is given, the repository's otherwise, exactly the
//! `task_list` derivation — and handovers are sorted by
//! `(scope kind, scope id, handover id)` ascending, the §10 order
//! `handover_list` pins. The limit is applied after that concatenation,
//! so a limit the task half fills leaves the handover half out; `0`
//! answers no hits and a value above [`SEARCH_LIMIT_CAP`] is silently
//! capped at it (§6.5: values, not errors — §6.1's code list has none
//! for them).
//!
//! Each hit carries one snippet, taken from the first matched field in
//! that kind's canonical order. A field's snippet is the whole text when
//! it is at most [`SEARCH_SNIPPET_CHARS`] Unicode scalar values; a
//! longer text is windowed around the first match, clipped ends carry an
//! `…` marker, and the result — markers included — never exceeds the
//! same width. The window is char-counted, never byte-counted, so a
//! multi-byte field cannot split a scalar.
//!
//! # Errors and determinism
//!
//! The compile step is the only fallible part of the query construction:
//! an invalid pattern is [`ValueError::InvalidPattern`] naming the
//! engine's parse error, never a panic. [`Graph::search`] validates the
//! epic and wave filters (`unknown_id`, the `task_list` contract) and is
//! otherwise total — no match is an empty `Ok` list.
//!
//! Search reads graph state alone (§8): no clock, no cache, no
//! hash-iteration order, and the regex engine is a pure matcher, so the
//! same graph and the same query return byte-identical hits.

use regex::Regex;

use crate::error::{DomainError, ValueError};
use crate::id::{EpicId, WaveId};
use crate::node::{Handover, HandoverScope, Task};
use crate::status::{Status, TaskKind};

use super::state::Graph;

/// The hard result cap of `search` (§6.5, D34): a larger `limit` is
/// silently clamped to this, not an error.
pub const SEARCH_LIMIT_CAP: u64 = 200;

/// The maximum snippet width in Unicode scalar values, ellipsis markers
/// included (§6.5's "bounded, fixed-width snippet").
pub const SEARCH_SNIPPET_CHARS: usize = 120;

/// Which half of the graph a search reads (§6.5): the tasks, the
/// handovers or both. The default is both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchScope {
    /// The task half alone.
    Tasks,
    /// The handover half alone.
    Handovers,
    /// Both halves, tasks first.
    #[default]
    All,
}

/// A searchable field (§6.5, D34): the task fields `title`, `body`,
/// `note`, `evidence`, `ref`, `id` and the handover fields `workspace`,
/// `landed`, `next_step`, `blocked_on`, `unverified` plus `id`.
///
/// Declaration order is not the reporting order — the two kinds order
/// their fields differently — so the canonical orders are per-kind
/// constants below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    /// A task's title.
    Title,
    /// A task's body.
    Body,
    /// A task's note.
    Note,
    /// A task's closure evidence.
    Evidence,
    /// A task's reference citation text.
    Ref,
    /// A task's or handover's id.
    Id,
    /// A handover's workspace field.
    Workspace,
    /// A handover's landed field.
    Landed,
    /// A handover's next-step field.
    NextStep,
    /// A handover's blocked-on field.
    BlockedOn,
    /// A handover's unverified field.
    Unverified,
}

impl SearchField {
    /// The stable wire spelling of this field, e.g. `"next_step"` — the
    /// same spelling the `field:` prefix recognizes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Body => "body",
            Self::Note => "note",
            Self::Evidence => "evidence",
            Self::Ref => "ref",
            Self::Id => "id",
            Self::Workspace => "workspace",
            Self::Landed => "landed",
            Self::NextStep => "next_step",
            Self::BlockedOn => "blocked_on",
            Self::Unverified => "unverified",
        }
    }

    /// The field a leading `field:` token names, if it is one of the
    /// exact spellings §6.5 recognizes. Any other text is pattern
    /// content, never a prefix.
    fn from_prefix(prefix: &str) -> Option<Self> {
        match prefix {
            "title" => Some(Self::Title),
            "body" => Some(Self::Body),
            "note" => Some(Self::Note),
            "evidence" => Some(Self::Evidence),
            "ref" => Some(Self::Ref),
            "id" => Some(Self::Id),
            "workspace" => Some(Self::Workspace),
            "landed" => Some(Self::Landed),
            "next_step" => Some(Self::NextStep),
            "blocked_on" => Some(Self::BlockedOn),
            "unverified" => Some(Self::Unverified),
            _ => None,
        }
    }
}

/// The task half's canonical field order (§6.5): the reporting order and
/// the snippet-priority order.
const TASK_FIELDS: [SearchField; 6] = [
    SearchField::Title,
    SearchField::Body,
    SearchField::Note,
    SearchField::Evidence,
    SearchField::Ref,
    SearchField::Id,
];

/// The handover half's canonical field order (§6.5): the reporting order
/// and the snippet-priority order.
const HANDOVER_FIELDS: [SearchField; 6] = [
    SearchField::Workspace,
    SearchField::Landed,
    SearchField::NextStep,
    SearchField::BlockedOn,
    SearchField::Unverified,
    SearchField::Id,
];

/// The task filters of a search (§6.5): optional predicates, ANDed, the
/// `task_list` vocabulary minus deferred readiness.
///
/// `status` and `kind` narrow tasks alone; `epic` and `wave` narrow both
/// halves, the handover half by its own scope (module docs). An unknown
/// epic or wave is `unknown_id` at query time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    /// Only tasks of this epic, and only epic-scoped handovers for it.
    pub epic: Option<EpicId>,
    /// Only tasks in this wave, and only wave-scoped handovers for it.
    pub wave: Option<WaveId>,
    /// Only tasks at this status; handovers are unaffected.
    pub status: Option<Status>,
    /// Only tasks of this kind; handovers are unaffected.
    pub kind: Option<TaskKind>,
}

/// Which node kind a [`SearchHit`] names: `task` or `handover`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchHitKind {
    /// A task hit.
    Task,
    /// A handover hit.
    Handover,
}

impl SearchHitKind {
    /// The stable wire spelling, `"task"` or `"handover"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Handover => "handover",
        }
    }
}

/// One search hit (§6.5): the node's id, its kind, the handover scope
/// (handovers only), the matched fields in canonical order and one
/// bounded snippet from the first matched field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// The node's canonical id, e.g. `camera:U7` or `camera:H2`.
    pub id: String,
    /// Whether the hit is a task or a handover.
    pub kind: SearchHitKind,
    /// The handover's epic-or-wave scope; `None` for tasks.
    pub scope: Option<HandoverScope>,
    /// The matched fields, in the kind's canonical order.
    pub fields: Vec<SearchField>,
    /// One bounded snippet from the first matched field.
    pub snippet: String,
}

/// A compiled search: the regex, the optional field narrowing, the scope
/// and the task filters.
///
/// [`SearchQuery::compile`] is the fallible step — the pattern is parsed
/// before any store access, so an invalid pattern is a deterministic
/// argument fault — and [`Graph::search`] then evaluates it against one
/// repository's state.
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pattern: Regex,
    field: Option<SearchField>,
    scope: SearchScope,
    filter: SearchFilter,
}

impl SearchQuery {
    /// Parses the optional leading `field:` token and compiles the rest
    /// as a Rust `regex` pattern. An invalid pattern is
    /// [`ValueError::InvalidPattern`], whose message carries the
    /// engine's parse error; construction never panics.
    pub fn compile(
        query: &str,
        scope: SearchScope,
        filter: SearchFilter,
    ) -> Result<Self, ValueError> {
        let (field, pattern) = split_field(query);
        let pattern = Regex::new(pattern).map_err(|error| ValueError::InvalidPattern {
            pattern: pattern.to_owned(),
            reason: error.to_string(),
        })?;
        Ok(Self {
            pattern,
            field,
            scope,
            filter,
        })
    }

    /// Whether a field is in this query's search set: the named field
    /// alone when the pattern carried a prefix, every field otherwise.
    fn accepts(&self, field: SearchField) -> bool {
        self.field.is_none_or(|named| named == field)
    }
}

/// Splits a leading `field:` token off `query` when the prefix is one of
/// §6.5's exact names; otherwise the whole string is the pattern.
fn split_field(query: &str) -> (Option<SearchField>, &str) {
    match query.split_once(':') {
        Some((prefix, rest)) => match SearchField::from_prefix(prefix) {
            Some(field) => (Some(field), rest),
            None => (None, query),
        },
        None => (None, query),
    }
}

impl Graph {
    /// The repository-scoped search (§6.5, D34): the compiled query over
    /// this graph's tasks and handovers, at most `limit` hits — the task
    /// half in §5.2 canonical order, then the handover half by
    /// `(scope kind, scope id, handover id)`.
    ///
    /// `limit` is capped at [`SEARCH_LIMIT_CAP`] and applied after the
    /// two halves are concatenated; `0` answers no hits. An epic or wave
    /// filter this graph does not hold is `unknown_id`; every other
    /// non-match is an empty `Ok`.
    ///
    /// Reads graph state alone (§8): the same state and query answer
    /// byte-identical hits.
    pub fn search(&self, query: &SearchQuery, limit: u64) -> Result<Vec<SearchHit>, DomainError> {
        if let Some(epic) = &query.filter.epic
            && self.epic(epic).is_none()
        {
            return Err(DomainError::UnknownId {
                id: epic.to_string(),
            });
        }
        if let Some(wave) = &query.filter.wave {
            self.require_wave(wave)?;
        }
        let limit = limit.min(SEARCH_LIMIT_CAP) as usize;
        let mut hits: Vec<SearchHit> = Vec::new();
        if limit == 0 {
            return Ok(hits);
        }

        if matches!(query.scope, SearchScope::Tasks | SearchScope::All) {
            let order = match &query.filter.epic {
                Some(epic) => self.canonical_order_of_epic(epic)?,
                None => self.canonical_order(),
            };
            for id in order {
                let Some(task) = self.task(&id) else {
                    continue;
                };
                if !task_matches(task, &query.filter) {
                    continue;
                }
                if let Some(hit) = search_task(task, query) {
                    hits.push(hit);
                    if hits.len() == limit {
                        return Ok(hits);
                    }
                }
            }
        }

        if matches!(query.scope, SearchScope::Handovers | SearchScope::All) {
            let mut handovers: Vec<&Handover> = self.handovers().collect();
            handovers
                .sort_by(|left, right| (&left.scope, &left.id).cmp(&(&right.scope, &right.id)));
            for handover in handovers {
                if !handover_matches(handover, &query.filter) {
                    continue;
                }
                if let Some(hit) = search_handover(handover, query) {
                    hits.push(hit);
                    if hits.len() == limit {
                        return Ok(hits);
                    }
                }
            }
        }

        Ok(hits)
    }
}

/// The task filters, ANDed. A filter value never reads a status into the
/// handover half (module docs).
fn task_matches(task: &Task, filter: &SearchFilter) -> bool {
    filter.epic.as_ref().is_none_or(|epic| &task.epic == epic)
        && filter
            .wave
            .as_ref()
            .is_none_or(|wave| task.wave.as_ref() == Some(wave))
        && filter.status.is_none_or(|status| task.status == status)
        && filter.kind.is_none_or(|kind| task.kind == kind)
}

/// The handover side of `epic`/`wave`: a handover's scope is exactly one
/// of the two, so an epic filter keeps its epic-scoped recordings, a
/// wave filter its wave-scoped ones, and both together keep none.
fn handover_matches(handover: &Handover, filter: &SearchFilter) -> bool {
    match (&filter.epic, &filter.wave) {
        (None, None) => true,
        (Some(epic), None) => {
            matches!(&handover.scope, HandoverScope::Epic { id } if id == epic)
        }
        (None, Some(wave)) => {
            matches!(&handover.scope, HandoverScope::Wave { id } if id == wave)
        }
        (Some(_), Some(_)) => false,
    }
}

/// One task hit, or `None` when no accepted field matches. Fields are
/// tested in canonical order; the snippet comes from the first match.
fn search_task(task: &Task, query: &SearchQuery) -> Option<SearchHit> {
    let mut fields = Vec::new();
    let mut snippet = None;
    for field in TASK_FIELDS {
        if !query.accepts(field) {
            continue;
        }
        if let Some(found) = task_field_snippet(task, field, &query.pattern) {
            fields.push(field);
            if snippet.is_none() {
                snippet = Some(found);
            }
        }
    }
    let snippet = snippet?;
    Some(SearchHit {
        id: task.id.to_string(),
        kind: SearchHitKind::Task,
        scope: None,
        fields,
        snippet,
    })
}

/// One handover hit, or `None` when no accepted field matches.
fn search_handover(handover: &Handover, query: &SearchQuery) -> Option<SearchHit> {
    let mut fields = Vec::new();
    let mut snippet = None;
    for field in HANDOVER_FIELDS {
        if !query.accepts(field) {
            continue;
        }
        if let Some(found) = handover_field_snippet(handover, field, &query.pattern) {
            fields.push(field);
            if snippet.is_none() {
                snippet = Some(found);
            }
        }
    }
    let snippet = snippet?;
    Some(SearchHit {
        id: handover.id.to_string(),
        kind: SearchHitKind::Handover,
        scope: Some(handover.scope.clone()),
        fields,
        snippet,
    })
}

/// The snippet of one task field's first match; `None` when the field is
/// absent or does not match.
fn task_field_snippet(task: &Task, field: SearchField, pattern: &Regex) -> Option<String> {
    match field {
        SearchField::Title => snippet_of(pattern, &task.title),
        SearchField::Body => snippet_of(pattern, &task.body),
        SearchField::Note => task
            .note
            .as_deref()
            .and_then(|text| snippet_of(pattern, text)),
        SearchField::Evidence => task
            .evidence
            .as_deref()
            .and_then(|text| snippet_of(pattern, text)),
        SearchField::Ref => task.references.iter().find_map(|reference| {
            snippet_of(pattern, reference.target())
                .or_else(|| reference.note().and_then(|note| snippet_of(pattern, note)))
        }),
        SearchField::Id => snippet_of(pattern, &task.id.to_string()),
        SearchField::Workspace
        | SearchField::Landed
        | SearchField::NextStep
        | SearchField::BlockedOn
        | SearchField::Unverified => None,
    }
}

/// The snippet of one handover field's first match; `None` when the
/// field does not match.
fn handover_field_snippet(
    handover: &Handover,
    field: SearchField,
    pattern: &Regex,
) -> Option<String> {
    match field {
        SearchField::Workspace => snippet_of(pattern, &handover.workspace),
        SearchField::Landed => snippet_of(pattern, &handover.landed),
        SearchField::NextStep => snippet_of(pattern, &handover.next_step),
        SearchField::BlockedOn => snippet_of(pattern, &handover.blocked_on),
        SearchField::Unverified => snippet_of(pattern, &handover.unverified),
        SearchField::Id => snippet_of(pattern, &handover.id.to_string()),
        SearchField::Title
        | SearchField::Body
        | SearchField::Note
        | SearchField::Evidence
        | SearchField::Ref => None,
    }
}

/// The bounded snippet of `text` around the pattern's first match, or
/// `None` when the text does not match.
fn snippet_of(pattern: &Regex, text: &str) -> Option<String> {
    let matched = pattern.find(text)?;
    let prefix = text.get(..matched.start())?;
    let start = prefix.chars().count();
    let length = matched.as_str().chars().count();
    Some(bounded_snippet(text, start, length))
}

/// A char-safe snippet of at most [`SEARCH_SNIPPET_CHARS`] scalar values:
/// the whole text when it fits, else a window around the match's start
/// with `…` marking each clipped end.
fn bounded_snippet(text: &str, start: usize, length: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= SEARCH_SNIPPET_CHARS {
        return text.to_owned();
    }
    // Reserve one scalar per ellipsis: the window shrinks by one when a
    // side is clipped, so the result never exceeds the cap.
    let mut width = SEARCH_SNIPPET_CHARS;
    while width > 0 {
        let latest = chars.len().saturating_sub(width);
        let midpoint = start.saturating_add(length / 2);
        let from = midpoint.saturating_sub(width / 2).min(start).min(latest);
        let to = from.saturating_add(width);
        let left = from > 0;
        let right = to < chars.len();
        let used = width
            .saturating_add(usize::from(left))
            .saturating_add(usize::from(right));
        if used <= SEARCH_SNIPPET_CHARS
            && let Some(window) = chars.get(from..to)
        {
            let mut snippet = String::new();
            if left {
                snippet.push('…');
            }
            snippet.extend(window);
            if right {
                snippet.push('…');
            }
            return snippet;
        }
        width -= 1;
    }
    text.to_owned()
}
