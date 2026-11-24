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
            Some(input.as_bytes()),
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
}
use super::{matching, DocumentLanguage, Requirement};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Paragraph {
    pub(super) title: String,
    pub(super) line: usize,
    slot: &'static str,
    #[serde(skip)]
    pub(super) text: String,
}

#[derive(Default)]
pub(super) struct Selection {
    pub(super) motivation: Option<Paragraph>,
    pub(super) closing: Option<Paragraph>,
}

fn metadata(line: &str) -> Option<(DocumentLanguage, bool, BTreeSet<&str>)> {
    let (mut language, mut closing, mut topics) = (None, None, None);
    for field in line.split('|') {
        let (key, value) = field.split_once(':')?;
        match (key.trim(), value.trim()) {
            ("lang", "en") if language.is_none() => language = Some(DocumentLanguage::English),
            ("lang", "de") if language.is_none() => language = Some(DocumentLanguage::German),
            ("slot", "motivation") if closing.is_none() => closing = Some(false),
            ("slot", "closing") if closing.is_none() => closing = Some(true),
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
    Some((language?, closing?, topics.unwrap_or_default()))
}

fn invalid_prose_line(line: &str) -> bool {
    let line = line.trim();
    line.is_empty()
        || line.starts_with(['#', '>'])
        || ["- ", "* ", "+ ", "```", "~~~"]
            .iter()
            .any(|marker| line.starts_with(marker))
        || line.split('{').skip(1).any(|part| {
            part.split_once('}').is_some_and(|(name, _)| {
                let name = name.trim();
                !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            })
        })
}

pub(super) fn select(
    bytes: Option<&[u8]>,
    language: DocumentLanguage,
    posting: &str,
    criteria: &[Requirement],
    company: Option<&str>,
) -> (Selection, Vec<String>) {
    let mut warnings = Vec::new();
    let mut selection = Selection::default();
    let Some(bytes) = bytes else {
        return (selection, warnings);
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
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
    let keys: BTreeSet<_> = std::iter::once(posting)
        .chain(criteria.iter().map(|criterion| criterion.title.as_str()))
        .flat_map(|text| matching::topic_keys(text, company))
        .collect();
    let mut scores = [None, None];
    for (entry, &(index, title)) in headings.iter().enumerate() {
        let end = headings.get(entry + 1).map_or(lines.len(), |next| next.0);
        let parsed = (|| {
            let [meta, blank, body @ ..] = &lines[index + 1..end] else {
                return None;
            };
            let (lang, closing, topics) = metadata(meta)?;
            let start = body.iter().position(|line| !line.trim().is_empty())?;
            let end = body.iter().rposition(|line| !line.trim().is_empty())?;
            let body = &body[start..=end];
            if title.is_empty()
                || !blank.trim().is_empty()
                || body.iter().any(|line| invalid_prose_line(line))
            {
                return None;
            }
            Some((lang, closing, topics, body))
        })();
        let Some((lang, closing, topics, body)) = parsed else {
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
        let previous = &mut scores[usize::from(closing)];
        if (!topics.is_empty() && score == 0) || previous.is_some_and(|best| best >= score) {
            continue;
        }
        *previous = Some(score);
        let slot = if closing {
            &mut selection.closing
        } else {
            &mut selection.motivation
        };
        *slot = Some(Paragraph {
            title: title.into(),
            line: index + 1,
            slot: if closing { "closing" } else { "motivation" },
            text: body.join("\n").trim_end_matches('\r').to_owned(),
        });
    }
    (selection, warnings)
}
