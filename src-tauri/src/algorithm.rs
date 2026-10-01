//! Approved input -> ordered document structure -> Markdown. No model or source inference.
use crate::{cv, storage::{self, StorageError}};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, BTreeSet};

fn invalid() -> StorageError { StorageError { code: "invalid_content", message: "Check library fields, unique IDs, fact references, dates, and text limits." } }
fn database(_: sqlx::Error) -> StorageError { StorageError { code: "unavailable", message: "Application Content Library could not be saved or loaded. Check PostgreSQL and retry." } }
pub fn stale() -> StorageError { StorageError { code: "stale_library", message: "The library or accepted report changed. Reload Content Selection and reconfirm current information." } }

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Variant { pub text: String, pub approved: bool }

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fact {
    pub id: String, pub kind: String, pub title: String, pub company: String,
    pub location: String, pub category: String, pub start: Option<String>, pub end: Option<String>,
    pub ongoing: bool, pub tags: Vec<String>, pub approved: bool, pub conflict: bool,
    #[serde(default)]
    pub partial: bool,
    pub variants: BTreeMap<String, Variant>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Passage {
    pub id: String, pub kind: String, pub fact_ids: Vec<String>, pub tags: Vec<String>,
    pub partial: bool, pub variants: BTreeMap<String, Variant>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Library { pub facts: Vec<Fact>, pub passages: Vec<Passage> }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedLibrary { pub revision: i64, pub content: Library }

fn text(s: &str, max: usize) -> bool { s.len() <= max && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') }
fn identifier(s: &str) -> bool { !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') }
fn variants(v: &BTreeMap<String, Variant>) -> bool {
    v.iter().all(|(lang, v)| matches!(lang.as_str(), "en" | "de") && text(&v.text, 8000) && (!v.approved || !v.text.trim().is_empty()))
}
fn tags(v: &[String]) -> bool { v.len() <= 30 && v.iter().all(|s| !s.trim().is_empty() && text(s, 100)) }
pub fn validate(library: &Library) -> Result<(), StorageError> {
    if library.facts.len() > 100 || library.passages.len() > 300 { return Err(invalid()); }
    let mut ids = BTreeSet::new();
    for f in &library.facts {
        if !identifier(&f.id) || !ids.insert(&f.id) || !matches!(f.kind.as_str(), "name" | "contact" | "experience" | "education" | "project" | "achievement" | "skill" | "language" | "location" | "availability" | "work_authorization")
            || [&f.title, &f.company, &f.location, &f.category].iter().any(|s| !text(s, 500) || s.contains(['\n', '\r']))
            || !variants(&f.variants) || !tags(&f.tags) { return Err(invalid()); }
        if matches!(f.kind.as_str(), "experience" | "education" | "project") {
            if f.title.trim().is_empty() || (f.kind == "experience" && (f.company.trim().is_empty() || f.location.trim().is_empty())) { return Err(invalid()); }
            cv::validate_facts(&[cv::Fact { id: f.id.clone(), kind: "experience".into(), statement: f.title.clone(), start: f.start.clone(), end: f.end.clone(), ongoing: f.ongoing, reuse: false, replaces: vec![] }], "en")?;
        } else if f.start.is_some() || f.end.is_some() || f.ongoing { return Err(invalid()); }
        if f.kind == "skill" && !matches!(f.category.as_str(), "programming" | "frameworks" | "tools" | "methods" | "other") { return Err(invalid()); }
    }
    for p in &library.passages {
        if !identifier(&p.id) || !ids.insert(&p.id) || !matches!(p.kind.as_str(), "summary" | "bullet" | "body") || !variants(&p.variants) || !tags(&p.tags)
            || p.fact_ids.is_empty() || p.fact_ids.len() > 100 || p.fact_ids.iter().collect::<BTreeSet<_>>().len() != p.fact_ids.len()
            || p.fact_ids.iter().any(|id| !library.facts.iter().any(|f| &f.id == id)) { return Err(invalid()); }
    }
    Ok(())
}

/// Saving changes cannot approve them, including changes to tags and factual dependencies.
pub fn invalidate(previous: &Library, next: &mut Library) {
    let mut changed = BTreeSet::new();
    for f in &mut next.facts {
        let old = previous.facts.iter().find(|old| old.id == f.id);
        let mut comparable = f.clone();
        if let Some(old) = old { comparable.approved = old.approved; comparable.variants = old.variants.clone(); }
        let same = old.is_some_and(|old| *old == comparable);
        f.approved = same && old.unwrap().approved;
        if !same { changed.insert(f.id.clone()); }
        for (lang, v) in &mut f.variants {
            let prior = old.and_then(|o| o.variants.get(lang));
            v.approved = same && prior.is_some_and(|p| p.approved && p.text == v.text);
            if !prior.is_some_and(|p| p.text == v.text) { changed.insert(f.id.clone()); }
        }
        if old.is_some_and(|o| o.variants.keys().any(|k| !f.variants.contains_key(k))) { changed.insert(f.id.clone()); }
    }
    for p in &mut next.passages {
        let old = previous.passages.iter().find(|old| old.id == p.id);
        let same = old.is_some_and(|o| o.kind == p.kind && o.fact_ids == p.fact_ids && o.tags == p.tags && o.partial == p.partial)
            && !p.fact_ids.iter().any(|id| changed.contains(id));
        for (lang, v) in &mut p.variants {
            v.approved = same && old.and_then(|o| o.variants.get(lang)).is_some_and(|v0| v0.approved && v0.text == v.text);
        }
    }
}

pub async fn load(pool: &PgPool) -> Result<SavedLibrary, StorageError> {
    let row = sqlx::query("SELECT revision, content FROM application_content_library WHERE id = TRUE").fetch_one(pool).await.map_err(database)?;
    Ok(SavedLibrary { revision: row.get(0), content: serde_json::from_value(row.get(1)).map_err(|_| invalid())? })
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum LibraryRequest {
    Load,
    Save { revision: i64, content: Library },
    Approve { revision: i64, id: String, language: String, approved: bool },
}
pub async fn library(pool: &PgPool, request: LibraryRequest) -> Result<SavedLibrary, StorageError> {
    let mut saved = load(pool).await?;
    let revision = match request {
        LibraryRequest::Load => return Ok(saved),
        LibraryRequest::Save { revision, mut content } => {
            validate(&content)?;
            invalidate(&saved.content, &mut content);
            saved.content = content;
            revision
        }
        LibraryRequest::Approve { revision, id, language, approved } => {
            if !matches!(language.as_str(), "en" | "de") { return Err(invalid()); }
            if let Some(f) = saved.content.facts.iter_mut().find(|f| f.id == id) {
                if approved && f.conflict { return Err(invalid()); }
                f.approved = approved;
                f.variants.get_mut(&language).ok_or_else(invalid)?.approved = approved;
                if !approved {
                    for p in saved.content.passages.iter_mut().filter(|p| p.fact_ids.contains(&id)) {
                        for v in p.variants.values_mut() { v.approved = false; }
                    }
                }
            } else if let Some(p) = saved.content.passages.iter_mut().find(|p| p.id == id) {
                if approved && p.fact_ids.iter().any(|id| !saved.content.facts.iter().any(|f| &f.id == id && f.approved && !f.conflict)) { return Err(invalid()); }
                p.variants.get_mut(&language).ok_or_else(invalid)?.approved = approved;
            } else { return Err(invalid()); }
            revision
        }
    };
    if saved.revision != revision { return Err(stale()); }
    validate(&saved.content)?;
    saved.revision = sqlx::query_scalar("UPDATE application_content_library SET content = $1, revision = revision + 1 WHERE id = TRUE AND revision = $2 RETURNING revision")
        .bind(json!(saved.content)).bind(revision).fetch_optional(pool).await.map_err(database)?.ok_or_else(stale)?;
    Ok(saved)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selection {
    pub revision: i64, pub report_run_id: String, pub language: String,
    /// None = ranked defaults; Some = explicit ordered IDs (roles cannot be removed).
    pub ids: Option<Vec<String>>,
    pub current: BTreeMap<String, bool>,
    pub company: String, pub job_title: String, pub target_confirmed: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate { pub id: String, pub kind: String, pub text: String, pub score: i64, pub eligible: bool, pub reason: String }
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section { pub heading: String, pub paragraphs: Vec<String>, pub bullets: Vec<String> }
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Structure { pub kind: String, pub sections: Vec<Section>, pub content: String, pub blockers: Vec<String>, pub selected_ids: Vec<String> }
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview { pub candidates: Vec<Candidate>, pub documents: Vec<Structure>, pub warnings: Vec<String>, pub current: Vec<(String, String)>, pub uncovered: Vec<String> }

fn canonical(s: &str) -> String {
    // ponytail: small explicit synonym vocabulary; extend only with reviewed equivalents.
    storage::normalize_qualification(s).split_whitespace().map(|s| match s {
        "javascript" | "js" => "javascript", "typescript" | "ts" => "typescript",
        "testing" | "tests" | "testen" => "testing", "development" | "entwicklung" => "development",
        "automatisierung" | "automation" => "automation", _ => s,
    }).collect::<Vec<_>>().join(" ")
}
fn matches(tags: &[String], criterion: &Value) -> bool {
    let title = format!(" {} ", canonical(criterion["title"].as_str().unwrap_or_default()));
    tags.iter().any(|tag| title.contains(&format!(" {} ", canonical(tag))))
}
fn score(tags: &[String], criteria: &[Value]) -> i64 { criteria.iter().filter(|c| matches(tags, c)).map(|c| c["weight"].as_i64().unwrap_or(1)).sum() }
fn current(f: &Fact) -> bool { f.ongoing || matches!(f.kind.as_str(), "location" | "availability" | "work_authorization") }
fn wording<'a>(variants: &'a BTreeMap<String, Variant>, lang: &str) -> Option<&'a str> { variants.get(lang).filter(|v| v.approved && !v.text.trim().is_empty()).map(|v| v.text.as_str()) }
fn blocked(tags: &[String], criteria: &[Value], partial: bool) -> bool {
    criteria.iter().filter(|c| matches(tags, c)).any(|c| c["status"] == "conflicts" || c["qualification"]["verdict"] == "have_not"
        || (!partial && (c["qualification"]["verdict"] == "partially_have" || c["status"] == "partially_meets")))
}
fn escape(s: &str) -> String {
    s.chars().flat_map(|c| if "\\`*_{}[]<>()#+-.!|~>".contains(c) { vec!['\\', c] } else { vec![c] }).collect::<String>().replace('\n', " ")
}
fn section(heading: &str, paragraphs: Vec<String>, bullets: Vec<String>) -> Section { Section { heading: heading.into(), paragraphs, bullets } }
fn render(sections: &[Section]) -> String {
    sections.iter().map(|s| {
        let heading = if s.heading.is_empty() { String::new() } else { format!("## {}\n\n", escape(&s.heading)) };
        format!("{heading}{}{}", s.paragraphs.iter().map(|p| format!("{}\n\n", escape(p))).collect::<String>(), s.bullets.iter().map(|b| format!("- {}\n", escape(b))).collect::<String>())
    }).collect::<Vec<_>>().join("\n")
}

pub fn compose(saved: &SavedLibrary, selection: &Selection, report: &Value, known_conflicts: &[String]) -> Result<Preview, StorageError> {
    validate(&saved.content)?;
    if saved.revision != selection.revision { return Err(stale()); }
    if !matches!(selection.language.as_str(), "en" | "de") || !text(&selection.company, 500) || !text(&selection.job_title, 500)
        || selection.company.contains(['\n', '\r']) || selection.job_title.contains(['\n', '\r']) || selection.current.len() > 100 { return Err(invalid()); }
    let lib = &saved.content;
    let criteria = report["criteria"].as_array().cloned().unwrap_or_default();
    let lang = &selection.language;
    let de = lang == "de";
    let local = |en: &str, german: &str| if de { german.to_string() } else { en.to_string() };
    let mut candidates = Vec::new();
    let mut warnings = Vec::new();
    let mut eligible_facts = BTreeSet::new();
    let disputed = |texts: Vec<&str>| texts.iter().any(|t| !t.trim().is_empty() && known_conflicts.iter().any(|c| !c.trim().is_empty() && (t.contains(c.as_str()) || c.contains(*t))));
    for f in &lib.facts {
        let variant = wording(&f.variants, lang);
        let reason = if !f.approved { "Approve this Career Fact." }
            else if f.conflict || disputed(f.variants.values().map(|v| v.text.as_str()).chain([f.title.as_str(), f.company.as_str(), f.location.as_str(), f.start.as_deref().unwrap_or_default(), f.end.as_deref().unwrap_or_default()]).collect()) { "Resolve the known conflict before use." }
            else if variant.is_none() { "Add and approve the selected-language variant." }
            else if current(f) && selection.current.get(&f.id) != Some(&true) { "Reconfirm current information or omit it." }
            else if blocked(&f.tags, &criteria, f.partial) { "Conflicting, excluded, or partial qualification: use separately approved qualified wording." }
            else { "" };
        if reason.is_empty() { eligible_facts.insert(f.id.clone()); }
        candidates.push(Candidate { id: f.id.clone(), kind: f.kind.clone(), text: variant.unwrap_or(&f.title).into(), score: score(&f.tags, &criteria), eligible: reason.is_empty(), reason: reason.into() });
    }
    for p in &lib.passages {
        let variant = wording(&p.variants, lang);
        let reason = if variant.is_none() { "Add and approve wording and factual claims in the selected language." }
            else if p.fact_ids.iter().any(|id| !eligible_facts.contains(id)) { "Approve or reconfirm supporting facts and resolve conflicts." }
            else if disputed(vec![variant.unwrap()]) || blocked(&p.tags, &criteria, p.partial) { "Resolve conflicts or approve partial-qualification wording." }
            else { "" };
        candidates.push(Candidate { id: p.id.clone(), kind: p.kind.clone(), text: variant.unwrap_or_default().into(), score: score(&p.tags, &criteria), eligible: reason.is_empty(), reason: reason.into() });
    }
    candidates.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
    if let Some(ids) = &selection.ids {
        if ids.len() > 400 || ids.iter().collect::<BTreeSet<_>>().len() != ids.len() || ids.iter().any(|id| !candidates.iter().any(|c| &c.id == id)) { return Err(invalid()); }
        candidates.sort_by_key(|c| ids.iter().position(|id| id == &c.id).unwrap_or(usize::MAX));
    }
    let selected = |id: &str| selection.ids.as_ref().is_none_or(|ids| ids.iter().any(|i| i == id));
    let eligible = |id: &str| candidates.iter().any(|c| c.id == id && c.eligible);
    let chosen = |id: &str| eligible(id) && selected(id);
    let facts: Vec<_> = candidates.iter().filter(|c| chosen(&c.id)).filter_map(|c| lib.facts.iter().find(|f| f.id == c.id)).collect();
    let passages: Vec<_> = candidates.iter().filter(|c| chosen(&c.id)).filter_map(|c| lib.passages.iter().find(|p| p.id == c.id)).collect();
    let ftext = |f: &Fact| wording(&f.variants, lang).unwrap_or_default().to_string();
    let ptext = |p: &Passage| wording(&p.variants, lang).unwrap_or_default().to_string();
    let mut cv_ids = Vec::new();
    let mut sections = Vec::new();
    let mut cv_blockers = Vec::new();
    let name = facts.iter().find(|f| f.kind == "name");
    let contacts: Vec<_> = facts.iter().filter(|f| f.kind == "contact").collect();
    if name.is_none() { cv_blockers.push("Add and approve your name.".into()); }
    if contacts.is_empty() { cv_blockers.push("Add and approve at least one contact channel.".into()); }
    let mut header = Vec::new();
    for kind in ["name", "contact", "location", "availability", "work_authorization"] {
        for f in facts.iter().filter(|f| f.kind == kind) { header.push(ftext(f)); cv_ids.push(f.id.clone()); }
    }
    sections.push(section("", header, vec![]));
    if let Some(p) = passages.iter().find(|p| p.kind == "summary") {
        sections.push(section(&local("Summary", "Profil"), vec![ptext(p)], vec![])); cv_ids.push(p.id.clone());
    }
    let mut skills: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in facts.iter().filter(|f| f.kind == "skill") {
        let category = match f.category.as_str() {
            "programming" => local("Programming languages", "Programmiersprachen"),
            "frameworks" => local("Frameworks", "Frameworks"), "tools" => local("Tools", "Werkzeuge"),
            "methods" => local("Methods", "Methoden"), _ => local("Other skills", "Weitere Kenntnisse"),
        };
        skills.entry(category).or_default().push(ftext(f)); cv_ids.push(f.id.clone());
    }
    if !skills.is_empty() { sections.push(section(&local("Skills", "Kenntnisse"), skills.into_iter().map(|(k, v)| format!("{k}: {}", v.join(", "))).collect(), vec![])); }
    let mut entry_count = 0;
    let mut periods = Vec::new();
    for (kind, heading) in [("experience", local("Professional Experience", "Berufserfahrung")), ("education", local("Education", "Ausbildung")), ("project", local("Projects", "Projekte"))] {
        let mut entries: Vec<_> = lib.facts.iter().filter(|f| f.kind == kind && eligible(&f.id) && (kind == "experience" || selected(&f.id))).collect();
        entries.sort_by(|a, b| b.ongoing.cmp(&a.ongoing).then(b.end.cmp(&a.end)).then(b.start.cmp(&a.start)).then(a.id.cmp(&b.id)));
        if !entries.is_empty() { sections.push(section(&heading, vec![], vec![])); }
        for f in entries {
            entry_count += 1; cv_ids.push(f.id.clone());
            let end = f.end.clone().unwrap_or_else(|| local("Present", "Heute"));
            let mut paragraphs = vec![format!("{} — {} — {}", ftext(f), f.company, f.location), format!("{} – {end}", f.start.as_deref().unwrap())];
            paragraphs.retain(|p| !p.trim().is_empty());
            let bullets: Vec<_> = passages.iter().filter(|p| p.kind == "bullet" && p.fact_ids.contains(&f.id) && score(&p.tags, &criteria) > 0).take(4).map(|p| { cv_ids.push(p.id.clone()); ptext(p) }).collect();
            sections.push(section("", paragraphs, bullets));
            if kind == "experience" { periods.push(cv::Period { fact_id: Some(f.id.clone()), start: f.start.clone().unwrap(), end: f.end.clone(), ongoing: f.ongoing, relevant: false, excerpt: f.title.clone() }); }
        }
    }
    if entry_count == 0 { cv_blockers.push("Add and approve an experience, education, or project entry.".into()); }
    let languages: Vec<_> = facts.iter().filter(|f| f.kind == "language").map(|f| { cv_ids.push(f.id.clone()); ftext(f) }).collect();
    if !languages.is_empty() { sections.push(section(&local("Languages", "Sprachen"), languages, vec![])); }
    let now = cv::current_month();
    let timeline = cv::timeline(&periods, now)?;
    warnings.extend(timeline.gaps.iter().map(|gap| format!("Work-history gap: {gap}. Add an approved explanation if appropriate.")));
    for (i, a) in periods.iter().enumerate() {
        for b in &periods[i + 1..] {
            if a.start <= b.end.as_deref().unwrap_or("9999-12").to_string() && b.start <= a.end.as_deref().unwrap_or("9999-12").to_string() {
                warnings.push(format!("Overlapping roles: {} / {}. Verify the dates; no duration claim is inferred.", a.excerpt, b.excerpt));
            }
        }
    }
    let mut letter_blockers = Vec::new();
    if !selection.target_confirmed || selection.company.trim().is_empty() || selection.job_title.trim().is_empty() { letter_blockers.push("Confirm the company and job title for this request.".into()); }
    let mut body = Vec::new();
    let mut body_keys = BTreeSet::new();
    let mut letter_ids = Vec::new();
    for p in passages.iter().filter(|p| p.kind == "body") {
        let text = ptext(p);
        if body_keys.insert(storage::normalize_qualification(&text)) { body.push(text); letter_ids.push(p.id.clone()); }
        if body.len() == 2 { break; }
    }
    if body.len() != 2 { letter_blockers.push("Add and approve two distinct evidence-based body passages in the selected language.".into()); }
    let mut letter = vec![section("", vec![local("Dear Hiring Team,", "Sehr geehrte Damen und Herren,"), if de { format!("hiermit bewerbe ich mich als {} bei {}.", selection.job_title, selection.company) } else { format!("I am applying for the {} position at {}.", selection.job_title, selection.company) }], vec![])];
    letter.push(section("", body, vec![]));
    let mut closing = vec![local("Thank you for considering my application.", "Vielen Dank für die Berücksichtigung meiner Bewerbung."), local("Kind regards,", "Mit freundlichen Grüßen")];
    if let Some(f) = name { closing.push(ftext(f)); letter_ids.push(f.id.clone()); }
    letter.push(section("", closing, vec![]));
    let used: BTreeSet<_> = cv_ids.iter().chain(&letter_ids).collect();
    let uncovered = criteria.iter().filter(|c| !lib.facts.iter().any(|f| used.contains(&f.id) && matches(&f.tags, c)) && !lib.passages.iter().any(|p| used.contains(&p.id) && matches(&p.tags, c)))
        .filter_map(|c| c["title"].as_str().map(str::to_string)).collect();
    Ok(Preview { candidates, warnings, uncovered, current: lib.facts.iter().filter(|f| f.approved && current(f)).map(|f| (f.id.clone(), f.title.clone())).collect(), documents: vec![
        Structure { kind: "cv".into(), content: render(&sections), sections, blockers: cv_blockers, selected_ids: cv_ids },
        Structure { kind: "cover_letter".into(), content: render(&letter), sections: letter, blockers: letter_blockers, selected_ids: letter_ids },
    ] })
}

pub async fn preview(pool: &PgPool, evaluation_id: &str, selection: &Selection) -> Result<(SavedLibrary, storage::Evaluation, Preview, i64), StorageError> {
    let evaluation = storage::load_evaluation(pool, evaluation_id).await?;
    if evaluation.lifecycle != "accepted" || evaluation.report_run_id.as_deref() != Some(&selection.report_run_id) { return Err(stale()); }
    let saved = load(pool).await?;
    let workspace = cv::load(pool, evaluation_id).await?;
    let mut conflicts = workspace.review.iter().flat_map(|r| &r.findings).filter(|f| f.category == "conflict").flat_map(|f| [f.excerpt.clone(), f.related_text.clone()]).collect::<Vec<_>>();
    conflicts.extend(evaluation.accepted_report.iter().flat_map(|r| r["criteria"].as_array()).flatten().filter(|c| c["status"] == "conflicts")
        .flat_map(|c| c["evidence"].as_array()).flatten().filter_map(|e| e["excerpt"].as_str().map(str::to_string)));
    let preview = compose(&saved, selection, evaluation.accepted_report.as_ref().ok_or_else(invalid)?, &conflicts)?;
    Ok((saved, evaluation, preview, workspace.revision))
}

pub async fn generate(pool: &PgPool, request: &storage::GenerateDocumentsRequest, kinds: &[String]) -> Result<Vec<storage::GeneratedDocument>, StorageError> {
    let started = std::time::Instant::now();
    let selection = request.selection.as_ref().ok_or_else(invalid)?;
    let (saved, evaluation, preview, cv_revision) = preview(pool, &request.evaluation_id, selection).await?;
    if preview.current.iter().any(|(id, _)| !selection.current.contains_key(id)) { return Err(StorageError { code: "reconfirmation_required", message: "Confirm or omit each item in the current-information checklist before generation." }); }
    let documents: Vec<_> = preview.documents.iter().filter(|d| kinds.contains(&d.kind) && d.blockers.is_empty()).map(|d| storage::GeneratedDocumentInput { kind: d.kind.clone(), content: d.content.clone() }).collect();
    if documents.is_empty() { return Err(StorageError { code: "insufficient_content", message: "Required approved content is missing. Review the document blockers in Content Selection." }); }
    let actual: Vec<_> = documents.iter().map(|d| d.kind.clone()).collect();
    storage::persist_generated_documents(pool, &request.evaluation_id, documents, request.replace_existing, storage::DocumentGeneration {
        prompt: json!({"method":"algorithm", "version":"documents.algorithm.v1", "reportRunId":evaluation.report_run_id, "library":saved, "contentSelection":selection, "structures":preview.documents.iter().filter(|d| actual.contains(&d.kind)).collect::<Vec<_>>()}).to_string(),
        model: "jobfinder.algorithm".into(), effort: "approved-content".into(), duration_ms: started.elapsed().as_millis() as i64,
        method: storage::GenerationMethod::Algorithm, expected_cv_revision: Some(cv_revision),
        report_run_id: evaluation.report_run_id, cv_workspace: None, library_revision: Some(saved.revision),
        expected_documents: evaluation.documents.iter().filter(|d| actual.contains(&d.kind)).map(|d| (d.kind.clone(), d.updated_at.clone())).collect(),
        prompt_build_ms: started.elapsed().as_millis() as i64, model_run_ms: 0, normalization_ms: 0,
    }).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fixture() -> (SavedLibrary, Selection, Value) {
        let fact = |id: &str, kind: &str, wording: &str| Fact {
            id: id.into(), kind: kind.into(), title: wording.into(), company: String::new(), location: String::new(), category: String::new(),
            start: None, end: None, ongoing: false, tags: vec![], approved: true, conflict: false, partial: false,
            variants: BTreeMap::from([("en".into(), Variant { text: wording.into(), approved: true })]),
        };
        let mut role = fact("role", "experience", "Software Engineer");
        role.company = "Acme".into(); role.location = "Berlin".into(); role.start = Some("2020-01".into()); role.end = Some("2022-12".into());
        let passage = |id: &str, kind: &str, text: &str| Passage { id: id.into(), kind: kind.into(), fact_ids: vec!["role".into()], tags: vec!["JS".into()], partial: false,
            variants: BTreeMap::from([("en".into(), Variant { text: text.into(), approved: true })]) };
        (SavedLibrary { revision: 1, content: Library {
            facts: vec![fact("name", "name", "Alex Example"), fact("email", "contact", "alex@example.com"), role],
            passages: vec![passage("body-a", "body", "I implemented JavaScript regression tests."), passage("body-b", "body", "I maintained a JavaScript API integration."), passage("bullet", "bullet", "Implemented JavaScript regression tests.")],
        } }, Selection { revision: 1, report_run_id: "1".into(), language: "en".into(), company: "Example GmbH".into(), job_title: "Engineer".into(), target_confirmed: true, ..Default::default() },
        json!({"criteria":[{"title":"JavaScript", "weight":100, "status":"meets"}]}))
    }

    #[test]
    fn deterministic_composition_preserves_history_reading_order_and_separate_blockers() {
        let (mut library, mut selection, report) = fixture();
        let mut older = library.content.facts[2].clone(); older.id = "older".into(); older.start = Some("2010-01".into()); older.end = Some("2011-12".into()); older.company = "Old Co".into();
        library.content.facts.push(older);
        let first = compose(&library, &selection, &report, &[]).unwrap();
        // Optional fixture for the real Chromium/PDF text-extraction acceptance check.
        if let Ok(path) = std::env::var("JOBFINDER_EXPORT_FIXTURE") {
            std::fs::write(path, serde_json::to_vec(&first.documents).unwrap()).unwrap();
        }
        assert_eq!(json!(first), json!(compose(&library, &selection, &report, &[]).unwrap()));
        let cv = &first.documents[0];
        assert!(cv.blockers.is_empty()); assert!(first.documents[1].blockers.is_empty());
        let positions: Vec<_> = ["Alex Example", "alex@example", "Professional Experience", "Acme", "2020", "regression", "Old Co"].iter().map(|s| cv.content.find(s).unwrap()).collect();
        assert!(positions.windows(2).all(|p| p[0] < p[1]));
        assert!(!cv.content.contains('|')); assert!(!cv.content.contains("years"));
        assert!(first.warnings.iter().any(|w| w.contains("gap")));
        selection.ids = Some(vec!["name".into(), "email".into()]);
        let selected = compose(&library, &selection, &report, &[]).unwrap();
        assert!(selected.documents[0].content.contains("Old Co"));
        assert!(selected.documents[0].blockers.is_empty());
        assert_eq!(selected.documents[1].blockers.len(), 1);
        selection.ids = None; selection.language = "de".into();
        let german = compose(&library, &selection, &report, &[]).unwrap();
        assert!(!german.documents[0].blockers.is_empty());
        assert!(german.candidates.iter().all(|c| !c.eligible));
        assert!(german.documents[1].content.contains("Sehr geehrte"));
    }

    #[test]
    fn changes_invalidate_affected_approvals_and_cannot_self_approve() {
        let (library, _, _) = fixture();
        let mut next = library.content.clone();
        next.facts[2].company = "Changed company".into();
        invalidate(&library.content, &mut next);
        assert!(!next.facts[2].approved); assert!(next.facts[0].approved);
        assert!(next.passages.iter().all(|p| !p.variants["en"].approved));
        let mut next = library.content.clone();
        next.passages[0].variants.get_mut("en").unwrap().text = "I led 50 people.".into();
        invalidate(&library.content, &mut next);
        assert!(!next.passages[0].variants["en"].approved); assert!(next.passages[1].variants["en"].approved);
        let mut next = library.content.clone();
        next.facts[2].variants.get_mut("en").unwrap().text = "Senior engineer".into();
        invalidate(&library.content, &mut next);
        assert!(!next.facts[2].variants["en"].approved);
        assert!(next.passages.iter().all(|p| !p.variants["en"].approved));
        let mut untrusted = library.content.clone();
        invalidate(&Library::default(), &mut untrusted);
        assert!(untrusted.facts.iter().all(|f| !f.approved));
        assert!(untrusted.passages.iter().all(|p| !p.variants["en"].approved));
    }

    #[test]
    fn conflicts_partial_wording_current_information_and_duplicate_bodies_fail_closed() {
        let (mut library, mut selection, mut report) = fixture();
        library.content.facts[2].ongoing = true; library.content.facts[2].end = None;
        assert!(!compose(&library, &selection, &report, &[]).unwrap().documents[0].blockers.is_empty());
        selection.current.insert("role".into(), true);
        assert!(compose(&library, &selection, &report, &[]).unwrap().documents[0].blockers.is_empty());
        report["criteria"][0]["qualification"] = json!({"verdict":"partially_have"});
        assert!(compose(&library, &selection, &report, &[]).unwrap().candidates.iter().filter(|c| c.kind == "body").all(|c| !c.eligible));
        library.content.passages[0].partial = true;
        library.content.passages[0].variants.get_mut("en").unwrap().text = "I have limited experience implementing JavaScript tests.".into();
        let partial = compose(&library, &selection, &report, &[]).unwrap();
        assert!(partial.candidates.iter().find(|c| c.id == "body-a").unwrap().eligible);
        assert!(partial.documents[1].content.contains("limited experience"));
        report["criteria"][0]["qualification"] = json!({"verdict":"have_not"});
        assert!(compose(&library, &selection, &report, &[]).unwrap().uncovered.contains(&"JavaScript".into()));
        report["criteria"][0]["qualification"] = Value::Null;
        library.content.passages[1].variants = library.content.passages[0].variants.clone();
        assert!(!compose(&library, &selection, &report, &[]).unwrap().documents[1].blockers.is_empty());
        let conflict = compose(&library, &selection, &report, &["Software Engineer".into()]).unwrap();
        assert!(conflict.candidates.iter().find(|c| c.id == "role").unwrap().reason.contains("conflict"));
        for excerpt in ["Acme", "Berlin", "2020-01"] {
            let conflict = compose(&library, &selection, &report, &[excerpt.into()]).unwrap();
            assert!(!conflict.candidates.iter().find(|c| c.id == "role").unwrap().eligible);
            assert!(!conflict.candidates.iter().find(|c| c.id == "body-a").unwrap().eligible);
        }
        selection.current.insert("role".into(), false);
        assert!(!compose(&library, &selection, &report, &[]).unwrap().documents[0].content.contains("Acme"));
    }

    #[test]
    fn dates_references_limits_and_markdown_are_validated() {
        let (mut library, selection, report) = fixture();
        library.content.facts[2].start = Some("2023-01".into());
        assert!(compose(&library, &selection, &report, &[]).is_err());
        library.content.facts[2].start = Some("2020-01".into());
        library.content.passages[0].fact_ids.push("missing".into());
        assert!(validate(&library.content).is_err());
        library.content.passages[0].fact_ids.pop();
        library.content.passages[0].variants.get_mut("en").unwrap().text = "<img src=x>\n## Fake section | hidden".into();
        let result = compose(&library, &selection, &report, &[]).unwrap();
        assert!(result.documents[1].content.contains("\\<img"));
        assert!(!result.documents[1].content.contains("\n## Fake section"));
    }

    #[test]
    fn approved_german_skill_wording_uses_localized_categories() {
        let (mut library, mut selection, report) = fixture();
        let mut skill = library.content.facts[0].clone();
        skill.id = "skill".into(); skill.kind = "skill".into(); skill.category = "programming".into();
        skill.variants = BTreeMap::from([("de".into(), Variant { text: "Rust".into(), approved: true })]);
        library.content.facts.push(skill);
        selection.language = "de".into();
        let preview = compose(&library, &selection, &report, &[]).unwrap();
        assert!(preview.documents[0].content.contains("Programmiersprachen: Rust"));
        assert!(!preview.documents[0].content.contains("Programming languages"));
    }
}
