//! Company details suggested from a job posting for the built-in cover letter.
//!
//! Fixed rules; no model and no network. English phrases can prefill fields;
//! German excerpts are offered separately for explicit confirmation.

use crate::documents::{text_language, DocumentLanguage};
use crate::evaluation::{
    filter::{
        company_heading, known_heading, posting_intro, qualification_heading,
        responsibility_heading,
    },
    requirements,
};
use serde::Serialize;

pub(crate) const NAME_MAX: usize = 120;
pub(crate) const ROLE_MAX: usize = 120;
pub(crate) const FOCUS_MAX: usize = 200;
const SOURCE_TEXT_MAX: usize = 500;

/// "We {verb}" becomes "{third person}" only for these verbs.
const VERBS: &[(&str, &str)] = &[
    ("build", "builds"),
    ("develop", "develops"),
    ("make", "makes"),
    ("provide", "provides"),
    ("help", "helps"),
    ("create", "creates"),
    ("design", "designs"),
    ("deliver", "delivers"),
    ("offer", "offers"),
    ("operate", "operates"),
    ("run", "runs"),
    ("connect", "connects"),
    ("enable", "enables"),
    ("power", "powers"),
    ("support", "supports"),
    ("serve", "serves"),
];

/// "About {X}" names the company unless X is one of these.
const NOT_A_COMPANY: &[&str] = &[
    "us",
    "the company",
    "the role",
    "the job",
    "the position",
    "you",
    "the team",
];

/// Capitalised sentence openings that are not company names.
const NOT_A_NAME: &[&str] = &[
    "we", "our", "us", "i", "you", "your", "it", "its", "they", "their", "this", "that", "these",
    "those", "there", "here", "what", "who", "join", "at",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub name: Option<String>,
    pub role: Option<String>,
    /// Completes "{name} ..."; `None` when the rules do not apply.
    pub focus: Option<String>,
    /// The first two sentences of the company section, for display beside an
    /// empty phrase field.
    pub source_text: Option<String>,
    /// The company section reads as German.
    pub german_section: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub german_excerpt: Option<String>,
    /// Hosts of links in the posting that the website lookup may offer.
    pub website_candidates: Vec<String>,
}

pub fn from_posting(posting: &str) -> Suggestion {
    let items = requirements(posting);
    let role_or_requirements =
        |heading: &str| qualification_heading(heading) || responsibility_heading(heading);
    let first_heading_index = items
        .iter()
        .position(|item| !item.heading.trim().is_empty());
    let first_role_index = items
        .iter()
        .position(|item| role_or_requirements(&item.heading));
    let before_role = |index: usize| first_role_index.map_or(true, |role_index| index < role_index);
    // A section under the "About the job" wrapper counts only when the wrapper
    // is the first content heading, precedes any role/requirements heading,
    // and its first sentence opens as a company description.
    let wrapper_company = items
        .iter()
        .enumerate()
        .find(|(_, item)| posting_intro(&item.heading))
        .is_some_and(|(index, item)| {
            Some(index) == first_heading_index
                && before_role(index)
                && company_description_opening(&item.text)
        });
    // A heading-less first section counts under the same opening and position
    // rules: the matching paragraph has no heading and precedes any
    // role/requirements heading.
    let headingless_start = items
        .iter()
        .enumerate()
        .filter(|(index, item)| item.heading.trim().is_empty() && before_role(*index))
        .find(|(_, item)| company_description_opening(&item.text))
        .map(|(index, _)| index);
    let headingless_company = headingless_start.is_some();
    let mut section: Vec<(String, String)> = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        let is_headingless =
            headingless_start.is_some_and(|start| index >= start && item.heading.trim().is_empty());
        if company_heading(&item.heading)
            || about_name(&item.heading).is_some()
            || (wrapper_company && posting_intro(&item.heading))
            || is_headingless
        {
            section.push((item.heading, item.text));
        }
    }
    let first_sentence = section.first().map(|(_, text)| text.as_str());
    let lines: Vec<&str> = posting
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(2)
        .collect();
    let title = lines.first().copied().map(title_line).unwrap_or_default();
    // The name the company section itself gives, in today's precedence.
    let about = section
        .iter()
        .find_map(|(heading, _)| about_name(heading))
        .filter(|name| plain_value(name, NAME_MAX))
        .map(str::to_owned);
    let leading = || {
        first_sentence
            .and_then(leading_name)
            .filter(|name| plain_value(name, NAME_MAX))
            .map(str::to_owned)
    };
    // "Role at Company" on line 1 keeps today's rule; otherwise line 1 is the
    // company and line 2 the role when their shapes allow it.
    let layout = title
        .name
        .is_none()
        .then(|| two_line_layout(&lines))
        .flatten();
    let (name, role) = match &layout {
        Some(layout) => (layout.name.clone(), layout.role.clone()),
        None => (
            about
                .clone()
                .or(title.name.filter(|name| plain_value(name, NAME_MAX)))
                .or_else(leading),
            title.role.filter(|role| plain_value(role, ROLE_MAX)),
        ),
    };
    let role = role
        .map(|role| strip_gender(&role))
        .filter(|role| !role.is_empty());
    let german_section = !section.is_empty()
        && text_language(
            &section
                .iter()
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        ) == Some(DocumentLanguage::German);
    // In the two-line layout the company field holds line 1 ("Contoso GmbH"),
    // while the section may call the company something shorter ("Contoso"),
    // so the phrase may also strip the section's own name.
    let focus = first_sentence
        .filter(|_| !german_section)
        .and_then(|sentence| {
            phrase(sentence, name.as_deref()).or_else(|| {
                layout
                    .as_ref()
                    .and_then(|_| about.or_else(leading))
                    .and_then(|own| phrase(sentence, Some(&own)))
            })
        });
    let source_text = (!section.is_empty()).then(|| {
        cap(
            &section
                .iter()
                .take(2)
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            SOURCE_TEXT_MAX,
        )
    });
    let german_excerpt = section
        .first()
        .filter(|(heading, sentence)| {
            (company_heading(heading)
                || posting_intro(heading)
                || (headingless_company && heading.trim().is_empty()))
                && german_excerpt_value(sentence)
                && posting.contains(sentence.as_str())
                && crate::documents::has_german_wording(sentence)
        })
        .map(|(_, sentence)| sentence.clone());
    Suggestion {
        name,
        role,
        focus,
        source_text,
        german_section,
        german_excerpt,
        website_candidates: crate::company_site::website_candidates(posting),
    }
}

pub(crate) const GERMAN_EXCERPT_SOURCE: &str = "posting_german_excerpt";

pub(crate) fn german_excerpt_value(text: &str) -> bool {
    plain_value(text, FOCUS_MAX)
        && text.starts_with(char::is_uppercase)
        && text.ends_with(['.', '!'])
        && !text.to_lowercase().contains("http")
        && !text.to_lowercase().contains("www.")
}

/// A single-line value safe to insert into Markdown and an agent prompt.
///
/// Besides the plan's list, `_` and `~` (emphasis and GFM strikethrough mid-line
/// in the document preview), `\` (escapes) and character references such as
/// `&amp;` are rejected, so the preview shows the value exactly as typed. A
/// plain `&`, as in "1&1" or "Procter & Gamble", stays allowed.
pub(crate) fn plain_value(value: &str, max: usize) -> bool {
    value.chars().count() <= max
        && value.starts_with(char::is_alphanumeric)
        && !value.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '\u{2028}'
                        | '\u{2029}'
                        | '<'
                        | '>'
                        | '['
                        | ']'
                        | '|'
                        | '*'
                        | '`'
                        | '_'
                        | '~'
                        | '\\'
                )
        })
        && !has_character_reference(value)
}

/// `&name;` or `&#123;`, which Markdown renders as a different character.
fn has_character_reference(value: &str) -> bool {
    value.match_indices('&').any(|(index, _)| {
        let rest = &value[index + 1..];
        let body = rest
            .find(|character: char| !(character.is_ascii_alphanumeric() || character == '#'))
            .unwrap_or(rest.len());
        body > 0 && rest[body..].starts_with(';')
    })
}

/// A Company Description phrase: a plain value that reads in the third person
/// and carries no link.
pub(crate) fn plain_focus(focus: &str) -> bool {
    let lower = focus.to_lowercase();
    let first = lower
        .split(|character: char| !character.is_alphanumeric())
        .next()
        .unwrap_or("");
    plain_value(focus, FOCUS_MAX)
        && !matches!(first, "we" | "our" | "i")
        && !lower.contains("http")
        && !lower.contains("www.")
}

#[derive(Default)]
struct Title {
    role: Option<String>,
    name: Option<String>,
}

/// The role without gender markers: "(m/w/d)", "(f/m/x)", "(all genders)",
/// "(gn*)" and the like, and a trailing " - m/w/d". A role with no marker is
/// returned unchanged; otherwise the spaces left behind are collapsed.
fn strip_gender(role: &str) -> String {
    let mut kept = String::new();
    let mut rest = role;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')').map(|close| open + close) else {
            break;
        };
        kept.push_str(&rest[..open]);
        if !gender_marker(&rest[open + 1..close]) {
            kept.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    kept.push_str(rest);
    for dash in [" - ", " – "] {
        if let Some(index) = kept.rfind(dash) {
            if gender_parts(&compact(&kept[index + dash.len()..])) {
                kept.truncate(index);
            }
        }
    }
    if kept == role {
        return kept;
    }
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lower case, without spaces.
fn compact(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

/// The content of a parenthesised gender marker.
fn gender_marker(content: &str) -> bool {
    let content = compact(content);
    gender_parts(&content)
        || matches!(
            content.as_str(),
            "allgenders" | "allegeschlechter" | "gn" | "gn*" | "*" | "x"
        )
}

/// Two to four of m, w, f, d, x, div, divers joined by '/'.
fn gender_parts(compact: &str) -> bool {
    let parts: Vec<&str> = compact.split('/').collect();
    (2..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|part| matches!(*part, "m" | "w" | "f" | "d" | "x" | "div" | "divers"))
}

/// A line without Markdown heading or emphasis marks around it.
fn bare(line: &str) -> &str {
    line.trim_start_matches(['#', '*'])
        .trim_end_matches('*')
        .trim()
}

/// Company from line 1 and role from line 2, as a LinkedIn copy starts
/// ("InnoSolv GmbH", then the job title). Only the lines' shapes are checked:
/// line 1 is short and not a sentence or heading, line 2 is a title-sized
/// line that is not a sentence, a heading or a "Place · 2 days ago" line.
/// A value that is not plain is left empty; nothing else fills it.
fn two_line_layout(lines: &[&str]) -> Option<Title> {
    let [first, second, ..] = lines else {
        return None;
    };
    let (first, second) = (bare(first), bare(second));
    let company_shape = !first.is_empty()
        && first.split_whitespace().count() <= 8
        && !first.ends_with(['.', ':', '!', '?'])
        && !known_heading(first);
    let role_shape = !second.is_empty()
        && second.chars().count() <= ROLE_MAX
        && !second.ends_with([':', '.'])
        && !known_heading(second)
        && !second.contains(" · ");
    (company_shape && role_shape).then(|| Title {
        name: plain_value(first, NAME_MAX).then(|| first.to_owned()),
        role: plain_value(second, ROLE_MAX).then(|| second.to_owned()),
    })
}

pub(crate) fn posting_title_lines(lines: &[&str]) -> usize {
    let Some(&first) = lines.first() else {
        return 0;
    };
    if known_heading(first)
        || crate::evaluation::filter::split_heading(first).is_some()
        || first.starts_with(['-', '*', '•'])
        || first.ends_with(['.', '!', '?', ':'])
        || first.split_whitespace().count() > 12
    {
        return 0;
    }
    if first.contains(" at ") || first.contains(" bei ") {
        return 1;
    }
    let starts_section = |line: &str| {
        line.starts_with('#')
            || known_heading(line)
            || crate::evaluation::filter::split_heading(line).is_some()
    };
    if lines.get(2).is_some_and(|line| starts_section(line)) && two_line_layout(lines).is_some() {
        return 2;
    }
    usize::from(lines.get(1).is_some_and(|line| starts_section(line)))
}

/// Role and name from the posting's first line, e.g. "Engineer at Acme".
fn title_line(line: &str) -> Title {
    let line = bare(line);
    if line.chars().count() > ROLE_MAX || line.ends_with(':') || known_heading(line) {
        return Title::default();
    }
    let (role, name) = match line.trim_end_matches('.').rsplit_once(" at ") {
        Some((role, name))
            if name.trim().starts_with(|character: char| {
                character.is_uppercase() || character.is_ascii_digit()
            }) =>
        {
            (role.trim(), Some(name.trim().to_owned()))
        }
        _ => (line, None),
    };
    Title {
        role: (!line.ends_with('.') && !role.is_empty()).then(|| role.to_owned()),
        name,
    }
}

/// X from an "About {X}" heading, unless X is a generic word.
fn about_name(heading: &str) -> Option<&str> {
    let trimmed = heading.trim_matches(|character: char| {
        "#*:!?_-–—".contains(character) || character.is_whitespace()
    });
    let rest = trimmed
        .get(..6)
        .filter(|prefix| prefix.eq_ignore_ascii_case("about "))
        .map(|_| trimmed[6..].trim())?;
    (!rest.is_empty() && !NOT_A_COMPANY.contains(&rest.to_lowercase().as_str())).then_some(rest)
}

/// The capitalised words before " is " or " are " at the start of a sentence.
fn leading_name(sentence: &str) -> Option<&str> {
    let end = [" is ", " are "]
        .iter()
        .filter_map(|verb| sentence.find(verb))
        .min()?;
    let candidate = sentence[..end].trim();
    let first = candidate.split_whitespace().next()?;
    let capitalised = |word: &str| {
        word.starts_with(|character: char| character.is_uppercase() || character.is_ascii_digit())
    };
    (capitalised(first)
        && !NOT_A_NAME.contains(&first.to_lowercase().as_str())
        && candidate
            .split_whitespace()
            .all(|word| capitalised(word) || word == "&"))
    .then_some(candidate)
}

/// Company-action verbs for "Wir {verb} ..." / "We {verb} ..." openings: the
/// English bases are the `VERBS` table's, the German forms their counterparts.
/// Hiring verbs ("suchen", "looking for") are deliberately absent.
fn company_verb(word: &str) -> bool {
    VERBS.iter().any(|(base, _)| *base == word)
        || matches!(
            word,
            "entwickeln"
                | "bauen"
                | "erstellen"
                | "gestalten"
                | "produzieren"
                | "herstellen"
                | "liefern"
                | "anbieten"
                | "betreiben"
                | "unterstützen"
                | "ermöglichen"
                | "verbinden"
                | "vernetzen"
                | "machen"
        )
}

/// A `leading_name` that reads as a job title rather than a company: it names
/// a role ("Backend Engineer is responsible ..."). Only the wrapper and
/// heading-less paths use this guard; `leading_name` itself is unchanged for
/// genuine company headings.
fn role_title_opening(sentence: &str, name: &str) -> bool {
    const ROLE_WORDS: &[&str] = &[
        "engineer",
        "developer",
        "entwickler",
        "entwicklerin",
        "softwareentwickler",
        "softwareentwicklerin",
        "manager",
        "consultant",
        "berater",
        "beraterin",
        "designer",
        "designerin",
        "analyst",
        "administrator",
        "architect",
        "specialist",
        "spezialist",
        "technician",
        "techniker",
    ];
    let name_words: Vec<String> = name
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    if name_words
        .iter()
        .any(|word| ROLE_WORDS.contains(&word.as_str()))
    {
        return true;
    }
    let lower = sentence.trim().to_lowercase();
    let words: Vec<&str> = lower
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).take(10).any(|pair| {
        matches!(pair[0], "is" | "are" | "ist" | "sind")
            && matches!(
                pair[1],
                "responsible" | "verantwortlich" | "zuständig" | "beauftragt" | "tasked"
            )
    }) || words
        .windows(3)
        .take(10)
        .any(|triple| triple == ["is", "in", "charge"])
}

/// A sentence opening that describes the company itself: first person plural
/// ("Wir sind ...", "Wir entwickeln ...", "Als ... entwickeln wir ...",
/// "We are ...", "We develop ...") or the company's own name
/// (`leading_name`, unless it reads as a role title). Only the opening is
/// checked, so a company name mentioned later in a role paragraph does not
/// qualify. Hiring announcements open with the same words ("We are looking
/// for ...", "Wir sind auf der Suche nach ...", "Wir suchen ...") but
/// describe the role, not the company.
fn company_description_opening(sentence: &str) -> bool {
    let lower = sentence.trim().to_lowercase();
    let words: Vec<&str> = lower
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let hiring = words.windows(2).take(4).any(|pair| {
        matches!(pair[0], "are" | "is" | "re")
            && matches!(pair[1], "looking" | "hiring" | "seeking" | "searching")
    }) || words
        .windows(3)
        .take(4)
        .any(|triple| triple == ["auf", "der", "suche"]);
    if hiring {
        return false;
    }
    let first_person_verb =
        words.len() >= 2 && matches!(words[0], "wir" | "we") && company_verb(words[1]);
    matches!(
        words.as_slice(),
        ["wir", "sind", ..] | ["we", "are", ..] | ["we", "re", ..]
    ) || first_person_verb
        || (words.first() == Some(&"als")
            && words.contains(&"wir")
            && !words
                .windows(2)
                .any(|pair| pair == ["suchen", "wir"] || pair == ["wir", "suchen"]))
        || leading_name(sentence).is_some_and(|name| !role_title_opening(sentence, name))
}

/// The third-person phrase that completes "{name} ...", or `None`.
fn phrase(sentence: &str, name: Option<&str>) -> Option<String> {
    let mut text = sentence.trim();
    if let Some(rest) = name.and_then(|name| text.strip_prefix(name)) {
        if rest.starts_with(char::is_whitespace) {
            text = rest.trim_start();
        }
    }
    let text = text.strip_suffix('.').unwrap_or(text).trim_end();
    let (first, rest) = text.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let third_person = |word: &str| VERBS.iter().any(|(_, third)| *third == word);
    let result = match first.to_lowercase().as_str() {
        "we" => {
            let (verb, tail) = rest.split_once(char::is_whitespace)?;
            let verb = verb.to_lowercase();
            if verb == "are" {
                format!("is {}", tail.trim_start())
            } else {
                let (_, third) = VERBS.iter().find(|(base, _)| *base == verb)?;
                format!("{third} {}", tail.trim_start())
            }
        }
        "we're" | "we’re" => format!("is {rest}"),
        _ if matches!(first, "is" | "are") || third_person(first) => text.to_owned(),
        _ => return None,
    };
    let first_person = result
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| matches!(word, "we" | "We" | "our" | "Our" | "us" | "Us" | "I"));
    (!first_person && plain_focus(&result)).then_some(result)
}

/// The phrase for a description read from a company website: the step-7
/// rules applied to its first sentence. `None` for German text.
pub(crate) fn website_focus(description: &str, name: Option<&str>) -> Option<String> {
    if text_language(description) == Some(DocumentLanguage::German) {
        return None;
    }
    let end = description
        .match_indices(['.', '!', '?'])
        .map(|(index, _)| index + 1)
        .find(|end| description[*end..].starts_with(char::is_whitespace))
        .unwrap_or(description.len());
    let sentence = description[..end].trim_end_matches(['!', '?']);
    phrase(sentence, name).or_else(|| phrase(sentence, leading_name(sentence)))
}

pub(crate) fn cap(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut capped: String = text.chars().take(max - 1).collect();
    capped.push('…');
    capped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suggest(posting: &str) -> Suggestion {
        from_posting(posting)
    }

    const INNOSOLV: &str = include_str!("fixtures/examples/innosolv/posting.txt");

    #[test]
    fn a_linkedin_copy_gives_the_company_from_line_one_and_the_role_from_line_two() {
        let suggestion = suggest(INNOSOLV);
        assert_eq!(suggestion.name.as_deref(), Some("InnoSolv GmbH"));
        assert_eq!(
            suggestion.role.as_deref(),
            Some("Softwareentwickler – KI / Automationen / interne Tools")
        );
        // "About the job" names no company, so there is no company section.
        assert_eq!(suggestion.focus, None);
        assert_eq!(suggestion.source_text, None);
        assert!(!suggestion.german_section);
    }

    #[test]
    fn gender_markers_are_stripped_from_the_role() {
        for (role, stripped) in [
            ("Softwareentwickler (m/w/d)", "Softwareentwickler"),
            ("Data Engineer (f/m/x)", "Data Engineer"),
            ("Data Engineer (all genders)", "Data Engineer"),
            ("Data Engineer (Alle Geschlechter)", "Data Engineer"),
            ("Data Engineer (m/w/div)", "Data Engineer"),
            ("Data Engineer (w/m/d)", "Data Engineer"),
            ("Data Engineer (M/W/D)", "Data Engineer"),
            ("Data Engineer (m / w / d)", "Data Engineer"),
            ("Data Engineer (m/f/d/x)", "Data Engineer"),
            ("Data Engineer (gn*)", "Data Engineer"),
            ("Data Engineer (gn)", "Data Engineer"),
            ("Data Engineer (*)", "Data Engineer"),
            ("Data Engineer (x)", "Data Engineer"),
            ("Data Engineer - m/w/d", "Data Engineer"),
            ("Data Engineer – m/w/d", "Data Engineer"),
            ("Engineer (Remote)", "Engineer (Remote)"),
            ("Engineer (m)", "Engineer (m)"),
            ("Engineer (m/w/d/x/div)", "Engineer (m/w/d/x/div)"),
            ("Engineer - x", "Engineer - x"),
            ("Engineer  (Remote)", "Engineer  (Remote)"),
            (
                "C++ Developer (f/m/x) – Embedded",
                "C++ Developer – Embedded",
            ),
            (
                "Softwareentwickler (m/w/d) – KI / Automationen / interne Tools",
                "Softwareentwickler – KI / Automationen / interne Tools",
            ),
            ("(m/w/d)", ""),
        ] {
            assert_eq!(strip_gender(role), stripped, "{role:?}");
        }
    }

    #[test]
    fn a_role_that_is_only_a_gender_marker_is_left_empty() {
        for posting in ["(m/w/d)\n\nWe build tools.", "Contoso GmbH\n(m/w/d)"] {
            assert_eq!(suggest(posting).role, None, "{posting:?}");
        }
        assert_eq!(
            suggest("Contoso GmbH\n(m/w/d)").name.as_deref(),
            Some("Contoso GmbH"),
            "the company name is never altered"
        );
        let at = suggest("Data Engineer (m/w/d) at Contoso");
        assert_eq!(
            (at.name.as_deref(), at.role.as_deref()),
            (Some("Contoso"), Some("Data Engineer")),
            "the \"at\" rule strips the role too"
        );
    }

    #[test]
    fn the_first_two_lines_are_company_and_role_unless_their_shape_says_otherwise() {
        for (posting, name, role) in [
            (
                "Contoso AG\n\nData Engineer\n\nBerlin · 2 days ago",
                Some("Contoso AG"),
                Some("Data Engineer"),
            ),
            (
                "Contoso\nData Engineer\nBerlin, Germany · 3 weeks ago · 12 applicants",
                Some("Contoso"),
                Some("Data Engineer"),
            ),
            (
                "Contoso\nData Engineer\n\nAbout the job\nYou will build pipelines.",
                Some("Contoso"),
                Some("Data Engineer"),
            ),
            // No signal is needed (owner's decision A2), so a title followed
            // by a short line reads as company and role.
            (
                "Senior Engineer\nRemote\n\nWe build tools for farms.",
                Some("Senior Engineer"),
                Some("Remote"),
            ),
            (
                "**Contoso Ltd**\n## Data Engineer",
                Some("Contoso Ltd"),
                Some("Data Engineer"),
            ),
            // Fallback: the "Role at Company" rule wins.
            (
                "Data Engineer at Contoso\nBerlin · 2 days ago",
                Some("Contoso"),
                Some("Data Engineer"),
            ),
            // Fallback: line 2 is a sentence, a heading or a " · " line.
            ("Contoso GmbH\nWe are hiring.\n", None, Some("Contoso GmbH")),
            (
                "Contoso GmbH\nResponsibilities:",
                None,
                Some("Contoso GmbH"),
            ),
            ("Contoso GmbH\nRequirements", None, Some("Contoso GmbH")),
            (
                "Contoso GmbH\nBerlin · Remote · 2 days ago",
                None,
                Some("Contoso GmbH"),
            ),
            // Fallback: line 1 is a sentence or longer than eight words.
            (
                "We are hiring!\nData Engineer",
                None,
                Some("We are hiring!"),
            ),
            // A legal form written with a full stop ends line 1 with '.', so
            // the line reads as a sentence and gives no role.
            ("Contoso Inc.\nData Engineer", None, None),
            (
                "One two three four five six seven eight nine\nData Engineer",
                None,
                Some("One two three four five six seven eight nine"),
            ),
            // Fallback: only one line.
            ("Contoso GmbH", None, Some("Contoso GmbH")),
            // Layout: a value that is not plain stays empty, with no fallback.
            ("Contoso | Jobs\nData Engineer", None, Some("Data Engineer")),
            (
                "Contoso GmbH\nData Engineer [Remote]",
                Some("Contoso GmbH"),
                None,
            ),
        ] {
            let suggestion = suggest(posting);
            assert_eq!(suggestion.name.as_deref(), name, "{posting}");
            assert_eq!(suggestion.role.as_deref(), role, "{posting}");
        }
    }

    #[test]
    fn in_the_two_line_layout_line_one_wins_over_an_about_heading() {
        let posting =
            "Contoso GmbH\nData Engineer\n\nAbout Contoso:\nContoso builds tools for retailers.";
        let suggestion = suggest(posting);
        assert_eq!(suggestion.name.as_deref(), Some("Contoso GmbH"));
        assert_eq!(suggestion.role.as_deref(), Some("Data Engineer"));
        assert_eq!(
            suggestion.focus.as_deref(),
            Some("builds tools for retailers")
        );
        // The section's leading name does not fill the company field, but
        // the phrase may still strip it.
        let posting = "Northwind | Jobs\nData Engineer\n\nAbout us:\nNorthwind is a bakery.";
        let suggestion = suggest(posting);
        assert_eq!(suggestion.name, None);
        assert_eq!(suggestion.focus.as_deref(), Some("is a bakery"));
    }

    #[test]
    fn about_heading_names_the_company_and_strips_it_from_the_phrase() {
        let posting = "Senior Frontend Developer at Acme Payments\n\nAbout Acme Payments:\nAcme Payments builds payment infrastructure for online marketplaces. We work from Vienna and Berlin. We are 80 people.\n\nRequirements:\n- 5+ years of React";
        assert_eq!(
            suggest(posting),
            Suggestion {
                name: Some("Acme Payments".into()),
                role: Some("Senior Frontend Developer".into()),
                focus: Some("builds payment infrastructure for online marketplaces".into()),
                source_text: Some(
                    "Acme Payments builds payment infrastructure for online marketplaces. We work from Vienna and Berlin."
                        .into()
                ),
                german_section: false,
                german_excerpt: None,
                website_candidates: vec![],
            }
        );
    }

    #[test]
    fn first_person_openings_in_the_verb_table_become_third_person() {
        for (sentence, focus) in [
            (
                "We build tools for small farms.",
                "builds tools for small farms",
            ),
            (
                "We are a logistics software company based in Graz.",
                "is a logistics software company based in Graz",
            ),
            (
                "We're the team behind the Northwind route planner.",
                "is the team behind the Northwind route planner",
            ),
            ("We’re a payments company.", "is a payments company"),
            (
                "We provide insurance software for brokers.",
                "provides insurance software for brokers",
            ),
            (
                "We power checkout for 2,000 shops.",
                "powers checkout for 2,000 shops",
            ),
            (
                "we serve hospitals across Austria.",
                "serves hospitals across Austria",
            ),
        ] {
            let posting =
                format!("Backend Engineer\n\nAbout us:\n{sentence}\n\nRequirements:\n- Rust");
            let suggestion = suggest(&posting);
            assert_eq!(suggestion.focus.as_deref(), Some(focus), "{sentence}");
            assert_eq!(suggestion.name, None, "{sentence}");
            assert_eq!(suggestion.role.as_deref(), Some("Backend Engineer"));
        }
    }

    #[test]
    fn third_person_sentences_are_kept_after_the_known_name() {
        for (posting, name, focus) in [
            (
                "Data Engineer at Contoso\n\nWho we are:\nContoso provides analytics for retailers.",
                "Contoso",
                "provides analytics for retailers",
            ),
            (
                "## Who we are\nNorthwind & Sons 2 is a family-run maker of garden tools.",
                "Northwind & Sons 2",
                "is a family-run maker of garden tools",
            ),
            (
                "Company overview: Fabrikam Labs are building tools for chemists.",
                "Fabrikam Labs",
                "are building tools for chemists",
            ),
        ] {
            let suggestion = suggest(posting);
            assert_eq!(suggestion.name.as_deref(), Some(name), "{posting}");
            assert_eq!(suggestion.focus.as_deref(), Some(focus), "{posting}");
        }
    }

    #[test]
    fn first_person_text_outside_the_table_gives_no_phrase_but_keeps_the_source() {
        for sentence in [
            "We believe software should be boring.",
            "Our mission is to make payroll simple.",
            "We build tools for our customers.",
            "We help teams like us ship faster.",
            "At Acme, we build payment tools.",
            "Acme builds payment tools.",
            "We are",
        ] {
            let posting = format!("Engineer\n\nAbout us:\n{sentence}");
            let suggestion = suggest(&posting);
            assert_eq!(suggestion.focus, None, "{sentence}");
            assert_eq!(suggestion.name, None, "{sentence}");
            assert_eq!(
                suggestion.source_text.as_deref(),
                Some(sentence),
                "{sentence}"
            );
        }
    }

    #[test]
    fn no_company_section_or_an_empty_heading_suggests_only_the_title() {
        for posting in [
            "Platform Engineer\n\nRequirements:\n- Kubernetes\n- Terraform",
            "Platform Engineer\n\nAbout us:\nRequirements:\n- Kubernetes",
            "Platform Engineer\n\nAbout the role:\nYou will run our clusters.",
        ] {
            assert_eq!(
                suggest(posting),
                Suggestion {
                    role: Some("Platform Engineer".into()),
                    ..Suggestion::default()
                },
                "{posting}"
            );
        }
    }

    #[test]
    fn a_german_section_is_flagged_and_gives_no_phrase() {
        let posting = "Softwareentwickler (m/w/d)\n\nÜber uns:\nWir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik. Mit unseren Kunden arbeiten wir eng und partnerschaftlich zusammen.";
        let suggestion = suggest(posting);
        assert!(suggestion.german_section);
        assert_eq!(suggestion.focus, None);
        assert_eq!(
            serde_json::to_value(&suggestion).unwrap()["germanExcerpt"],
            "Wir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik."
        );
        assert_eq!(suggestion.name, None);
        assert_eq!(suggestion.role.as_deref(), Some("Softwareentwickler"));
        assert!(suggestion
            .source_text
            .as_deref()
            .is_some_and(|text| text.starts_with("Wir sind ein")));
    }

    #[test]
    fn a_company_paragraph_under_about_the_job_gives_a_german_excerpt() {
        let posting = "Frontend-Entwicklerin\n\nÜber den Job\nAls Hersteller von Europas führender CRM-Plattform entwickeln wir Software für Handel und Vertrieb in der ganzen Region. Mit unseren Kunden arbeiten wir eng und partnerschaftlich zusammen.\n\nDeine Aufgaben\nDu baust neue Oberflächen für unsere Kunden.\n\nAnforderungen:\n- Erfahrung mit HTML und CSS";
        let suggestion = suggest(posting);
        assert!(suggestion.german_section);
        assert_eq!(suggestion.focus, None);
        assert_eq!(
            serde_json::to_value(&suggestion).unwrap()["germanExcerpt"],
            "Als Hersteller von Europas führender CRM-Plattform entwickeln wir Software für Handel und Vertrieb in der ganzen Region."
        );
        // The English wrapper heading with a "Wir sind ..." paragraph counts too.
        let posting = "Entwicklerin\n\nAbout the job\nWir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik. Mit unseren Kunden arbeiten wir eng und partnerschaftlich zusammen.\n\nDeine Aufgaben\nDu baust neue Oberflächen.";
        let suggestion = suggest(posting);
        assert!(suggestion.german_section);
        assert_eq!(
            serde_json::to_value(&suggestion).unwrap()["germanExcerpt"],
            "Wir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik."
        );
    }

    #[test]
    fn a_company_paragraph_under_about_the_job_gives_focus_and_source_text() {
        let posting = "Backend Engineer\n\nAbout the job\nWe are a logistics software company based in Graz. We build tools for small farms.\n\nYour responsibilities\nYou will design dashboards for our customers.";
        let suggestion = suggest(posting);
        assert_eq!(
            suggestion.focus.as_deref(),
            Some("is a logistics software company based in Graz")
        );
        assert_eq!(
            suggestion.source_text.as_deref(),
            Some(
                "We are a logistics software company based in Graz. We build tools for small farms."
            )
        );
        assert!(!suggestion.german_section);
        assert_eq!(suggestion.german_excerpt, None);
        // A paragraph naming the company ("<Name> is ...") counts too.
        let posting = "Backend Engineer\n\nAbout the job\nNorthwind is a logistics software company based in Graz. We build tools for small farms.\n\nYour responsibilities\nYou will design dashboards for our customers.";
        let suggestion = suggest(posting);
        assert_eq!(suggestion.name.as_deref(), Some("Northwind"));
        assert_eq!(
            suggestion.focus.as_deref(),
            Some("is a logistics software company based in Graz")
        );
        assert_eq!(
            suggestion.source_text.as_deref(),
            Some(
                "Northwind is a logistics software company based in Graz. We build tools for small farms."
            )
        );
        assert!(!suggestion.german_section);
        assert_eq!(suggestion.german_excerpt, None);
    }

    #[test]
    fn wir_entwickeln_and_we_develop_openings_under_about_the_job_give_a_company_section() {
        let posting = "Entwicklerin\n\nAbout the job\nWir entwickeln Software für Handel und Vertrieb in der ganzen Region und arbeiten eng mit unseren Kunden zusammen. Mit unseren Kunden arbeiten wir eng und partnerschaftlich zusammen.\n\nDeine Aufgaben\nDu baust neue Oberflächen.";
        let suggestion = suggest(posting);
        assert!(suggestion.german_section);
        assert_eq!(suggestion.focus, None);
        assert_eq!(
            serde_json::to_value(&suggestion).unwrap()["germanExcerpt"],
            "Wir entwickeln Software für Handel und Vertrieb in der ganzen Region und arbeiten eng mit unseren Kunden zusammen."
        );
        for (sentence, focus) in [
            (
                "We develop logistics software for small farms.",
                "develops logistics software for small farms",
            ),
            (
                "We build tools for small farms.",
                "builds tools for small farms",
            ),
        ] {
            let posting = format!(
                "Backend Engineer\n\nAbout the job\n{sentence}\n\nYour responsibilities\nYou will design dashboards."
            );
            let suggestion = suggest(&posting);
            assert_eq!(suggestion.focus.as_deref(), Some(focus), "{sentence}");
            assert_eq!(
                suggestion.source_text.as_deref(),
                Some(sentence),
                "{sentence}"
            );
            assert!(!suggestion.german_section, "{sentence}");
            assert_eq!(suggestion.german_excerpt, None, "{sentence}");
        }
    }

    #[test]
    fn company_paragraph_without_any_heading_gives_a_company_section() {
        let posting = "Entwicklerin\n\nWir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik. Mit unseren Kunden arbeiten wir eng und partnerschaftlich zusammen.\n\nDeine Aufgaben\nDu baust neue Oberflächen.";
        let suggestion = suggest(posting);
        assert!(suggestion.german_section);
        assert_eq!(suggestion.focus, None);
        assert_eq!(
            serde_json::to_value(&suggestion).unwrap()["germanExcerpt"],
            "Wir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik."
        );
        assert_eq!(
            suggestion.source_text.as_deref(),
            Some(
                "Wir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik. Mit unseren Kunden arbeiten wir eng und partnerschaftlich zusammen."
            )
        );
        let posting = "Backend Engineer\n\nWe are a logistics software company based in Graz. We build tools for small farms.\n\nYour responsibilities\nYou will design dashboards for our customers.";
        let suggestion = suggest(posting);
        assert_eq!(
            suggestion.focus.as_deref(),
            Some("is a logistics software company based in Graz")
        );
        assert_eq!(
            suggestion.source_text.as_deref(),
            Some(
                "We are a logistics software company based in Graz. We build tools for small farms."
            )
        );
        assert!(!suggestion.german_section);
        assert_eq!(suggestion.german_excerpt, None);
    }

    #[test]
    fn wrapper_after_a_role_or_requirements_heading_gives_no_company_section() {
        for posting in [
            "Engineer\n\nRequirements:\n- Rust and SQL\n\nAbout the job\nWir sind ein mittelständisches Unternehmen aus der Region und entwickeln seit 20 Jahren Software für die Logistik.\n\nDeine Aufgaben\nDu baust neue Oberflächen.",
            "Engineer\n\nYour responsibilities\nYou will design dashboards.\n\nAbout the job\nWe are a logistics software company based in Graz. We build tools for small farms.",
        ] {
            assert_eq!(
                suggest(posting),
                Suggestion {
                    role: Some("Engineer".into()),
                    ..Suggestion::default()
                },
                "{posting}"
            );
        }
    }

    #[test]
    fn role_title_opening_under_about_the_job_gives_no_company_section() {
        for posting in [
            "Engineer\n\nAbout the job\nBackend Engineer is responsible for building dashboards for our customers.\n\nRequirements:\n- Rust",
            "Engineer\n\nAbout the job\nSenior Developer is responsible for building dashboards for our customers.\n\nRequirements:\n- Rust",
        ] {
            assert_eq!(
                suggest(posting),
                Suggestion {
                    role: Some("Engineer".into()),
                    ..Suggestion::default()
                },
                "{posting}"
            );
        }
    }

    #[test]
    fn role_or_requirements_text_under_about_the_job_gives_no_company_section() {
        for posting in [
            "Engineer\n\nAbout the job\nYou will build dashboards for our customers.\n\nRequirements:\n- Rust",
            "Engineer\n\nAbout the job\nDu bringst Erfahrung mit Rust und SQL mit.\n\nDeine Aufgaben\nDu baust neue Oberflächen.",
            "Engineer\n\nAbout the job\nWir suchen eine Entwicklerin oder einen Entwickler für unser Team.\n\nDeine Aufgaben\nDu baust neue Oberflächen.",
            "Engineer\n\nAbout the job\nWir sind auf der Suche nach einer Backend-Entwicklerin.\n\nDeine Aufgaben\nDu baust neue Oberflächen.",
            "Engineer\n\nAbout the job\nWe are looking for a backend engineer to build dashboards for our customers.\n\nYour responsibilities\nYou will design dashboards.",
            "Engineer\n\nRequirements:\n- Rust and SQL",
        ] {
            assert_eq!(
                suggest(posting),
                Suggestion {
                    role: Some("Engineer".into()),
                    ..Suggestion::default()
                },
                "{posting}"
            );
        }
    }

    #[test]
    fn german_excerpt_requires_a_recognized_section_and_german_wording() {
        let excerpt =
            |posting| serde_json::to_value(suggest(posting)).unwrap()["germanExcerpt"].clone();
        assert_eq!(
            excerpt("Entwicklerin\n\nÜber uns:\nWir entwickeln Software für Unternehmen."),
            "Wir entwickeln Software für Unternehmen."
        );
        assert_eq!(
            excerpt("Entwicklerin\n\nÜber uns:\nKieselwerk Energie entwickelt Software für kommunale Energieteams."),
            "Kieselwerk Energie entwickelt Software für kommunale Energieteams."
        );
        for posting in [
            "Entwicklerin\n\nAnforderungen:\nWir entwickeln Software für Unternehmen.",
            "Entwicklerin\n\nÜber uns:\nWe build software for our customers.",
            "Entwicklerin\n\nÜber uns:\nDigital Tools.",
        ] {
            assert!(excerpt(posting).is_null(), "{posting}");
        }
    }

    #[test]
    fn title_line_rules() {
        for (first_line, role, name) in [
            (
                "Senior Engineer at 1&1 Versatel",
                Some("Senior Engineer"),
                Some("1&1 Versatel"),
            ),
            (
                "# Frontend Developer at Acme",
                Some("Frontend Developer"),
                Some("Acme"),
            ),
            ("**Frontend Developer**", Some("Frontend Developer"), None),
            (
                "Engineer for systems at scale",
                Some("Engineer for systems at scale"),
                None,
            ),
            ("Join our team at Acme.", None, Some("Acme")),
            ("We are hiring.", None, None),
            ("About us:", None, None),
            ("Requirements", None, None),
            ("Job title:", None, None),
            ("Engineer | Acme", None, None),
        ] {
            let suggestion = suggest(&format!("{first_line}\n\nRequirements:\n- Rust"));
            assert_eq!(suggestion.role.as_deref(), role, "{first_line}");
            assert_eq!(suggestion.name.as_deref(), name, "{first_line}");
        }
        let long = "Engineer ".repeat(14);
        assert!(long.trim().chars().count() > ROLE_MAX);
        assert_eq!(suggest(&format!("{long}at Acme")).role, None);
        assert_eq!(suggest(&format!("{long}at Acme")).name, None);
    }

    #[test]
    fn name_precedence_is_about_heading_then_title_then_sentence() {
        let posting = "Engineer at Title Co\n\nAbout Heading Co:\nSentence Co is a bakery.";
        assert_eq!(suggest(posting).name.as_deref(), Some("Heading Co"));
        let posting = "Engineer at Title Co\n\nAbout us:\nSentence Co is a bakery.";
        assert_eq!(suggest(posting).name.as_deref(), Some("Title Co"));
        // The phrase strips only a name the sentence starts with.
        assert_eq!(suggest(posting).focus, None);
        let posting = "Engineer\n\nAbout us:\nSentence Co is a bakery.";
        let suggestion = suggest(posting);
        assert_eq!(suggestion.name.as_deref(), Some("Sentence Co"));
        assert_eq!(suggestion.focus.as_deref(), Some("is a bakery"));
    }

    #[test]
    fn over_long_text_is_capped_or_dropped() {
        let sentence = format!("We build {} for farms.", "tools ".repeat(40).trim());
        assert!(sentence.chars().count() > FOCUS_MAX);
        let suggestion = suggest(&format!("Engineer\n\nAbout us:\n{sentence}"));
        assert_eq!(suggestion.focus, None);
        assert_eq!(suggestion.source_text.as_deref(), Some(sentence.as_str()));

        let sentence = format!("We build {} for farms.", "tools ".repeat(100).trim());
        let suggestion = suggest(&format!("Engineer\n\nAbout us:\n{sentence}"));
        let source = suggestion.source_text.unwrap();
        assert_eq!(source.chars().count(), SOURCE_TEXT_MAX);
        assert!(source.ends_with('…'));
        assert!(sentence.starts_with(source.trim_end_matches('…')));

        // A heading or title line cannot carry a name over the cap (headings
        // are at most 120 bytes), but a sentence can.
        let name = "Acme ".repeat(25);
        assert!(name.trim().chars().count() > NAME_MAX);
        let suggestion = suggest(&format!("Engineer\n\nAbout us:\n{name}is a shop."));
        assert_eq!(suggestion.name, None);
        assert_eq!(suggestion.focus, None);
    }

    #[test]
    fn a_posting_at_the_size_limit_is_handled() {
        let head =
            "Engineer at Acme\n\nAbout Acme:\nAcme builds tools for farms.\n\nRequirements:\n";
        let mut posting = String::from(head);
        while posting.len() < 1024 * 1024 {
            posting.push_str("- Rust and SQL.\n");
        }
        posting.truncate(1024 * 1024);
        assert!(crate::storage::validate_submission(&posting, 0).is_ok());
        let suggestion = suggest(&posting);
        assert_eq!(suggestion.name.as_deref(), Some("Acme"));
        assert_eq!(suggestion.focus.as_deref(), Some("builds tools for farms"));
        posting.push('x');
        assert!(crate::storage::validate_submission(&posting, 0).is_err());
    }

    #[test]
    fn plain_values_reject_markup_lines_and_links() {
        for (value, ok) in [
            ("Acme Payments", true),
            ("1&1 Versatel", true),
            ("Über Solutions", true),
            (" Acme", false),
            ("-Acme", false),
            ("Acme\nInc", false),
            ("Acme\u{2028}Inc", false),
            ("Acme <b>", false),
            ("Acme [x]", false),
            ("Acme | Jobs", false),
            ("Acme *", false),
            ("Acme `x`", false),
            ("Acme _new_", false),
            ("Acme ~old~", false),
            ("Acme\\Corp", false),
            ("AT&amp;T", false),
            ("AT&#38;T", false),
            ("Procter & Gamble", true),
            ("A&B; C", false),
            ("A & B; C", true),
        ] {
            assert_eq!(plain_value(value, NAME_MAX), ok, "{value:?}");
        }
        assert!(plain_value(&"a".repeat(NAME_MAX), NAME_MAX));
        assert!(!plain_value(&"a".repeat(NAME_MAX + 1), NAME_MAX));
        for (focus, ok) in [
            ("builds payment infrastructure", true),
            ("is a company in Graz", true),
            ("weaves carpets", true),
            ("We build tools", false),
            ("we're a team", false),
            ("our tools", false),
            ("I build", false),
            ("builds https tools", false),
            ("runs www.example.com", false),
        ] {
            assert_eq!(plain_focus(focus), ok, "{focus}");
        }
    }

    #[test]
    fn the_suggestion_serialises_in_camel_case() {
        let value = serde_json::to_value(Suggestion::default()).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "name": null, "role": null, "focus": null, "sourceText": null,
                "germanSection": false, "websiteCandidates": []
            })
        );
    }

    #[test]
    fn posting_links_become_website_candidates() {
        let posting = "Data Engineer at Contoso

About Contoso:
Contoso builds data platforms for hospitals. See https://www.contoso-health.com/about.

Apply via https://contoso.recruitee.com/o/data-engineer or write to jobs@contoso-health.com.";
        assert_eq!(
            suggest(posting).website_candidates,
            vec!["contoso-health.com".to_string()]
        );
    }

    #[test]
    fn website_focus_uses_the_first_sentence_and_skips_german() {
        for (description, name, focus) in [
            (
                "Acme Robotics builds warehouse robots. Founded in 2009.",
                Some("Acme Robotics"),
                Some("builds warehouse robots"),
            ),
            (
                "We build tools for small farms! Join us.",
                None,
                Some("builds tools for small farms"),
            ),
            (
                "Northwind Traders is a wholesale company based in Linz.",
                None,
                Some("is a wholesale company based in Linz"),
            ),
            (
                "Software for people who love logistics.",
                Some("Acme"),
                None,
            ),
            (
                "Acme builds Software für die Logistik und den Handel in der Region, mit dem Ziel, die Arbeit zu vereinfachen.",
                Some("Acme"),
                None,
            ),
        ] {
            assert_eq!(
                website_focus(description, name).as_deref(),
                focus,
                "{description}"
            );
        }
    }
}
