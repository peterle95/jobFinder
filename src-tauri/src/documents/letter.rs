//! The letter is rendered from in-memory wording sources. Only the
//! older explanation projection crosses the storage/UI boundary.
use super::*;
use technologies::MatchedTechnology;

mod facts;

const EVIDENCE_PARAGRAPHS: usize = 4;
const LINES_PER_PARAGRAPH: usize = 3;
const BODY_WORD_LIMIT: usize = 400;

#[derive(Debug)]
pub(super) enum Slot {
    Role(String),
    Company(String),
    Date(NaiveDate),
    Cv {
        value: String,
        #[cfg_attr(not(test), allow(dead_code))]
        line: String,
    },
    Description(String),
    Technologies(Vec<MatchedTechnology>),
    // The anchor and matched requirement are already the first evidence line
    // and its requirement. The label itself comes from the approved vocabulary.
    Concept {
        #[cfg_attr(not(test), allow(dead_code))]
        key: &'static str,
        label: &'static str,
    },
}

impl Slot {
    fn render(&self, language: DocumentLanguage) -> String {
        match self {
            Self::Role(value)
            | Self::Company(value)
            | Self::Cv { value, .. }
            | Self::Description(value) => value.clone(),
            Self::Date(date) => date
                .format(if language == DocumentLanguage::German {
                    "%d.%m.%Y"
                } else {
                    "%-d %B %Y"
                })
                .to_string(),
            Self::Technologies(matches) => join_inline(
                &matches.iter().map(|item| item.name).collect::<Vec<_>>(),
                if language == DocumentLanguage::German {
                    "und"
                } else {
                    "and"
                },
            ),
            Self::Concept { label, .. } => (*label).into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum TemplateId {
    Name,
    Date,
    Recipient,
    Subject,
    NeutralSubject,
    Salutation,
    RoleCompanyOpening,
    RoleOpening,
    CompanyOpening,
    NeutralOpening,
    CompanyDescription,
    CompanyExcerpt,
    CurrentJob,
    MostRecentJob,
    CompletedDegree { uses_an: bool },
    Technologies,
    Topic(usize),
    EvidenceSubject,
    JobLead,
    RoleMatchedJobLead,
    RoleMatchedNeutralLead,
    CompanyMotivation,
    Interview,
    Thanks,
    SignOff,
    Enclosure,
}

impl TemplateId {
    fn pattern(self, language: DocumentLanguage) -> &'static str {
        if language == DocumentLanguage::German {
            return self.german_pattern();
        }
        match self {
            Self::Name | Self::Date | Self::Recipient => "{}",
            Self::Subject => "**Application for {}**",
            Self::NeutralSubject => "**Application for the advertised position**",
            Self::Salutation => "Dear Hiring Manager,",
            Self::RoleCompanyOpening => "I am applying for the {} position at {}.",
            Self::RoleOpening => "I am applying for the {} position.",
            Self::CompanyOpening => "I am applying for a position at {}.",
            Self::NeutralOpening => "I am applying for the advertised position.",
            Self::CompanyDescription => "{} {}.",
            Self::CompanyExcerpt => unreachable!("only German letters offer posting excerpts"),
            Self::CurrentJob => "I currently work as {} at {}.",
            Self::MostRecentJob => "Most recently, I worked as {} at {}.",
            Self::CompletedDegree { uses_an: true } => "I completed an {} at {}.",
            Self::CompletedDegree { .. } => "I completed a {} at {}.",
            Self::Technologies => "Your focus on {} matches my experience.",
            Self::Topic(0) => "My strongest match is in {}.",
            Self::Topic(1) => "My experience also fits {}.",
            Self::Topic(2) => "A third match is {}.",
            Self::Topic(_) => "Finally, my experience fits {}.",
            Self::EvidenceSubject => "I",
            Self::JobLead => "As {} at {} ({}), I",
            Self::RoleMatchedJobLead => "As {} at {}, among other things I:",
            Self::RoleMatchedNeutralLead => "Among other things I:",
            Self::CompanyMotivation => "I would like to bring this experience to {}.",
            Self::Interview => {
                "I would welcome the opportunity to discuss my application in an interview."
            }
            Self::Thanks => "Thank you for considering my application.",
            Self::SignOff => "Yours faithfully",
            Self::Enclosure => "Enclosure: CV",
        }
    }

    fn german_pattern(self) -> &'static str {
        match self {
            Self::Name | Self::Date | Self::Recipient => "{}",
            Self::Subject => "**Bewerbung als {}**",
            Self::NeutralSubject => "**Bewerbung um die ausgeschriebene Stelle**",
            Self::Salutation => "Sehr geehrte Damen und Herren,",
            Self::RoleCompanyOpening => "ich bewerbe mich bei {} als {}.",
            Self::RoleOpening => "ich bewerbe mich als {}.",
            Self::CompanyOpening => "ich bewerbe mich bei {} um die ausgeschriebene Stelle.",
            Self::NeutralOpening => "ich bewerbe mich um die ausgeschriebene Stelle.",
            Self::CompanyDescription => "{} {}.",
            Self::CompanyExcerpt => "In Ihrer Stellenanzeige heißt es: „{}“",
            Self::CurrentJob => "Meine aktuelle Tätigkeit: {} ({}).",
            Self::MostRecentJob => "Zuletzt war ich als {} bei {} tätig.",
            Self::CompletedDegree { .. } => "Mein höchster Studienabschluss: {} ({}).",
            Self::Technologies => "In meinem Lebenslauf finden Sie {}.",
            Self::Topic(0) => "Am deutlichsten passt meine Erfahrung im Bereich {}.",
            Self::Topic(1) => "Meine Erfahrung passt ebenso im Bereich {}.",
            Self::Topic(2) => "Außerdem passt meine Erfahrung im Bereich {}.",
            Self::Topic(_) => "Schließlich passt meine Erfahrung im Bereich {}.",
            Self::EvidenceSubject => "",
            Self::JobLead => "Aus meiner Tätigkeit ({} · {} · {}):",
            Self::RoleMatchedJobLead => "Als {} bei {} habe ich unter anderem:",
            Self::RoleMatchedNeutralLead => "Unter anderem:",
            Self::CompanyMotivation => "Diese Erfahrung möchte ich gern bei {} einbringen.",
            Self::Interview => {
                "Über die Gelegenheit zu einem persönlichen Gespräch freue ich mich."
            }
            Self::Thanks => unreachable!("the German letter has no thanks template"),
            Self::SignOff => "Mit freundlichen Grüßen",
            Self::Enclosure => "Anlagen",
        }
    }
}

#[derive(Debug)]
pub(super) struct Template {
    pub(super) id: TemplateId,
    pub(super) language: DocumentLanguage,
    pub(super) slots: Vec<Slot>,
    /// An explicit factual status that may be on a different CV line from its values.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) support: Option<String>,
}

impl Template {
    pub(super) fn render(&self) -> String {
        let mut pieces = self.id.pattern(self.language).split("{}");
        let mut text = pieces.next().unwrap_or_default().to_owned();
        for slot in &self.slots {
            let value = slot.render(self.language);
            if matches!(self.id, TemplateId::Recipient) {
                text.push_str(&paragraph_start(&value));
            } else {
                text.push_str(&value);
            }
            text.push_str(pieces.next().expect("one placeholder per slot"));
        }
        assert!(pieces.next().is_none(), "missing template slot");
        text
    }
}

fn template(language: DocumentLanguage, id: TemplateId, slots: impl Into<Vec<Slot>>) -> Template {
    Template {
        id,
        language,
        slots: slots.into(),
        support: None,
    }
}

#[derive(Debug)]
pub(super) struct EvidenceParagraph {
    pub(super) topic: Option<Template>,
    pub(super) lead: Template,
    pub(super) lines: Vec<LetterLine>,
}

impl EvidenceParagraph {
    pub(super) fn render(&self) -> String {
        let text = if self.lead.language == DocumentLanguage::German {
            self.lines
                .iter()
                .map(|line| line.text.strip_suffix('.').unwrap_or(&line.text))
                .collect::<Vec<_>>()
                .join("; ")
        } else {
            join_inline(
                &self
                    .lines
                    .iter()
                    .map(|line| inline(&line.text))
                    .collect::<Vec<_>>(),
                "and",
            )
        };
        let topic = self
            .topic
            .as_ref()
            .map_or_else(String::new, |topic| format!("{} ", topic.render()));
        let end = if text.ends_with(['!', '?', '.']) {
            ""
        } else {
            "."
        };
        let lead = self.lead.render();
        let separator = if lead.is_empty() { "" } else { " " };
        format!("{topic}{lead}{separator}{text}{end}")
    }
}

/// The profile block with the company-motivation sentence appended as its
/// own paragraph. The sentence is shown only when the profile or the
/// evidence is non-empty, and is separated from a non-empty profile by a
/// blank line. `render_motivation` runs only when the sentence is shown,
/// so callers that verify the template (the Scorecard) verify exactly
/// what is rendered.
pub(crate) fn motivation_block(
    profile: &[String],
    evidence_is_empty: bool,
    motivation: Option<&Template>,
    render_motivation: impl FnOnce(&Template) -> String,
) -> String {
    let mut block = profile.join("\n");
    if let Some(template) = motivation.filter(|_| !profile.is_empty() || !evidence_is_empty) {
        if !block.is_empty() {
            block.push_str("\n\n");
        }
        block.push_str(&render_motivation(template));
    }
    block
}

pub(crate) struct Letter {
    pub(super) header: Vec<Template>,
    pub(super) salutation: Template,
    pub(super) opening: Vec<Template>,
    pub(super) evidence: Vec<EvidenceParagraph>,
    /// Profile fallback: original Markdown lines, including paragraph breaks.
    pub(super) profile: Vec<String>,
    pub(super) motivation: Option<Template>,
    pub(super) closing: Vec<Template>,
    pub(super) prepared: super::prepared::Selection,
    warnings: Vec<String>,
    pub(super) signature: Vec<Template>,
    dropped: usize,
}

impl Letter {
    pub(super) fn render(&self) -> String {
        let blocks = self
            .header
            .iter()
            .map(Template::render)
            .chain([self.salutation.render(), self.render_body()])
            .chain(self.signature.iter().map(Template::render))
            .collect::<Vec<_>>();
        format!("{}\n", blocks.join("\n\n"))
    }

    pub(super) fn render_body(&self) -> String {
        fn sentences(templates: &[Template]) -> String {
            templates
                .iter()
                .map(Template::render)
                .collect::<Vec<_>>()
                .join(" ")
        }
        let mut motivation = motivation_block(
            &self.profile,
            self.evidence.is_empty(),
            self.motivation.as_ref(),
            Template::render,
        );
        if let Some(paragraph) = &self.prepared.motivation {
            motivation.clone_from(&paragraph.text);
        }
        std::iter::once(sentences(&self.opening))
            .chain(self.evidence.iter().map(EvidenceParagraph::render))
            .chain([motivation])
            .chain(
                self.prepared
                    .closing
                    .iter()
                    .map(|paragraph| paragraph.text.clone()),
            )
            .chain([sentences(&self.closing)])
            .filter(|block| !block.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub(super) fn explanation(&self) -> LetterEvidence {
        let lines: Vec<_> = self
            .evidence
            .iter()
            .flat_map(|p| p.lines.iter().cloned())
            .collect();
        let mut technologies = Vec::new();
        let mut form = "neutral";
        for slot in self.opening.iter().flat_map(|sentence| &sentence.slots) {
            match slot {
                Slot::Technologies(matches) => {
                    technologies = matches.iter().map(|item| item.name.to_owned()).collect();
                }
                Slot::Description(focus) => {
                    // Retain the old display's meaning, without selecting a
                    // quote just because it resembles the Company Description.
                    // Role-matched lines are not requirement evidence, so they
                    // cannot make the letter a company match either.
                    let phrase = meaningful_tokens(focus);
                    form = if lines
                        .iter()
                        .filter(|line| line.matched == MatchedKind::Requirement)
                        .any(|line| {
                            meaningful_tokens(&line.text)
                                .keys
                                .intersection(&phrase.keys)
                                .count()
                                >= COMPANY_MATCH_TOKENS
                        }) {
                        "company_match"
                    } else {
                        "company"
                    };
                }
                _ => {}
            }
        }
        LetterEvidence {
            form,
            lines,
            dropped: self.dropped,
            technologies,
            prepared_paragraphs: self
                .prepared
                .motivation
                .iter()
                .chain(&self.prepared.closing)
                .cloned()
                .collect(),
            warnings: self.warnings.clone(),
        }
    }
}

pub(super) fn compose(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    request: &Request<'_>,
    technologies: &[MatchedTechnology],
    language: DocumentLanguage,
    prepared: super::prepared::Selection,
    warnings: Vec<String>,
) -> Letter {
    use TemplateId::*;
    let german = language == DocumentLanguage::German;
    let template = |id, slots: Vec<Slot>| template(language, id, slots);
    let name = cv.name();
    let company = present(request.company);
    let role = present(request.role);
    let company_slot = |company: &str| Slot::Company(company.into());
    let role_slot = |role: &str| Slot::Role(role.into());
    let cv_name = |(value, line): (&str, &str)| template(Name, vec![cv_slot(value, line)]);
    let mut header: Vec<_> = name.map(cv_name).into_iter().collect();
    header.push(template(Date, vec![Slot::Date(request.letter_date)]));
    header.extend(company.map(|company| template(Recipient, vec![company_slot(company)])));
    header.push(role.map_or_else(
        || template(NeutralSubject, vec![]),
        |role| template(Subject, vec![role_slot(role)]),
    ));
    let mut opening = vec![match (role, company) {
        (Some(role), Some(company)) if german => template(
            RoleCompanyOpening,
            vec![company_slot(company), role_slot(role)],
        ),
        (Some(role), Some(company)) => template(
            RoleCompanyOpening,
            vec![role_slot(role), company_slot(company)],
        ),
        (Some(role), None) => template(RoleOpening, vec![role_slot(role)]),
        (None, Some(company)) => template(CompanyOpening, vec![company_slot(company)]),
        (None, None) => template(NeutralOpening, vec![]),
    }];
    if let Some(focus) = present(request.focus) {
        if request.source == Some(crate::company::GERMAN_EXCERPT_SOURCE) {
            if german
                && crate::company::from_posting(request.posting)
                    .german_excerpt
                    .as_deref()
                    == Some(focus)
            {
                opening.push(template(
                    CompanyExcerpt,
                    vec![Slot::Description(focus.into())],
                ));
            }
        } else if let Some(company) = company.filter(|_| !german || german_description(focus)) {
            let focus = focus.strip_suffix('.').unwrap_or(focus);
            opening.push(template(
                CompanyDescription,
                vec![company_slot(company), Slot::Description(focus.into())],
            ));
        }
    }
    if let Some((role, marker)) = facts::current_job(cv, german) {
        opening.push(Template {
            support: Some(marker.into()),
            ..template(CurrentJob, role.slots().into())
        });
    } else if let Some((role, period_line)) = facts::most_recent_job(cv, german) {
        opening.push(Template {
            support: Some(period_line.into()),
            ..template(MostRecentJob, role.slots().into())
        });
    }
    if let Some(degree) = facts::highest_completed_degree(cv, german, request.letter_date) {
        opening.push(Template {
            support: Some(degree.status_line.into()),
            ..template(
                CompletedDegree {
                    uses_an: degree.uses_an,
                },
                degree.slots().into(),
            )
        });
    }
    if !technologies.is_empty() {
        opening.push(template(
            Technologies,
            vec![Slot::Technologies(technologies.to_vec())],
        ));
    }
    let mut signature = vec![template(SignOff, vec![])];
    signature.extend(name.map(cv_name));
    signature.push(template(Enclosure, vec![]));
    let profile = profile(cv);
    let evidence = select_evidence(cv, requirements, matcher, &profile, language, role);
    let mut closing = vec![template(Interview, vec![])];
    if !german {
        closing.push(template(Thanks, vec![]));
    }
    let mut letter = Letter {
        header,
        salutation: template(Salutation, vec![]),
        opening,
        evidence,
        profile,
        motivation: company.map(|company| template(CompanyMotivation, vec![company_slot(company)])),
        closing,
        prepared,
        warnings,
        signature,
        dropped: 0,
    };
    fn word_count(text: &str) -> usize {
        text.split_whitespace()
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .count()
    }
    let fixed_words: usize = letter
        .opening
        .iter()
        .chain(&letter.closing)
        .map(|template| word_count(&template.render()))
        .sum();
    // A paragraph that cannot fit even without evidence or the other slot
    // must fall back before it can displace otherwise fitting text.
    for paragraph in [
        &mut letter.prepared.motivation,
        &mut letter.prepared.closing,
    ] {
        if paragraph
            .as_ref()
            .is_some_and(|paragraph| fixed_words + word_count(&paragraph.text) > BODY_WORD_LIMIT)
        {
            *paragraph = None;
        }
    }
    if let (Some(motivation), Some(closing)) =
        (&letter.prepared.motivation, &letter.prepared.closing)
    {
        let motivation_words = word_count(&motivation.text);
        let closing_words = word_count(&closing.text);
        if fixed_words + motivation_words + closing_words > BODY_WORD_LIMIT {
            if motivation_words >= closing_words {
                letter.prepared.motivation = None;
            } else {
                letter.prepared.closing = None;
            }
        }
    }
    // Preserve whole CV lines. Remove third lines, then seconds, from the
    // last paragraph backwards. If needed, drop whole paragraphs last.
    while word_count(&letter.render_body()) > BODY_WORD_LIMIT {
        if let Some(paragraph) = (2..=LINES_PER_PARAGRAPH)
            .rev()
            .find_map(|size| letter.evidence.iter().rposition(|p| p.lines.len() == size))
        {
            letter.evidence[paragraph].lines.pop();
        } else if letter.evidence.pop().is_none() {
            // Never clip or rewrite an applicant's wording.
            if letter.prepared.closing.take().is_some()
                || letter.prepared.motivation.take().is_some()
            {
                continue;
            }
            break;
        }
        letter.dropped += 1;
    }
    letter
}

fn present(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn german_description(focus: &str) -> bool {
    // Check the confirmed phrase itself: a German posting does not tell us
    // the language of user edits or text suggested from a website.
    has_german_wording(focus)
        && !matches!(
            focus
                .split(|ch: char| !ch.is_alphabetic())
                .next()
                .unwrap_or_default()
                .to_lowercase()
                .as_str(),
            "ich" | "wir" | "unser" | "unsere" | "unseren" | "unserem" | "unserer" | "unseres"
        )
}

fn cv_slot(value: &str, line: &str) -> Slot {
    Slot::Cv {
        value: value.into(),
        line: line.into(),
    }
}

fn join_inline<S: std::borrow::Borrow<str>>(items: &[S], conjunction: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.borrow().into(),
        [rest @ .., last] => format!("{} {conjunction} {}", rest.join(", "), last.borrow()),
    }
}

fn inline(text: &str) -> String {
    let text = text.strip_suffix('.').unwrap_or(text);
    let mut chars = text.chars();
    if let Some(first) = chars.next() {
        let mut letters = chars.clone().take_while(|ch| ch.is_alphabetic()).peekable();
        // Lowercase ordinary sentence-initial words, not acronyms or mixed-case names.
        if letters.peek().is_some() && letters.all(char::is_lowercase) {
            return first.to_lowercase().chain(chars).collect();
        }
    }
    text.to_owned()
}

fn profile(cv: &Cv) -> Vec<String> {
    cv.sections
        .iter()
        .filter(|section| section.kind == SectionKind::Summary)
        .find_map(|section| {
            let Content::Free(lines) = &section.content else {
                return None;
            };
            let start = lines.iter().position(|line| line.text().is_some())?;
            let end = lines.iter().rposition(|line| line.text().is_some())?;
            Some(
                lines[start..=end]
                    .iter()
                    .map(|line| line.markdown().trim_end().to_owned())
                    .collect(),
            )
        })
        .unwrap_or_default()
}

fn select_evidence(
    cv: &Cv,
    requirements: &[Requirement],
    matcher: &Matcher,
    profile: &[String],
    language: DocumentLanguage,
    role: Option<&str>,
) -> Vec<EvidenceParagraph> {
    struct Candidate<'a> {
        job: Option<String>,
        text: &'a str,
        tokens: Tokens,
        entry: Option<&'a Entry>,
    }
    let bullets: Vec<_> = letter_bullets(cv)
        .into_iter()
        .map(|(job, text, entry)| Candidate {
            job,
            text,
            tokens: evidence_tokens(text),
            entry,
        })
        .collect();
    let mut ranked = requirements
        .iter()
        .map(|requirement| {
            let mut lines: Vec<_> = bullets
                .iter()
                .filter_map(|line| Some((matcher.coverage(requirement, &line.tokens)?, line)))
                .collect();
            lines.sort_by(|(a, _), (b, _)| b.total_cmp(a));
            (requirement, lines)
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(requirement, _)| std::cmp::Reverse(requirement.weight));
    let mut seen: BTreeSet<_> = profile.iter().map(|line| inline(line.trim())).collect();
    let mut requirements_seen = BTreeSet::new();
    let mut selected = Vec::new();
    // Give each top requirement its own line before spending others on
    // supporting detail for any one paragraph.
    for (requirement, lines) in &ranked {
        if !requirements_seen.insert(requirement.title.to_lowercase()) {
            continue;
        }
        if let Some((_, first)) = lines
            .iter()
            .find(|(_, line)| seen.insert(inline(line.text)))
        {
            selected.push((*requirement, vec![*first], lines));
        }
        if selected.len() == EVIDENCE_PARAGRAPHS {
            break;
        }
    }
    let paragraphs: Vec<_> = selected
        .into_iter()
        .enumerate()
        .map(|(index, (requirement, mut lines, candidates))| {
            lines.extend(
                candidates
                    .iter()
                    .filter_map(|(_, line)| seen.insert(inline(line.text)).then_some(*line))
                    .take(LINES_PER_PARAGRAPH - 1),
            );
            let anchor = &lines[0].tokens;
            let topic = requirement
                .tokens
                .keys
                .intersection(&anchor.keys)
                .filter_map(|key| {
                    Some((
                        key,
                        matching::concept_label(key, language == DocumentLanguage::German)?,
                    ))
                })
                .max_by(|(a, _), (b, _)| {
                    requirement
                        .tokens
                        .exact_match(a, anchor)
                        .cmp(&requirement.tokens.exact_match(b, anchor))
                        .then_with(|| matcher.weight(a).total_cmp(&matcher.weight(b)))
                })
                .and_then(|(key, label)| match key {
                    Key::Concept(key) => Some(template(
                        language,
                        TemplateId::Topic(index),
                        [Slot::Concept { key, label }],
                    )),
                    _ => None,
                });
            let lead = lines[0].entry.and_then(|entry| {
                if !lines
                    .iter()
                    .all(|line| line.entry.is_some_and(|other| std::ptr::eq(entry, other)))
                {
                    return None;
                }
                Some(template(
                    language,
                    TemplateId::JobLead,
                    facts::job_slots(entry, language == DocumentLanguage::German)?,
                ))
            });
            EvidenceParagraph {
                topic,
                lead: lead.unwrap_or_else(|| template(language, TemplateId::EvidenceSubject, [])),
                lines: lines
                    .into_iter()
                    .map(|line| LetterLine {
                        job: line.job.clone(),
                        text: line.text.into(),
                        matched: MatchedKind::Requirement,
                        requirement: Some(requirement.title.clone()),
                    })
                    .collect(),
            }
        })
        .collect();
    if paragraphs.is_empty() {
        return role_matched_lines(cv, language, role, matcher)
            .into_iter()
            .collect();
    }
    paragraphs
}

/// When no requirement has evidence, quote the first two bullets from
/// `letter_bullets(cv)` of the Experience entry whose title best matches
/// the posting role, scored by IDF-weighted overlap of meaningful title
/// tokens (ties keep CV order). Without a title match the most recent
/// entry supplies them, ranked by `facts::entry_recency` (a current or
/// open-ended period first, then the latest period end; ties and entries
/// without a period keep CV order). Selection is strict: entries are
/// grouped over all Experience bullets with no profile pre-filter, so a
/// first bullet that duplicates a profile line is still quoted, and only
/// an entry with fewer than two bullets quotes fewer. `facts::most_recent_job`
/// is not reused here: it is deliberately strict about closed periods and
/// returns nothing for the common current-job CV, while this choice only
/// selects bullets and claims nothing. These lines are verbatim but are
/// not requirement evidence: `MatchedKind::Fallback` (serialized
/// `"fallback"`) with no requirement, so they never count towards
/// coverage.
fn role_matched_lines(
    cv: &Cv,
    language: DocumentLanguage,
    role: Option<&str>,
    matcher: &Matcher,
) -> Option<EvidenceParagraph> {
    struct RoleMatchedCandidate<'a> {
        entry: &'a Entry,
        job: Option<String>,
        lines: Vec<LetterLine>,
    }
    let mut candidates: Vec<RoleMatchedCandidate<'_>> = Vec::new();
    for (job, text, entry) in letter_bullets(cv) {
        let Some(entry) = entry else { continue };
        let index = match candidates.iter().position(|c| std::ptr::eq(c.entry, entry)) {
            Some(index) => index,
            None => {
                candidates.push(RoleMatchedCandidate {
                    entry,
                    job,
                    lines: Vec::new(),
                });
                candidates.len() - 1
            }
        };
        let job = candidates[index].job.clone();
        candidates[index].lines.push(LetterLine {
            job,
            text: text.into(),
            matched: MatchedKind::Fallback,
            requirement: None,
        });
    }
    let role_tokens = role
        .map(meaningful_tokens)
        .filter(|tokens| !tokens.is_empty());
    let mut best: Option<(usize, f32)> = None;
    for (index, candidate) in candidates.iter().enumerate() {
        let Some(role_tokens) = &role_tokens else {
            break;
        };
        let title = facts::role(candidate.entry)
            .map(|role| role.title)
            .unwrap_or_else(|| {
                candidate
                    .entry
                    .heading
                    .as_ref()
                    .and_then(Line::text)
                    .unwrap_or_default()
            });
        let mut score = 0.0f32;
        for key in meaningful_tokens(title)
            .keys
            .intersection(&role_tokens.keys)
        {
            score += matcher.weight(key);
        }
        if score > 0.0 && best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((index, score));
        }
    }
    let winner = match best {
        Some((index, _)) => index,
        None => {
            let german = language == DocumentLanguage::German;
            let mut winner = 0;
            let mut winner_rank: Option<(bool, u16, u8)> = None;
            for (index, candidate) in candidates.iter().enumerate() {
                let Some(rank) = facts::entry_recency(candidate.entry, german) else {
                    continue;
                };
                if winner_rank.is_none_or(|rank_best| rank > rank_best) {
                    winner = index;
                    winner_rank = Some(rank);
                }
            }
            winner
        }
    };
    let mut candidate = candidates.into_iter().nth(winner)?;
    candidate.lines.truncate(2);
    let lead = facts::parsed_role(candidate.entry, language == DocumentLanguage::German)
        .map(|role| role.slots())
        .map(|slots| template(language, TemplateId::RoleMatchedJobLead, slots))
        .unwrap_or_else(|| template(language, TemplateId::RoleMatchedNeutralLead, []));
    Some(EvidenceParagraph {
        topic: None,
        lead,
        lines: candidate.lines,
    })
}
