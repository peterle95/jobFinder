use super::{matching, DocumentLanguage, PreparedInput, Requirement};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Paragraph {
    pub(super) title: String,
    pub(super) line: usize,
    slot: Slot,
    #[serde(skip)]
    pub(super) text: String,
}

#[derive(Default)]
pub(super) struct Selection {
    pub(super) motivation: Option<Paragraph>,
    pub(super) closing: Option<Paragraph>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Slot {
    Motivation,
    Closing,
}

fn metadata(line: &str) -> Option<(DocumentLanguage, Slot, BTreeSet<&str>)> {
    let (mut language, mut slot, mut topics) = (None, None, None);
    for field in line.split('|') {
        let (key, value) = field.split_once(':')?;
        match (key.trim(), value.trim()) {
            ("lang", "en") if language.is_none() => language = Some(DocumentLanguage::English),
            ("lang", "de") if language.is_none() => language = Some(DocumentLanguage::German),
            ("slot", "motivation") if slot.is_none() => slot = Some(Slot::Motivation),
            ("slot", "closing") if slot.is_none() => slot = Some(Slot::Closing),
            ("topics", value) if topics.is_none() => {
                let keys: BTreeSet<_> = value.split(',').map(str::trim).collect();
                if !keys.iter().all(|key| matching::is_topic(key)) {
                    return None;
                }
                topics = Some(keys);
            }
            _ => return None,
        }
    }
    Some((language?, slot?, topics.unwrap_or_default()))
}

fn invalid_prose_line(line: &str) -> bool {
    if line.starts_with("    ")
        || line
            .chars()
            .take_while(|ch| ch.is_whitespace())
            .any(|ch| ch == '\t')
    {
        return true;
    }
    let line = line.trim();
    let after_digits = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let ordered = after_digits.len() < line.len()
        && after_digits
            .strip_prefix(['.', ')'])
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    let markers: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    let divider = markers.chars().next().is_some_and(|ch| {
        matches!(ch, '-' | '=') && markers.chars().all(|item| item == ch)
            || matches!(ch, '*' | '_')
                && markers.len() >= 3
                && markers.chars().all(|item| item == ch)
    });
    line.is_empty()
        || line.starts_with(['#', '>', '<'])
        || ordered
        || divider
        || line.starts_with("```")
        || line.starts_with("~~~")
        || line
            .strip_prefix(['-', '*', '+'])
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        || (line.starts_with('[') && line.contains("]:"))
        || (markers.contains('|') && markers.chars().all(|ch| matches!(ch, '|' | ':' | '-')))
        || line.split('{').skip(1).any(|part| {
            part.split_once('}').is_some_and(|(name, _)| {
                let name = name.trim();
                !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            })
        })
}

pub(super) fn select(
    input: PreparedInput<&[u8]>,
    language: DocumentLanguage,
    posting: &str,
    criteria: &[Requirement],
    company: Option<&str>,
) -> (Selection, Vec<String>) {
    let mut warnings = Vec::new();
    let mut selection = Selection::default();
    let text = match input {
        PreparedInput::NotConfigured => return (selection, warnings),
        PreparedInput::Unavailable => None,
        PreparedInput::Captured(bytes) => std::str::from_utf8(bytes).ok(),
    };
    let Some(text) = text else {
        warnings.push("Prepared Paragraphs could not be read as UTF-8 Markdown. Used the usual letter wording instead.".into());
        return (selection, warnings);
    };
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<_> = text.split('\n').collect();
    let headings: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.strip_prefix("## ").map(|title| (index, title.trim())))
        .collect();
    if headings.is_empty() && !text.trim().is_empty() {
        warnings.push("Prepared Paragraphs: no entries with a ## title (line 1).".into());
    }
    let inferred = company
        .is_none()
        .then(|| crate::company::from_posting(posting));
    let company = company.or_else(|| inferred.as_ref()?.name.as_deref());
    let body = crate::evaluation::posting_body(posting);
    let keys: BTreeSet<_> = body
        .iter()
        .map(|segment| segment.text.as_str())
        .chain(criteria.iter().map(|criterion| criterion.title.as_str()))
        .flat_map(|text| matching::topic_keys(text, company))
        .collect();
    let (mut motivation_score, mut closing_score) = (None, None);
    for (entry, &(index, title)) in headings.iter().enumerate() {
        let end = headings.get(entry + 1).map_or(lines.len(), |next| next.0);
        let parsed = (|| {
            let [meta, blank, body @ ..] = &lines[index + 1..end] else {
                return None;
            };
            let (lang, slot, topics) = metadata(meta)?;
            let start = body.iter().position(|line| !line.trim().is_empty())?;
            let end = body.iter().rposition(|line| !line.trim().is_empty())?;
            let body = &body[start..=end];
            if title.is_empty()
                || !blank.trim().is_empty()
                || body.iter().any(|line| invalid_prose_line(line))
            {
                return None;
            }
            Some((lang, slot, topics, body))
        })();
        let Some((lang, slot, topics, body)) = parsed else {
            warnings.push(format!(
                "Skipped Prepared Paragraph {title} (line {}): invalid metadata or prose.",
                index + 1
            ));
            continue;
        };
        if lang != language {
            continue;
        }
        let score = topics.iter().filter(|topic| keys.contains(**topic)).count();
        let (target, previous) = match slot {
            Slot::Motivation => (&mut selection.motivation, &mut motivation_score),
            Slot::Closing => (&mut selection.closing, &mut closing_score),
        };
        if (!topics.is_empty() && score == 0) || previous.is_some_and(|best| best >= score) {
            continue;
        }
        *previous = Some(score);
        *target = Some(Paragraph {
            title: title.into(),
            line: index + 1,
            slot,
            text: body.join("\n").trim_end_matches('\r').to_owned(),
        });
    }
    (selection, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_language_and_slot_by_distinct_topics_then_file_order() {
        let input = "## German\nlang: de | slot: motivation | topics: internship, frontend\n\nNicht Englisch.\n\n\
                     ## Invalid\nlang: en | slot: motivation\n\nHello {Company}.\n\n\
                     ## First\nlang: en | slot: motivation | topics: frontend\n\nFirst prose.\n\n\
                     ## Best\nlang: en | slot: motivation | topics: frontend, internship\n\nBest  prose.\n\n\
                     ## Tie\nlang: en | slot: motivation | topics: frontend, internship\n\nLater prose.\n\n\
                     ## Closing\nlang: en | slot: closing\n\nAvailable in May.";
        let (selected, warnings) = select(
            PreparedInput::Captured(input.as_bytes()),
            super::super::DocumentLanguage::English,
            "Praktikum in the front end",
            &[],
            None,
        );
        assert_eq!(selected.motivation.unwrap().text, "Best  prose.");
        assert_eq!(selected.closing.unwrap().text, "Available in May.");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("Invalid (line 6)"));
    }

    #[test]
    fn rejects_nonprose_blocks_and_keeps_valid_sibling() {
        let input = concat!(
            "## Ordered\nlang: en | slot: motivation\n\n1. List item\n",
            "## Indented\nlang: en | slot: motivation\n\n    code()\n",
            "## Rule\nlang: en | slot: motivation\n\n---\n",
            "## HTML\nlang: en | slot: motivation\n\n<div>Not prose</div>\n",
            "## Valid\nlang: en | slot: motivation\n\nMy own prose."
        );
        let (selected, warnings) = select(
            PreparedInput::Captured(input.as_bytes()),
            DocumentLanguage::English,
            "",
            &[],
            None,
        );
        assert_eq!(selected.motivation.unwrap().text, "My own prose.");
        assert_eq!(warnings.len(), 4);
        for label in [
            "Ordered (line 1)",
            "Indented (line 5)",
            "Rule (line 9)",
            "HTML (line 13)",
        ] {
            assert!(
                warnings.iter().any(|warning| warning.contains(label)),
                "{warnings:?}"
            );
        }
    }

    #[test]
    fn readme_prepared_paragraphs_example_parses_verbatim() {
        let readme = include_str!("../../../README.md");
        let start = readme
            .find("```prepared-paragraphs")
            .expect("README documents a Prepared Paragraphs example");
        let rest = readme[start..]
            .split_once('\n')
            .expect("README Prepared Paragraphs example starts on its own line")
            .1;
        let example = rest
            .split("\n```")
            .next()
            .expect("README Prepared Paragraphs example is closed");
        for (language, motivation, closing) in [
            (
                DocumentLanguage::English,
                "I enjoy building accessible interfaces that stay fast and easy to use.",
                "I would be glad to talk about how my experience could help your team.",
            ),
            (
                DocumentLanguage::German,
                "Ich baue gerne zugängliche Oberflächen, die schnell und einfach zu nutzen sind.",
                "Ich freue mich auf ein Gespräch darüber, wie meine Erfahrung Ihrem Team helfen kann.",
            ),
        ] {
            let (selected, warnings) = select(
                PreparedInput::Captured(example.as_bytes()),
                language,
                "Praktikum in the front end",
                &[],
                None,
            );
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(selected.motivation.unwrap().text, motivation);
            assert_eq!(selected.closing.unwrap().text, closing);
        }
    }
}
