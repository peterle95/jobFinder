use super::{requirements, CandidateRequirement};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterItem {
    pub requirement: CandidateRequirement,
    pub included: bool,
    pub reason: &'static str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterReport {
    pub algorithm: &'static str,
    pub truncated: bool,
    pub items: Vec<FilterItem>,
}

fn heading(text: &str) -> String {
    text.trim_matches(|c: char| "#*:!?.…_-–—".contains(c) || c.is_whitespace())
        .to_lowercase()
        .replace('’', "'")
        .replace(['-', '–', '—'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Headings that introduce the hiring company. Shared with the company
/// suggestion so both read a posting's sections the same way.
pub(crate) fn company_heading(text: &str) -> bool {
    matches!(
        heading(text).as_str(),
        "about us"
            | "about the company"
            | "who we are"
            | "company overview"
            | "über uns"
            | "ueber uns"
            | "wer wir sind"
            | "unser unternehmen"
            | "unternehmen"
    )
}

fn employer_section(text: &str) -> bool {
    company_heading(text)
        || matches!(
            heading(text).as_str(),
            "our culture"
                | "company culture"
                | "our values"
                | "why join us"
                | "why work with us"
                | "you may not be a good fit if"
                | "not a good fit if"
                | "salary"
                | "compensation"
                | "does this sound like you"
                | "unsere kultur"
                | "unternehmenskultur"
                | "unsere werte"
                | "warum zu uns"
                | "warum du bei uns arbeiten solltest"
                | "warum du zu uns kommen solltest"
                | "du passt nicht zu uns, wenn"
                | "das passt nicht zu dir, wenn"
                | "vergütung"
                | "gehalt"
                | "klingt nach dir"
        )
}

const EMPLOYER_BACKGROUND_REASON: &str =
    "Employer background or benefits, not a candidate qualification.";

fn benefit_heading(text: &str) -> bool {
    let normalized = heading(text);
    let ascii = normalized.replace('ü', "ue").replace('ö', "oe");
    matches!(
        normalized.as_str(),
        "benefits"
            | "perks"
            | "what we offer"
            | "our offer"
            | "wir bieten"
            | "wir bieten dir"
            | "wir bieten ihnen"
            | "was wir bieten"
            | "das bieten wir dir"
            | "das bieten wir ihnen"
            | "deine benefits"
            | "ihre benefits"
            | "unser angebot"
            | "deine vorteile"
            | "was du davon hast"
            | "warum wir"
    ) || normalized.contains("gründe für")
        || ascii.contains("gruende fuer")
}

fn context_heading(text: &str) -> bool {
    benefit_heading(text)
        || employer_section(text)
        || matches!(
            heading(text).as_str(),
            "how to apply"
                | "application process"
                | "equal opportunity"
                | "diversity and inclusion"
                | "bewerbung"
                | "jetzt bewerben"
                | "so bewirbst du dich"
                | "bewerbungsprozess"
                | "wie es weitergeht"
        )
}

pub(crate) fn qualification_heading(text: &str) -> bool {
    matches!(
        heading(text).as_str(),
        "requirements"
            | "qualifications"
            | "required qualifications"
            | "preferred qualifications"
            | "what you bring"
            | "your profile"
            | "about you"
            | "skills"
            | "experience"
            | "who you are"
            | "your qualifications"
            | "your skills"
            | "your experience"
            | "required skills"
            | "preferred skills"
            | "technical skills"
            | "skills required"
            | "candidate profile"
            | "the ideal candidate"
            | "what you should bring"
            | "skills and experience"
            | "skills & experience"
            | "what we're looking for"
            | "what we are looking for"
            | "who we're looking for"
            | "what you'll need"
            | "what you need"
            | "what you will need"
            | "what you bring to the table"
            | "what makes you a great fit"
            | "essential skills"
            | "key skills"
            | "key requirements"
            | "minimum qualifications"
            | "required"
            | "preferred"
            | "requisiti"
            | "requisiti richiesti"
            | "il tuo profilo"
            | "nice to have"
            | "nice to haves"
            | "must have"
            | "must haves"
            | "bonus points"
            | "optional qualifications"
            | "optional"
            | "anforderungen"
            | "qualifikation"
            | "qualifikationen"
            | "voraussetzungen"
            | "kenntnisse"
            | "dein profil"
            | "ihr profil"
            | "deine qualifikationen"
            | "ihre qualifikationen"
            | "das bringst du mit"
            | "das bringen sie mit"
            | "was du mitbringst"
            | "was sie mitbringen"
            | "was du mitbringen solltest"
            | "das solltest du mitbringen"
            | "was solltest du mitbringen"
            | "was wir erwarten"
            | "was bringst du mit"
            | "was sollten sie mitbringen"
            | "was wir von dir erwarten"
            | "was wir von ihnen erwarten"
            | "das zeichnet dich aus"
            | "was dich auszeichnet"
            | "damit überzeugst du uns"
            | "du passt zu uns, wenn"
            | "wünschenswert"
            | "wunschenswert"
            | "von vorteil"
    )
}

pub(crate) fn responsibility_heading(text: &str) -> bool {
    matches!(
        heading(text).as_str(),
        "responsibilities"
            | "your responsibilities"
            | "your role and responsibilities"
            | "your role & responsibilities"
            | "key responsibilities"
            | "duties"
            | "what you'll do"
            | "what you will do"
            | "your tasks"
            | "your impact"
            | "aufgaben"
            | "deine aufgaben"
            | "deine rolle und aufgaben"
            | "ihre aufgaben"
            | "dein aufgabenbereich"
            | "ihr aufgabengebiet"
            | "deine tätigkeiten"
            | "ihre tätigkeiten"
            | "was du bei uns machst"
            | "was du hier machst"
            | "das machst du bei uns"
            | "dein beitrag"
    )
}

pub(crate) fn known_heading(text: &str) -> bool {
    context_heading(text)
        || qualification_heading(text)
        || responsibility_heading(text)
        || matches!(
            heading(text).as_str(),
            "the role"
                | "about the role"
                | "das erwartet dich"
                | "das erwartet sie"
                | "was dich erwartet"
                | "wir suchen macher:innen"
        )
        || posting_intro(text)
}

/// Split only known labels, choosing the longest one at a clear boundary.
pub(crate) fn split_heading(line: &str) -> Option<(&str, &str)> {
    let standalone_label = line.starts_with('#') || (line.len() <= 120 && line.ends_with(':'));
    line.char_indices()
        .take_while(|&(i, _)| i <= 120)
        .filter(|&(i, next)| {
            next == ':'
                || line[..i].chars().next_back().is_some_and(|c| {
                    c == '*'
                        || (!standalone_label
                            && (matches!(c, '!' | '?') || c.is_lowercase() && next.is_uppercase()))
                })
        })
        .map(|(i, _)| line.split_at(i))
        .filter(|(label, rest)| {
            !rest.starts_with('*')
                && (rest.starts_with(':') || !rest.trim().is_empty())
                && known_heading(label)
        })
        .last()
        .map(|(label, rest)| {
            (
                label,
                rest.trim_start_matches(':').trim().trim_matches('*').trim(),
            )
        })
}

pub(crate) fn posting_intro(text: &str) -> bool {
    matches!(heading(text).as_str(), "about the job" | "über den job")
}

/// A known heading can also follow the last sentence without a line break.
pub(super) fn next_heading(line: &str) -> Option<(&str, &str, &str)> {
    line.match_indices(['.', '!', '?']).find_map(|(i, _)| {
        let (sentence, rest) = line.split_at(i + 1);
        if !rest.starts_with(char::is_uppercase) {
            return None;
        }
        let (label, body) = if rest.len() <= 120 && known_heading(rest) {
            (rest, "")
        } else {
            split_heading(rest)?
        };
        Some((sentence, label, body))
    })
}

/// Only strip opening lines when there's corroborating posting metadata.
pub(super) fn opening_metadata_len(lines: &[&str]) -> usize {
    let Some(index) = lines.iter().take(3).position(|line| {
        let text = line.to_lowercase();
        let metadata = text.contains('·')
            && contains_any(
                &text,
                &[" ago", "applicant", "clicked apply", "vor ", "bewerb"],
            );
        metadata || posting_intro(line)
    }) else {
        // Clean postings can lead with "Role at Company" and a work location.
        if let [title, location, ..] = lines {
            let location = location.to_lowercase();
            if !known_heading(title)
                && (title.contains(" at ") || title.contains(" bei "))
                && !title.ends_with(['.', '!', '?', ':'])
                && location.contains('·')
                && contains_any(
                    &location,
                    &["hybrid", "remote", "on-site", "vollzeit", "teilzeit"],
                )
            {
                return 2;
            }
        }
        return 0;
    };
    if lines[..index].iter().any(|line| {
        line.starts_with(['-', '*', '•'])
            || line.ends_with(['.', '!', '?', ':'])
            || known_heading(line)
            || explicit_qualification(&line.to_lowercase())
            || explicit_duty(&line.to_lowercase())
    }) {
        // The metadata itself is not a reason to drop adjacent qualifications.
        return 0;
    }
    index + 1
}

fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

fn starts_with_any(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| text.starts_with(prefix))
}

fn exclusion(requirement: &CandidateRequirement, text: &str) -> Option<&'static str> {
    if employer_section(&requirement.heading) {
        return Some("Employer section, not a candidate requirement.");
    }
    if contains_any(
        text,
        &[
            "equal opportunity",
            "equal opportunities",
            "regardless of",
            "without regard to",
            "privacy policy",
            "cookie policy",
            "all rights reserved",
            "reasonable accommodation",
            "datenschutzerklärung",
            "datenschutzhinweise",
            "chancengleichheit",
            "unabhängig von",
        ],
    ) {
        return Some("Employer policy or legal boilerplate, not CV evidence.");
    }
    if contains_any(
        text,
        &[
            "apply now",
            "click here",
            "submit your",
            "send your cv",
            "send your resume",
            "send your résumé",
            "application deadline",
            "applications close",
            "reference number",
            "recruitment agencies",
            "recruiting agencies",
            "jetzt bewerben",
            "bewirb dich",
            "bewerben sie sich",
            "sende uns",
            "senden sie uns",
            "schicke uns",
            "bewerbungsfrist",
            "bewerbungsunterlagen",
            "zeig es uns",
            "zeige es uns",
        ],
    ) {
        return Some("Application instructions, not a qualification to compare with a CV.");
    }
    // ponytail: recognize explicit motivational hooks outside profiles; leave other
    // questions to Jev so question-shaped qualifications are not discarded.
    if !qualification_heading(&requirement.heading)
        && text.ends_with('?')
        && contains_any(
            text,
            &[
                "und willst ",
                "und möchtest ",
                "and want ",
                "and are looking for ",
            ],
        )
    {
        return Some(
            "Recruiting hook about the candidate's next role, not a standalone qualification.",
        );
    }
    if [
        "salary:",
        "compensation:",
        "job id:",
        "posted:",
        "job type:",
        "employment type:",
        "gehalt:",
        "vergütung:",
        "stellen id:",
        "kennziffer:",
        "vertragsart:",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
    {
        return Some("Job-ad metadata, not a qualification to compare with a CV.");
    }
    if starts_with_any(
        text,
        &[
            "this is no ordinary ",
            "you want to be pushed",
            "let's put ",
            "experience a ",
            "experience our ",
            "experience the ",
        ],
    ) || (!qualification_heading(&requirement.heading)
        && text.starts_with("du baust lieber ")
        && text.contains('?'))
    {
        return Some("Recruiting pitch, not a candidate requirement.");
    }
    if starts_with_any(
        text,
        &[
            "we offer ",
            "we provide ",
            "our company ",
            "our mission",
            "we are a ",
            "we're a ",
            "wir bieten ",
            "unser unternehmen ",
            "wir sind ein",
            "unsere mission",
            "unser team bietet",
        ],
    ) {
        return Some(EMPLOYER_BACKGROUND_REASON);
    }
    if benefit_heading(&requirement.heading)
        && !explicit_qualification(text)
        && importance(text).is_none()
    {
        return Some(EMPLOYER_BACKGROUND_REASON);
    }
    if !explicit_qualification(text)
        && (contains_any(
            text,
            &[
                "competitive salary",
                "paid time off",
                "paid leave",
                "health insurance",
                "dental insurance",
                "pension scheme",
                "pension plan",
                "free lunch",
                "gym membership",
                "annual leave",
                "betriebliche altersvorsorge",
                "flexible arbeitszeiten",
                "tage urlaub",
                "kostenloses obst",
                "hybrides arbeiten",
                "mobiles arbeiten",
                "homeoffice",
                "jobrad",
                "jobticket",
                "obstkorb",
                "weiterbildungsbudget",
            ],
        ) // Bare "Urlaub" as its own word; "Urlaubsplanung" stays a requirement word.
            || text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word == "urlaub"))
    {
        return Some(EMPLOYER_BACKGROUND_REASON);
    }
    None
}

fn explicit_qualification(text: &str) -> bool {
    contains_any(
        text,
        &[
            "you must",
            "you have",
            "you bring",
            "you need ",
            "must have",
            "required",
            "experience",
            "proficien",
            "knowledge of",
            "understanding of",
            "familiarity with",
            "ability to",
            "skilled in",
            "communication skills",
            "degree in",
            "fluent in",
            "fluency in",
            "certification",
            "work authorization",
            "work authorisation",
            "right to work",
            "work permit",
            "du hast",
            "du musst ",
            "sie haben",
            "du bringst",
            "sie bringen",
            "du kennst",
            "sie kennen",
            "du verfügst",
            "sie verfügen",
            "erfahrung",
            "kenntnisse",
            "verständnis",
            "vertraut mit",
            "sicherer umgang",
            "sichere umgang",
            "beherrsch",
            "abschluss",
            "ausbildung",
            "studium",
            "studiert",
            "fließend",
            "fliessend",
            "verhandlungssicher",
            "zertifiz",
            "erforderlich",
            "vorausgesetzt",
            "wünschenswert",
            "von vorteil",
            "arbeitserlaubnis",
            "mindestens ",
            "jahre praxis",
        ],
    )
}

// ponytail: obvious EN/DE duties only without a section; Evaluation still
// passes unfamiliar qualifications to semantic classification.
fn explicit_duty(text: &str) -> bool {
    let task = ["you will ", "you'll ", "du ", "sie "]
        .into_iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    starts_with_any(
        task,
        &[
            "build ",
            "design ",
            "develop ",
            "implement ",
            "maintain ",
            "manage ",
            "test ",
            "deploy ",
            "collaborate ",
            "support ",
            "monitor ",
            "write ",
            "baust ",
            "entwickelst ",
            "implementierst ",
            "betreust ",
            "testest ",
            "automatisierst ",
            "dokumentierst ",
            "prüfst ",
            "pflegst ",
            "analysierst ",
            "entwickeln ",
            "betreuen ",
            "testen ",
            "automatisieren ",
            "dokumentieren ",
            "entwicklung von ",
            "betreuung von ",
            "verwaltung von ",
        ],
    )
}

fn section_exclusion(
    requirement: &CandidateRequirement,
    text: &str,
    purpose: Purpose,
) -> Option<&'static str> {
    let heading = &requirement.heading;
    let qualification = || explicit_qualification(text) || importance(text).is_some();
    // Preserve Evaluation's explicit qualifications in mixed benefits sections.
    if purpose == Purpose::DirectDraft && benefit_heading(heading) {
        Some(EMPLOYER_BACKGROUND_REASON)
    } else if context_heading(heading) && (purpose == Purpose::DirectDraft || !qualification()) {
        Some("Benefits or application section, not a candidate requirement.")
    } else if purpose == Purpose::Evaluation && responsibility_heading(heading) && !qualification()
    {
        Some("Responsibilities section; no explicit candidate qualification.")
    } else if purpose == Purpose::DirectDraft
        && !qualification_heading(heading)
        && !responsibility_heading(heading)
        && !qualification()
        && !explicit_duty(text)
    {
        Some("No explicit qualification or duty outside a recognized section.")
    } else {
        None
    }
}

fn importance(text: &str) -> Option<u8> {
    let text = format!(
        " {} ",
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    if contains_any(
        &text,
        &[
            " not required ",
            " not mandatory ",
            " nicht erforderlich ",
            " keine voraussetzung ",
        ],
    ) {
        return None;
    }
    if contains_any(
        &text,
        &[
            " must ",
            " must haves ",
            " is required ",
            " are required ",
            " mandatory ",
            " minimum qualifications ",
            " essential skills ",
            " erforderlich ",
            " zwingend ",
            " mindestens ",
            " musst ",
            " müssen ",
            " vorausgesetzt ",
            " voraussetzungen ",
        ],
    ) || starts_with_any(&text, &[" required ", " minimum "])
        || text.ends_with(" required ")
    {
        Some(3)
    } else if contains_any(
        &text,
        &[
            " nice to have ",
            " is preferred ",
            " are preferred ",
            " bonus points ",
            " is optional ",
            " are optional ",
            " is a plus ",
            " ideally ",
            " wünschenswert ",
            " wunschenswert ",
            " von vorteil ",
            " idealerweise ",
        ],
    ) || starts_with_any(&text, &[" optional ", " preferred "])
        || text.ends_with(" preferred ")
    {
        Some(1)
    } else {
        None
    }
}

pub(crate) fn direct_weight(requirement: &CandidateRequirement) -> u8 {
    importance(&requirement.text)
        .or_else(|| importance(&requirement.heading))
        .unwrap_or(2)
}

/// Local, deterministic prefilter. It never uses CV overlap to hide missing skills.
pub fn prepare(posting: &str) -> (Vec<CandidateRequirement>, FilterReport) {
    select(posting, Purpose::Evaluation)
}

pub(crate) fn direct_requirements(posting: &str) -> Vec<CandidateRequirement> {
    select(posting, Purpose::DirectDraft).0
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Evaluation,
    DirectDraft,
}

fn select(posting: &str, purpose: Purpose) -> (Vec<CandidateRequirement>, FilterReport) {
    let mut selected = Vec::new();
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    // ponytail: English/German rules remove clear non-requirements; unfamiliar wording
    // stays for Jev's semantic classification, which must precede CV matching.
    let candidates = requirements(posting);
    let truncated = candidates.len() > 2048;
    for requirement in candidates.into_iter().take(2048) {
        let duplicate_key = requirement
            .text
            .trim_end_matches(['.', '!', '?'])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let text = requirement.text.to_lowercase().replace('’', "'");
        let reason = if let Some(reason) = exclusion(&requirement, &text)
            .or_else(|| section_exclusion(&requirement, &text, purpose))
        {
            Some(reason)
        } else if !seen.insert((heading(&requirement.heading), duplicate_key)) {
            Some("Duplicate requirement; counted only once.")
        } else if selected.len() == 64 {
            Some("Not sent: the 64-requirement limit was reached after filtering.")
        } else {
            None
        };
        if reason.is_none() {
            selected.push(requirement.clone());
        }
        items.push(FilterItem {
            requirement,
            included: reason.is_none(),
            reason: reason.unwrap_or("Potential candidate qualification; Jev must classify it as required or preferred before CV comparison."),
        });
    }
    (
        selected,
        FilterReport {
            algorithm: "cv-relevance.v2",
            truncated,
            items,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPANY_HEADINGS: &[&str] = &[
        "about us",
        "about the company",
        "who we are",
        "company overview",
        "über uns",
        "ueber uns",
        "wer wir sind",
        "unser unternehmen",
        "unternehmen",
    ];

    /// The full set `context_heading` recognised before the company headings
    /// were split out; the split must not change it.
    const CONTEXT_HEADINGS: &[&str] = &[
        "benefits",
        "perks",
        "compensation",
        "salary",
        "what we offer",
        "our offer",
        "about us",
        "about the company",
        "who we are",
        "company overview",
        "how to apply",
        "application process",
        "equal opportunity",
        "diversity and inclusion",
        "über uns",
        "ueber uns",
        "wer wir sind",
        "unser unternehmen",
        "unternehmen",
        "wir bieten",
        "wir bieten dir",
        "wir bieten ihnen",
        "was wir bieten",
        "das bieten wir dir",
        "das bieten wir ihnen",
        "deine benefits",
        "ihre benefits",
        "unser angebot",
        "deine vorteile",
        "vergütung",
        "gehalt",
        "bewerbung",
        "jetzt bewerben",
        "so bewirbst du dich",
        "bewerbungsprozess",
        "was du davon hast",
        "wie es weitergeht",
        "warum wir",
    ];

    #[test]
    fn context_headings_are_pinned_and_company_headings_are_a_subset() {
        for value in CONTEXT_HEADINGS {
            assert!(context_heading(value), "{value}");
            assert_eq!(
                company_heading(value),
                COMPANY_HEADINGS.contains(value),
                "{value}"
            );
        }
        for value in COMPANY_HEADINGS {
            assert!(CONTEXT_HEADINGS.contains(value), "{value}");
        }
        // Normalisation is shared: markup, case, and trailing colons do not matter.
        assert!(company_heading("## About Us:"));
        assert!(company_heading("**Über uns**"));
        for value in [
            "about acme",
            "about the role",
            "requirements",
            "what you'll do",
            "company",
            "",
        ] {
            assert!(!context_heading(value), "{value}");
            assert!(!company_heading(value), "{value}");
        }
    }

    #[test]
    fn german_benefit_headings_exclude_lines_but_preserve_explicit_qualifications() {
        for value in [
            "Starke Gründe für Beispiel GmbH",
            "Starke Gründe für Beispiel GmbH:",
            "Warum wir?",
            "Warum wir",
        ] {
            assert!(context_heading(value), "{value}");
            assert!(!company_heading(value), "{value}");
        }
        let posting = "Das bringst du mit\n\
            Du hast Erfahrung mit TypeScript.\n\
            Starke Gründe für Beispiel GmbH\n\
            Ein tolles Team und flache Hierarchien\n\
            30 Tage Urlaub\n\
            Warum wir?\n\
            Hybrides Arbeiten\n\
            Du hast Erfahrung mit Node.js";
        let (selected, report) = prepare(posting);
        assert_eq!(
            selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            [
                "Du hast Erfahrung mit TypeScript.",
                "Du hast Erfahrung mit Node.js"
            ]
        );
        for text in [
            "Ein tolles Team und flache Hierarchien",
            "30 Tage Urlaub",
            "Hybrides Arbeiten",
        ] {
            let item = report
                .items
                .iter()
                .find(|item| item.requirement.text == text)
                .unwrap_or_else(|| panic!("missing report item for {text}"));
            assert!(!item.included, "{text}");
            assert!(
                item.reason.starts_with("Employer background or benefits"),
                "{text}: {}",
                item.reason
            );
        }
        assert!(direct_requirements(posting).iter().all(|r| !matches!(
            r.text.as_str(),
            "Ein tolles Team und flache Hierarchien" | "Hybrides Arbeiten"
        )));
    }

    #[test]
    fn recognised_german_benefit_headings_get_employer_reason() {
        for heading in ["Was wir bieten", "Deine Vorteile"] {
            let posting = format!(
                "{heading}\nEin tolles Team und flache Hierarchien\nDu hast Erfahrung mit TypeScript."
            );
            let (selected, report) = prepare(&posting);
            assert_eq!(
                selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
                ["Du hast Erfahrung mit TypeScript."],
                "{heading}"
            );
            let item = report
                .items
                .iter()
                .find(|item| item.requirement.text == "Ein tolles Team und flache Hierarchien")
                .unwrap_or_else(|| panic!("missing report item for {heading}"));
            assert!(
                item.reason.starts_with("Employer background or benefits"),
                "{heading}: {}",
                item.reason
            );
            assert!(
                !direct_requirements(&posting)
                    .iter()
                    .any(|r| r.text == "Du hast Erfahrung mit TypeScript."),
                "{heading} explicit line must stay out of the direct draft"
            );
        }
    }

    #[test]
    fn german_slogan_headings_are_not_requirements() {
        for value in ["Wir suchen Macher:innen", "Was dich erwartet"] {
            assert!(known_heading(value), "{value}");
        }
        let posting = "Wir suchen Macher:innen\n\
            Wir sind ein Softwareunternehmen\n\
            Was dich erwartet\n\
            Du entwickelst REST-APIs mit PostgreSQL.\n\
            Das bringst du mit\n\
            Du hast Erfahrung mit TypeScript.\n\
            Deine Aufgaben\n\
            Du automatisierst Importe mit Python.";
        let (selected, report) = prepare(posting);
        assert_eq!(
            selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            [
                "Du entwickelst REST-APIs mit PostgreSQL.",
                "Du hast Erfahrung mit TypeScript."
            ]
        );
        for heading in [
            "Wir suchen Macher:innen",
            "Was dich erwartet",
            "Das bringst du mit",
            "Deine Aufgaben",
        ] {
            assert!(
                report
                    .items
                    .iter()
                    .all(|item| item.requirement.text != heading),
                "{heading} became a requirement"
            );
        }
    }

    #[test]
    fn german_perk_lines_are_excluded_even_under_unrecognized_headings() {
        let perks = [
            "30 Tage Urlaub",
            "Hybrides Arbeiten",
            "Homeoffice nach Absprache",
            "Jobrad",
            "Obstkorb",
            "Weiterbildungsbudget für deine Entwicklung",
        ];
        let posting = format!(
            "Dein Profil\n{}\nDu hast Erfahrung mit Urlaubsplanung.",
            perks.join("\n")
        );
        let (selected, report) = prepare(&posting);
        assert_eq!(
            selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["Du hast Erfahrung mit Urlaubsplanung."]
        );
        for perk in perks {
            let item = report
                .items
                .iter()
                .find(|item| item.requirement.text == perk)
                .unwrap_or_else(|| panic!("missing report item for {perk}"));
            assert!(!item.included, "{perk}");
            assert!(
                item.reason.starts_with("Employer background or benefits"),
                "{perk}: {}",
                item.reason
            );
        }
        let unrecognized = format!(
            "Gut zu wissen\n{}\nDu hast Erfahrung mit TypeScript.",
            perks.join("\n")
        );
        let (selected, _) = prepare(&unrecognized);
        assert!(selected.iter().all(|r| !perks.contains(&r.text.as_str())));
        assert!(selected
            .iter()
            .any(|r| r.text == "Du hast Erfahrung mit TypeScript."));
        assert_eq!(
            direct_requirements(&unrecognized)
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>(),
            ["Du hast Erfahrung mit TypeScript."]
        );
    }

    #[test]
    fn bare_urlaub_perk_line_is_excluded_but_urlaubsplanung_requirement_is_kept() {
        let posting = "Gut zu wissen\n\
            Urlaub\n\
            Gesetzlicher Urlaub nach Absprache\n\
            Urlaubsplanung mit einem HR-Tool\n\
            Du hast Erfahrung mit Urlaubsplanung.\n\
            Du hast Erfahrung mit TypeScript.";
        let (selected, report) = prepare(posting);
        assert!(selected
            .iter()
            .any(|r| r.text == "Urlaubsplanung mit einem HR-Tool"));
        assert!(selected
            .iter()
            .any(|r| r.text == "Du hast Erfahrung mit Urlaubsplanung."));
        assert!(selected
            .iter()
            .any(|r| r.text == "Du hast Erfahrung mit TypeScript."));
        for perk in ["Urlaub", "Gesetzlicher Urlaub nach Absprache"] {
            let item = report
                .items
                .iter()
                .find(|item| item.requirement.text == perk)
                .unwrap_or_else(|| panic!("missing report item for {perk}"));
            assert!(!item.included, "{perk}");
            assert!(
                item.reason.starts_with("Employer background or benefits"),
                "{perk}: {}",
                item.reason
            );
        }
        assert!(direct_requirements(posting)
            .iter()
            .all(|r| r.text != "Urlaub" && r.text != "Gesetzlicher Urlaub nach Absprache"));
    }

    #[test]
    fn explicit_qualification_under_benefit_heading_gets_employer_reason_in_direct_draft() {
        let posting = "Was wir bieten\nDu hast Erfahrung mit TypeScript.";
        // Evaluation keeps the explicit qualification (mixed-section rule).
        assert_eq!(
            prepare(posting)
                .0
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>(),
            ["Du hast Erfahrung mit TypeScript."]
        );
        let (selected, report) = select(posting, Purpose::DirectDraft);
        assert!(selected.is_empty(), "direct draft drops the line");
        let item = report
            .items
            .iter()
            .find(|item| item.requirement.text == "Du hast Erfahrung mit TypeScript.")
            .expect("missing direct-draft report item");
        assert!(
            item.reason.starts_with("Employer background or benefits"),
            "benefit-heading direct reason: {}",
            item.reason
        );
        // Non-benefit context headings keep their existing reason in the direct draft.
        let posting = "How to apply\nYou have experience with TypeScript.";
        let (_, report) = select(posting, Purpose::DirectDraft);
        let item = report
            .items
            .iter()
            .find(|item| item.requirement.text == "You have experience with TypeScript.")
            .expect("missing direct-draft report item");
        assert!(
            item.reason.starts_with("Benefits or application section"),
            "application-heading direct reason: {}",
            item.reason
        );
    }

    #[test]
    fn excludes_recruiting_hook_but_keeps_actual_qualifications() {
        let hook = "Du hast schon mal etwas mit KI gebaut, das danach wirklich jemand benutzt hat, und willst nicht wieder ein Praktikum, in dem du Folien formatierst?";
        let qualification = "Du hast schon etwas gebaut, das funktioniert hat.";
        let posting = format!(
            r#"{hook}
Aufgaben
Was du hier machst

Immotalente besetzt kaufmännische Stellen in Hausverwaltungen. Dahinter läuft ein selbstgebautes System: Kandidaten werden gefunden, bewertet und angeschrieben, über sechzehn Mandate hinweg. Dazu ein Wissensspeicher, in dem Mandate, Kunden und Abläufe liegen und aus dem heraus KI-Agenten arbeiten.

Das System funktioniert, und es hat Lücken. Du arbeitest an beidem.

Du baust Agenten für Aufgaben, die heute Handarbeit sind. Interviewnotizen zu Kandidatendossiers. Kundebriefings zu Mandatsakten. Prüfläufe, die melden, wenn eine Tabelle still aufgehört hat zu rechnen. Terminvorschläge, Nachfassen, Berichte.

Du entwickelst die Textqualität weiter. Die Ansprachetexte an Kandidaten klingen noch nach Maschine. Woran das liegt, ist analysiert und dokumentiert. Es umzusetzen ist offen, und es ist die Arbeit mit dem größten Hebel.

Du schließt Lücken im Bestand. Echte Fahrzeiten statt geschätzter. Datenprüfungen vor dem Import. Ein Abnahme-Test, der vor jeder Freigabe läuft.

Und du prüfst, was du gebaut hast. In diesem System sind Fehler unsichtbar: eine Spalte hat fünf Wochen nichts gerechnet, während die Oberfläche „100 Prozent fertig" anzeigte. Wer hier baut, ohne hinterher das Verhalten zu prüfen, richtet mehr Schaden an als Nutzen. Das ist die eine Regel, die nicht verhandelbar ist.

Du arbeitest direkt mit dem Gründer. Keine Ebene dazwischen, keine Abstimmungsrunden.

Qualifikation
Was du mitbringst

{qualification} Ein Skript, ein Automatisierungs-Workflow, ein Werkzeug mit einer KI dahinter, irgendetwas, das ein Problem gelöst hat, das nicht deins war. Zeig es uns, das zählt mehr als jede Note.

Zusammen mit Claude & Co kommst du mit JSON und einer REST-Schnittstelle klar und schreibst kleine Skripte, in JavaScript oder Python. Du schreibst sauberes Deutsch und merkst, wenn ein Satz nach Maschine klingt. Du hast die Angewohnheit, nach einer Änderung nachzusehen, ob sie wirklich umgesetzt wurde, statt der Erfolgsmeldung zu glauben.

Welches Fach du studierst, ist zweitrangig. Immobilien- oder Recruiting-Vorkenntnisse brauchst du nicht. Sie sind hilfreich, aber keine Voraussetzung.

Benefits
Was du davon hast

Du baust für einen echten Betrieb, nicht für eine Übungsaufgabe. Was du baust, läuft am nächsten Tag gegen echte Kandidaten und echte Kunden.
Du arbeitest mit dem aktuellen Werkzeugkasten: Claude, Clay, n8n, Lemlist, Recruiterflow, eigene HTML-Werkzeuge. Nichts davon ist Spielzeug, alles davon ist im Einsatz.
Du siehst die ganze Kette, von der Suche über die Bewertung bis zur Platzierung. Die meisten Praktika zeigen dir einen Ausschnitt.
Du bekommst ein Zeugnis mit Zahlen darin, nicht mit Aufgabenlisten. Was du gebaut hast, was es eingespart hat, was du gefunden hast.
Wie es weitergeht

Melde dich über diese Anzeige. Erzähle von dir und wann dein Praktikum starten muss, wie lange es geht, und ein Link oder Screenshot von etwas, das du gebaut hast. Zwei Sätze dazu, was daran schwierig war.

Wir antworten innerhalb von drei Werktagen."#
        );
        let (selected, report) = prepare(&posting);
        assert!(
            !selected.iter().any(|r| r.text == hook),
            "Recruiting hook must not become a scored qualification"
        );
        assert!(selected.iter().any(|r| r.text == qualification));
        assert!(selected
            .iter()
            .any(|r| r.text.starts_with("Zusammen mit Claude & Co")));
        assert!(selected
            .iter()
            .any(|r| r.text.starts_with("Du schreibst sauberes Deutsch")));
        assert!(selected.iter().all(|r| qualification_heading(&r.heading)));
        assert!(!selected.iter().any(|r| r.text.starts_with("Zeig es uns")));
        assert!(report
            .items
            .iter()
            .any(|item| item.requirement.text == hook && !item.included));
    }

    #[test]
    fn distinguishes_recruiting_questions_from_skill_questions() {
        for hook in [
            "Du hast KI-Erfahrung und möchtest endlich etwas bewegen?",
            "You have built AI tools and want a more rewarding internship?",
        ] {
            assert!(prepare(hook).0.is_empty(), "{hook}");
        }
        for qualification in [
            "Hast du Erfahrung mit Python?",
            "Du hast schon mal etwas mit KI gebaut, das danach wirklich jemand benutzt hat?",
            "Do you have experience building AI tools?",
            "You must have experience with Python.",
        ] {
            assert_eq!(prepare(qualification).0.len(), 1, "{qualification}");
        }
        // Motivation wording can be part of a concrete requirement in the profile.
        assert_eq!(
            prepare("Requirements\nYou have Python experience and want to learn Rust?")
                .0
                .len(),
            1
        );
    }

    #[test]
    fn recognizes_internship_sections_and_excludes_portfolio_instructions() {
        let posting =
            "Was du hier machst\nDu baust Agenten für Aufgaben, die heute Handarbeit sind.\n\
            Qualifikation\nDu schreibst sauberes Deutsch.\n\
            Zeig es uns, das zählt mehr als jede Note.\n\
            Was du davon hast\nDu baust für einen echten Betrieb.\n\
            Wie es weitergeht\nErzähle von dir und wann dein Praktikum starten muss.";
        assert_eq!(
            prepare(posting)
                .0
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>(),
            ["Du schreibst sauberes Deutsch.",]
        );
    }

    #[test]
    fn evaluation_keeps_unfamiliar_qualifications_but_not_glued_context() {
        let posting = "Example GmbH\n\
            Softwareentwickler\n\
            Berlin · vor 2 Tagen · 10 Bewerbungen\n\
            Du bist fit in Rust\n\
            About the job\n\
            About UsOur mission is to develop original software. We have decades of experience.\n\
            ## SkillsMatrix\n\
            Erfahrung mit APIs.\n\
            WhatMakesThisRoleDifferent\n\
            Was dich auszeichnetDeutsch auf C1-Niveau.\n\
            You May Not Be a Good Fit ifYou must be told what to do.\n\
            Benefits:\n\
            Experience a fully paid sabbatical.";
        let (selected, _) = prepare(posting);
        assert_eq!(
            selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            [
                "Du bist fit in Rust",
                "Erfahrung mit APIs.",
                "WhatMakesThisRoleDifferent",
                "Deutsch auf C1-Niveau.",
            ]
        );
    }

    #[test]
    fn v2_selects_only_requirements_from_fullstack_posting() {
        let duties = [
            "Design, develop, and maintain scalable backend services in Node.js",
            "Build responsive, high-quality frontend applications using TypeScript and modern web frameworks",
            "Develop and maintain APIs and integrations",
            "Collaborate with cross-functional teams to deliver new features from concept to production",
            "Participate in architecture discussions and technical decision-making",
            "Troubleshoot, optimise, and improve application performance",
            "Contribute to code reviews and mentor other engineers where appropriate",
        ];
        let requirements = [
            "Strong experience with Node.js for backend development",
            "Strong experience with TypeScript and modern frontend development",
            "Experience building RESTful APIs and distributed systems",
            "Familiarity with cloud platforms and containerised applications (Docker/Kubernetes is a plus)",
            "Experience with relational and/or NoSQL databases",
            "Understanding of CI/CD pipelines and modern software engineering practices",
        ];
        let posting = format!(
            "Responsibilities:\n{}\nRequirements:\n{}",
            duties.join("\n"),
            requirements.join("\n")
        );
        let (selected, report) = prepare(&posting);
        assert_eq!(
            selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            requirements
        );
        assert_eq!(
            report.items.iter().filter(|item| !item.included).count(),
            duties.len()
        );
    }

    #[test]
    fn excludes_section_labels_but_preserves_their_qualifications() {
        for (label, qualification) in [
            ("Requisiti", "Conoscenza e applicazione dei principali Design Pattern;"),
            ("Was solltest du mitbringen?", "Idealerweise hast du bereits Erfahrungen in der Entwicklung von SaaS Produkten gemacht."),
            ("Key Skills", "A solid track record as a Front-End or Senior Front-End Engineer, with Angular as your core strength."),
        ].into_iter().chain([
            "About you", "Who you are", "Your qualifications", "Your skills", "Your experience",
            "Required skills", "Preferred skills", "Technical skills", "Skills required",
            "Candidate profile", "The ideal candidate", "What you should bring",
            "Was bringst du mit?", "Was sollten Sie mitbringen?", "Requisiti richiesti", "Il tuo profilo",
        ].into_iter().map(|label| (label, "Experience building APIs is required."))) {
            for decorated in [label.to_owned(), format!("## **{label}:**"), format!("**{label}**"), format!("• {label}")] {
                let posting = format!("{decorated}\n• {qualification}\n• C++\n• C#");
                let extracted = requirements(&posting);
                assert_eq!(extracted.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
                    [qualification, "C++", "C#"], "{posting}");
                assert!(extracted.iter().all(|r| qualification_heading(&r.heading)), "{posting}");
                let (selected, _) = prepare(&posting);
                assert_eq!(selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
                    [qualification, "C++", "C#"], "{posting}");
            }
            let inline = format!("{label}: {qualification}");
            assert_eq!(prepare(&inline).0.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
                [qualification], "{inline}");
        }
    }

    #[test]
    fn recognizes_english_and_german_section_variants_and_formatting() {
        for (duties, qualifications, benefits, requirement) in [
            (
                "What you’ll do",
                "What we’re looking for",
                "What we offer",
                "Comfortable working with TypeScript",
            ),
            (
                "Your responsibilities",
                "Skills & experience",
                "Perks",
                "Ability to design APIs",
            ),
            (
                "Deine Aufgaben",
                "Das bringst du mit",
                "Wir bieten dir",
                "Sicherer Umgang mit TypeScript",
            ),
            (
                "Ihre Aufgaben",
                "Ihr Profil",
                "Unser Angebot",
                "Sie verfügen über fundierte Kenntnisse in Node.js",
            ),
            (
                "Was du bei uns machst",
                "Damit überzeugst du uns",
                "Deine Benefits",
                "Analytisches Denken und Teamgeist",
            ),
            (
                "Dein Beitrag",
                "Was du mitbringen solltest",
                "Was wir bieten",
                "Abgeschlossenes Studium oder vergleichbare Ausbildung",
            ),
        ] {
            for decorate in [false, true] {
                let label = |s: &str| {
                    if decorate {
                        format!("## **{s}:**")
                    } else {
                        s.to_owned()
                    }
                };
                let posting = format!(
                    "{}\n- Entwickle APIs mit Node.js\n{}\n• {requirement}\n{}\nEin tolles Büro\n",
                    label(duties),
                    label(qualifications),
                    label(benefits)
                );
                let (selected, report) = prepare(&posting);
                assert_eq!(
                    selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
                    [requirement],
                    "{posting}"
                );
                assert!(report
                    .items
                    .iter()
                    .all(|item| posting.contains(&item.requirement.text)));
            }
        }
    }

    #[test]
    fn preserves_inline_optional_and_mixed_section_qualifications() {
        let posting = "**Deine Aufgaben:** Du entwickelst APIs\n\
            **Dein Profil:** Du hast Erfahrung mit Node.js, z. B. mit Express. Du kennst CI/CD.\n\
            Wünschenswert\nKenntnisse in Kubernetes sind von Vorteil\n\
            Nice-to-have\nDocker\n\
            Benefits:\nWork authorization required\nDu verfügst über Deutschkenntnisse auf B2-Niveau\n\
            Responsibilities:\nExperience building APIs is required\n\
            Requirements: You will need a good understanding of SQL";
        assert_eq!(
            prepare(posting)
                .0
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>(),
            [
                "Du hast Erfahrung mit Node.js, z. B. mit Express.",
                "Du kennst CI/CD.",
                "Kenntnisse in Kubernetes sind von Vorteil",
                "Docker",
                "Work authorization required",
                "Du verfügst über Deutschkenntnisse auf B2-Niveau",
                "Experience building APIs is required",
                "You will need a good understanding of SQL",
            ]
        );
        // No heading/keyword allowlist: unfamiliar phrasing still reaches semantic classification.
        assert_eq!(
            prepare("Du bist fit in Rust\nComfortable navigating complex SQL schemas")
                .0
                .len(),
            2
        );
        assert!(prepare("Über uns\nWir sind ein Softwareunternehmen\nDeine Aufgaben\nDu entwickelst APIs\nWir bieten\n30 Tage Urlaub\nBewerbung\nBewirb dich jetzt").0.is_empty());
    }

    #[test]
    fn filters_context_not_missing_skills_and_applies_cap_after_filtering() {
        let posting = "About us\nWe are a software company.\nBenefits\nCompetitive salary. Paid time off.\nRequirements\nRust experience\nKubernetes certification required\nRust experience.\nResponsibilities\nBuild APIs with Node.js and .NET\nHow to apply\nSubmit your CV online.";
        let (selected, report) = prepare(posting);
        assert_eq!(
            selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["Rust experience", "Kubernetes certification required",]
        );
        assert_eq!(report.items.iter().filter(|item| item.included).count(), 2);
        assert!(report
            .items
            .iter()
            .all(|item| posting.contains(&item.requirement.text)));
        assert!(report
            .items
            .iter()
            .any(|item| item.reason.starts_with("Duplicate")));
        let long = format!(
            "Benefits:\n{}\nRequirements:\n{}",
            "Free lunch\n".repeat(80),
            (0..70)
                .map(|i| format!("Skill {i} required\n"))
                .collect::<String>()
        );
        let (selected, report) = prepare(&long);
        assert_eq!(selected.len(), 64);
        assert_eq!(selected[0].text, "Skill 0 required");
        assert_eq!(
            report
                .items
                .iter()
                .filter(|i| i.reason.starts_with("Not sent:"))
                .count(),
            6
        );
        assert!(prepare("Benefits\nFree lunch\n").0.is_empty());
        assert!(prepare("\n--\n").0.is_empty());
        assert_eq!(
            prepare("Benefits:\nWork authorization required\nRequirements:\nC++\nC#")
                .0
                .len(),
            3
        );
        assert_eq!(
            prepare("Preferred qualifications\nRust\nRequired qualifications\nRust")
                .0
                .len(),
            2
        );
        assert!(prepare("Salary: £70,000\nApply now").0.is_empty());
        let (_, report) = prepare(&"Free lunch\n".repeat(2050));
        assert!(report.truncated);
        assert_eq!(report.items.len(), 2048);
    }
}
