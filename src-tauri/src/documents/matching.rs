//! Offline English/German Evidence keys. These keys select source lines; they
//! never translate or rewrite them.

use super::{technologies, DocumentLanguage};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Key {
    Word(String),
    Concept(&'static str),
    Technology(&'static str),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Tokens {
    pub(super) keys: BTreeSet<Key>,
    exact_concepts: BTreeSet<&'static str>,
    terms: usize,
}

impl Tokens {
    pub(super) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub(super) fn is_standalone(&self) -> bool {
        self.terms == 1 && self.keys.len() == 1
    }

    pub(super) fn exact_match(&self, key: &Key, other: &Self) -> bool {
        match key {
            Key::Technology(_) => true,
            Key::Concept(key) => {
                self.exact_concepts.contains(key) && other.exact_concepts.contains(key)
            }
            Key::Word(_) => false,
        }
    }
}

pub(super) fn meaningful_tokens(text: &str) -> Tokens {
    let mut tokens = Tokens::default();
    let mut start = 0;
    // Match technology names on the original text, preserving the alias
    // list's case rules for words like Swift and Spring.
    for (span, technology) in technologies::mentions(text) {
        if technology == "React"
            && text[span.clone()].eq_ignore_ascii_case("react")
            && react_is_verb(&text[..span.start], &text[span.end..])
        {
            continue;
        }
        add_words(&normalize(&text[start..span.start]), &mut tokens);
        tokens.keys.insert(Key::Technology(technology));
        if let Some(&(_, concept)) = TECHNOLOGY_CONCEPTS
            .iter()
            .find(|(name, _)| *name == technology)
        {
            tokens.keys.insert(Key::Concept(concept));
            tokens.exact_concepts.insert(concept);
        }
        tokens.terms += 1;
        start = span.end;
    }
    add_words(&normalize(&text[start..]), &mut tokens);
    tokens
}

pub(super) fn evidence_tokens(text: &str) -> Tokens {
    let mut tokens = meaningful_tokens(text);
    // Tailwind CSS supports a CSS requirement. Expand only CV Evidence:
    // CSS alone must not satisfy a Tailwind requirement, and Matched
    // Technologies still require literal mentions in both sources.
    if tokens
        .keys
        .contains(&Key::Technology(technologies::TAILWIND_CSS))
    {
        tokens.keys.insert(Key::Technology(technologies::CSS));
    }
    tokens
}

pub(super) fn requirement_tokens(text: &str, language: Option<DocumentLanguage>) -> Tokens {
    let mut tokens = meaningful_tokens(text);
    if tokens.keys.iter().any(is_german_requirement_noise)
        && language.map_or_else(
            || {
                super::has_german_wording(text)
                    || text.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
                        let word = word.to_lowercase();
                        matches!(
                            word.as_str(),
                            "jahr"
                                | "jahre"
                                | "jahren"
                                | "berufserfahrung"
                                | "projekt"
                                | "projekte"
                                | "projekten"
                        ) || GERMAN_FILLER
                            .split_whitespace()
                            .any(|filler| filler == word)
                    })
            },
            |language| language == DocumentLanguage::German,
        )
    {
        tokens.keys.retain(|key| !is_german_requirement_noise(key));
    }
    tokens
}

fn is_german_requirement_noise(key: &Key) -> bool {
    matches!(key, Key::Word(word) if word == "relevant" || word.chars().all(|ch| ch.is_ascii_digit()))
}

// The alias remains case-insensitive for skills and technology lists.
// Clear verb uses must not earn the one-technology exception in Evidence.
fn react_is_verb(before: &str, after: &str) -> bool {
    before.split_whitespace().next_back().is_some_and(|word| {
        [
            "i", "we", "you", "they", "can", "could", "must", "should", "will",
        ]
        .iter()
        .any(|subject_or_modal| word.eq_ignore_ascii_case(subject_or_modal))
    }) || (before
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .is_empty()
        && after.split_whitespace().next().is_some_and(|word| {
            ["to", "quickly", "promptly"]
                .iter()
                .any(|modifier| word.eq_ignore_ascii_case(modifier))
        }))
}

fn normalize(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    for ch in text.chars().flat_map(char::to_lowercase) {
        match ch {
            'ä' => normalized.push_str("ae"),
            'ö' => normalized.push_str("oe"),
            'ü' => normalized.push_str("ue"),
            'ß' => normalized.push_str("ss"),
            _ => normalized.push(ch),
        }
    }
    normalized
}

const EXTRA_TOPICS: &[(&str, &[&str])] = &[
    (
        "internship",
        &[
            "internship",
            "internships",
            "praktikum",
            "praktika",
            "pflichtpraktikum",
        ],
    ),
    (
        "remote",
        &["remote", "homeoffice", "home office", "fernarbeit"],
    ),
];

pub(super) fn is_topic(topic: &str) -> bool {
    EXTRA_TOPICS.iter().any(|(key, _)| *key == topic)
        || concept_rows().any(|[key, ..]| key.trim_start_matches('*') == topic)
}

pub(super) fn topic_keys(text: &str, company: Option<&str>) -> BTreeSet<&'static str> {
    fn words(text: &str) -> Vec<&str> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect()
    }
    let text = normalize(text);
    let company = normalize(company.unwrap_or_default());
    let company = words(&company);
    let remaining = words(&text);
    let mut tokens = Vec::with_capacity(remaining.len());
    let mut rest = remaining.as_slice();
    while let Some((&first, tail)) = rest.split_first() {
        if !company.is_empty() && rest.starts_with(&company) {
            tokens.push("jobfinderboundary");
            rest = &rest[company.len()..];
        } else {
            tokens.push(first);
            rest = tail;
        }
    }
    let mut keys: BTreeSet<_> = meaningful_tokens(&tokens.join(" "))
        .keys
        .into_iter()
        .filter_map(|key| match key {
            Key::Concept(key) => Some(key),
            _ => None,
        })
        .collect();
    for &(key, forms) in EXTRA_TOPICS {
        if forms.iter().any(|form| {
            let form = words(form);
            tokens.windows(form.len()).any(|window| window == form)
        }) {
            keys.insert(key);
        }
    }
    keys
}

#[derive(Clone, Copy)]
struct Concept {
    key: &'static str,
    exact: bool,
    /// A verb phrase like "map workflows" still mentions its object, so it
    /// also carries the plain concepts of its words.
    keeps_words: bool,
}

#[derive(Default)]
struct Vocabulary {
    forms: BTreeMap<&'static str, Concept>,
    /// Longest heads first; a `None` head strips framing without counting it.
    heads: Vec<(&'static str, Option<Concept>)>,
    longest_form: usize,
}

const CONCEPTS: &str = include_str!("concepts.txt");
const EXPLICIT_COMPOUNDS: &[(&str, &[&str])] = &[
    ("softwareentwicklung", &["software", "develop"]),
    ("softwareentwicklungen", &["software", "develop"]),
    ("kundenportal", &["customer", "portal"]),
    ("kundenportale", &["customer", "portal"]),
    ("kundendaten", &["customer", "data"]),
    ("anwendungsentwicklung", &["application", "develop"]),
    ("softwarespezifikationen", &["software", "specification"]),
    ("restapi", &["rest", "api"]),
    ("restapis", &["rest", "api"]),
];
/// A CI service is itself continuous integration and delivery; an analytics
/// tool is itself analytics.
const TECHNOLOGY_CONCEPTS: &[(&str, &str)] = &[
    ("GitHub Actions", "ci-cd"),
    ("GitLab CI", "ci-cd"),
    ("Jenkins", "ci-cd"),
    ("Google Analytics", "analytics"),
    ("Matomo", "analytics"),
];
const FRAMING_HEADS: &[&str] = &[
    "kenntnissen",
    "kenntnisse",
    "kenntnis",
    "erfahrungen",
    "erfahrung",
];

impl Vocabulary {
    fn get() -> &'static Self {
        static TABLE: OnceLock<Vocabulary> = OnceLock::new();
        TABLE.get_or_init(|| {
            let mut table = Vocabulary::default();
            for [key, _, _, english, german, heads] in concept_rows() {
                let concept = Concept {
                    key: key.trim_start_matches('*'),
                    exact: key.starts_with('*'),
                    keeps_words: false,
                };
                for form in forms(english).chain(forms(german)) {
                    let (form, keeps_words) = keeping_words(form);
                    table.longest_form = table.longest_form.max(form.split(' ').count());
                    table.forms.insert(
                        form,
                        Concept {
                            keeps_words,
                            ..concept
                        },
                    );
                }
                table
                    .heads
                    .extend(forms(heads).map(|head| (head, Some(concept))));
            }
            table
                .heads
                .extend(FRAMING_HEADS.iter().map(|&head| (head, None)));
            table
                .heads
                .sort_by_key(|(head, _)| std::cmp::Reverse(head.len()));
            table
        })
    }

    fn add_word(&self, word: &str, tokens: &mut Tokens) {
        if is_noise(word) {
            return;
        }
        if let Some((_, keys)) = EXPLICIT_COMPOUNDS.iter().find(|(form, _)| *form == word) {
            tokens.keys.extend(keys.iter().map(|key| Key::Concept(key)));
            return;
        }
        // Treat closed component compounds like the curated Webkomponenten:
        // the qualifier is not a second requirement (e.g. UIKomponenten).
        if word.ends_with("komponenten") {
            tokens.keys.insert(Key::Concept("component"));
            return;
        }
        for &(head, concept) in &self.heads {
            let Some(front) = word.strip_suffix(head).filter(|front| !front.is_empty()) else {
                continue;
            };
            let front = self
                .forms
                .get(front)
                .or_else(|| self.forms.get(front.strip_suffix('s')?));
            if let Some(front) = front {
                tokens.keys.insert(Key::Concept(front.key));
                if front.exact {
                    tokens.exact_concepts.insert(front.key);
                }
            }
            if let Some(concept) = concept {
                tokens.keys.insert(Key::Concept(concept.key));
            }
            // Don't turn an unknown qualifier on e.g. "...kenntnisse" into
            // Evidence for a different skill.
            if concept.is_some() || front.is_some() {
                return;
            }
            break;
        }
        tokens.keys.insert(Key::Word(word.to_owned()));
    }
}

fn concept_rows() -> impl Iterator<Item = [&'static str; 6]> {
    CONCEPTS
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('|');
            let row = std::array::from_fn(|_| fields.next().expect("six fields per concept row"));
            assert!(
                fields.next().is_none(),
                "extra fields in concept row: {line}"
            );
            row
        })
}

pub(super) fn concept_label(key: &Key, german: bool) -> Option<&'static str> {
    let Key::Concept(key) = key else { return None };
    concept_rows().find_map(|[id, en, de, ..]| {
        (id.trim_start_matches('*') == *key).then_some(if german { de } else { en })
    })
}

fn forms(field: &str) -> impl Iterator<Item = &str> {
    field.split(',').filter(|form| !form.is_empty())
}

/// A trailing `+` marks a form that keeps the plain concepts of its words.
fn keeping_words(form: &str) -> (&str, bool) {
    form.strip_suffix('+')
        .map_or((form, false), |form| (form, true))
}

fn add_words(text: &str, tokens: &mut Tokens) {
    let table = Vocabulary::get();
    let mut words = Vec::new();
    let mut start = None;
    for (i, ch) in text.char_indices().chain([(text.len(), ' ')]) {
        if ch.is_alphanumeric() {
            start.get_or_insert(i);
        } else if let Some(start) = start.take() {
            words.push((start, &text[start..i]));
        }
    }

    let gap = |i: usize| &text[words[i].0 + words[i].1.len()..words[i + 1].0];
    let mut i = 0;
    while i < words.len() {
        tokens.terms += 1;
        let word = words[i].1;
        if let Some(&(_, next)) = words.get(i + 1) {
            let dotted = gap(i)
                .strip_prefix('.')
                .is_some_and(|rest| rest.chars().all(char::is_whitespace));
            let filler = match (word, next) {
                ("e", "g") | ("z", "b") => dotted,
                ("o", "ae") => dotted && text[words[i + 1].0 + next.len()..].starts_with('.'),
                ("oder", "aehnliches") => gap(i).trim().is_empty(),
                _ => false,
            };
            if filler {
                i += 2;
                continue;
            }
        }
        let mut best = table.forms.get(word).map(|concept| (i + 1, concept));
        if i + 1 < words.len() {
            let mut phrase = word.to_owned();
            for (j, &(_, next_word)) in words
                .iter()
                .enumerate()
                .take(words.len().min(i + table.longest_form))
                .skip(i + 1)
            {
                let separator = gap(j - 1).trim();
                if !(matches!(separator, "" | "-" | "‐" | "‑")
                    || (separator == "/" && word == "ci" && next_word == "cd" && j == i + 1))
                {
                    break;
                }
                phrase.push(' ');
                phrase.push_str(next_word);
                if let Some(concept) = table.forms.get(phrase.as_str()) {
                    best = Some((j + 1, concept));
                }
            }
        }
        if let Some((end, concept)) = best {
            tokens.keys.insert(Key::Concept(concept.key));
            if concept.exact {
                tokens.exact_concepts.insert(concept.key);
            }
            if concept.keeps_words {
                tokens.keys.extend(
                    words[i..end]
                        .iter()
                        .filter_map(|(_, word)| table.forms.get(word))
                        .map(|word| Key::Concept(word.key)),
                );
            }
            i = end;
        } else {
            table.add_word(word, tokens);
            i += 1;
        }
    }
}

// Ordinal, relevance, suitability, generic setting, and equivalence qualifiers.
const GERMAN_FILLER: &str = "erste ersten erster erstes erstem \
    relevante relevanten relevanter relevantes relevantem \
    passend passende passenden passender passendes passendem \
    umfeld umfelds umfeldes umfelde umfelder umfeldern \
    vergleichbar vergleichbare vergleichbaren vergleichbarer vergleichbares vergleichbarem";

fn is_noise(word: &str) -> bool {
    const ENGLISH: &str = "a an the and or of to in on for with from by as at is are am was were be been being \
        i me my mine he she him her his hers this that these those which who whom whose what where how \
        you your yours we our ours us they them their theirs it its will would can could should must shall \
        have has had do does did not no if then than so such via per into over under about after before between \
        during through across including include includes only also each any all most more many much up out \
        re ve ll t s d m ain don doesn didn isn aren wasn weren won shouldn wouldn couldn haven hasn hadn let \
        experience experienced years year strong good great excellent solid proven demonstrated knowledge \
        understanding familiarity ability skills skill proficiency proficient expertise required requirement requirements \
        preferred preferably ideally nice bonus plus optional essential minimum qualifications qualification \
        responsibilities responsibility role position job work working works company companies environment environments \
        platform platforms service services system systems solution solutions tool tools technology technologies \
        use using used help helping ensure ensuring hands technical";
    const GERMAN: &str = "der die das den dem des ein eine einer eines einem einen und oder sowie aber sondern \
        als auch auf aus bei bis durch fuer gegen im in mit nach seit um von vom vor ueber unter zu zum zur \
        zwischen ohne am an ist sind war waren sein sei gewesen wird werden wurde wurden ich du er sie es \
        wir ihr mich mir dich dir sich uns euch mein meine dein deine ihr ihre ihren unser unsere unseren eure \
        deiner deinen denen deren dessen diesem diesen diese dieser dieses doch dass weil wenn wie wer was wo \
        keine keiner kein keinen nicht nur noch sehr mehr etwas kann kannst koennen koennt muss musst muessen \
        soll sollst sollen hast hat haben hatte hatten hatte schon dabei daran dazu damit darin hierzu \
        technisch technische technischen technischer technisches kenntnis kenntnisse kenntnissen erfahrung erfahrungen erfahren aufgabe aufgaben anforderung anforderungen \
        voraussetzung voraussetzungen wuenschenswert erwuenscht ideal idealerweise bevorzugt erforderlich \
        notwendig optional vorteil faehigkeit faehigkeiten qualifikation qualifikationen fundiert fundierte \
        gute guten guter gutes solide soliden berufserfahrung jahr jahre jahren praxis \
        umgebung umgebungen loesung loesungen plattform plattformen system systeme systemen \
        unternehmen unternehmens dienst dienste werkzeug werkzeuge werkzeugen";
    static NOISE: OnceLock<BTreeSet<&str>> = OnceLock::new();
    !word.chars().any(char::is_alphanumeric)
        || NOISE
            .get_or_init(|| {
                ENGLISH
                    .split_whitespace()
                    .chain(GERMAN.split_whitespace())
                    .chain(GERMAN_FILLER.split_whitespace())
                    .collect()
            })
            .contains(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_numeric_requirements_use_posting_language_when_known() {
        for (text, language, number_remains) in [
            ("2 Projekte", None, false),
            ("2 React", Some(DocumentLanguage::German), false),
            ("2 React", Some(DocumentLanguage::English), true),
            ("2 projects", None, true),
        ] {
            assert_eq!(
                requirement_tokens(text, language)
                    .keys
                    .contains(&Key::Word("2".into())),
                number_remains,
                "{text}"
            );
        }
    }

    #[test]
    fn german_requirement_cleanup_keeps_topics_and_mixed_identifiers() {
        let tokens = requirement_tokens(
            "Erste relevanten passende vergleichbare Umfelder; 2 Jahre; \
             o.ä., o. ä. oder Ähnliches; React, Agile und 2FA",
            None,
        );
        assert_eq!(
            tokens.keys,
            BTreeSet::from([
                Key::Technology("React"),
                Key::Concept("agile"),
                Key::Word("2fa".into()),
            ])
        );
        assert!(requirement_tokens("2 Jahre", None).is_empty());
        assert_eq!(
            requirement_tokens("2 relevant years with AE", None).keys,
            ["2", "relevant", "ae"]
                .map(|word| Key::Word(word.into()))
                .into()
        );
    }

    #[test]
    fn every_curated_form_resolves_to_its_own_key_in_both_languages() {
        let mut keys = BTreeSet::new();
        let mut used = BTreeMap::new();
        for [key, en_label, de_label, english, german, heads] in concept_rows() {
            let key = key.trim_start_matches('*');
            assert!(keys.insert(key), "duplicate concept {key}");
            for (label, language) in [(en_label, english), (de_label, german)] {
                assert!(
                    !label.is_empty() && forms(language).next().is_some(),
                    "{key}"
                );
                for form in forms(language) {
                    let (form, keeps_words) = keeping_words(form);
                    assert_eq!(normalize(form), form, "{key}");
                    assert!(!is_noise(form), "{form} is noise");
                    assert!(
                        technologies::mentioned(form).is_empty(),
                        "{form} names a technology"
                    );
                    if let Some(previous) = used.insert(form, key) {
                        assert_eq!(previous, key, "{form} appears in two entries");
                    }
                    let mut expected = BTreeSet::from([Key::Concept(key)]);
                    if keeps_words {
                        assert!(form.contains(' '), "{form}");
                        expected.extend(
                            form.split(' ')
                                .flat_map(|word| meaningful_tokens(word).keys)
                                .filter(|key| matches!(key, Key::Concept(_))),
                        );
                    }
                    assert_eq!(meaningful_tokens(form).keys, expected, "{form}");
                }
            }
            for head in forms(heads) {
                assert!(head.chars().count() >= 6 && !head.contains(' '), "{head}");
                assert!(forms(german).any(|form| form == head), "{head}");
            }
        }
        assert!((150..=300).contains(&keys.len()));
        for &(form, expected) in EXPLICIT_COMPOUNDS {
            assert_eq!(normalize(form), form);
            assert!(!is_noise(form) && technologies::mentioned(form).is_empty());
            assert!(used.insert(form, "<compound>").is_none(), "{form}");
            assert!(expected.iter().all(|key| keys.contains(key)));
            assert_eq!(
                meaningful_tokens(form).keys,
                expected.iter().map(|key| Key::Concept(key)).collect(),
                "{form}"
            );
        }
    }

    #[test]
    fn compounds_use_only_explicit_forms_and_allowed_heads() {
        for (text, keys) in [
            (
                "Softwareentwicklung",
                vec![Key::Concept("software"), Key::Concept("develop")],
            ),
            ("Webentwicklung", vec![Key::Concept("develop")]),
            ("Datenbankkenntnissen", vec![Key::Concept("database")]),
            (
                "Software-Entwicklungen",
                vec![Key::Concept("software"), Key::Concept("develop")],
            ),
            (
                "Anwendungsanalyse",
                vec![Key::Concept("application"), Key::Concept("analyze")],
            ),
            ("Abwicklung", vec![Key::Word("abwicklung".into())]),
            ("Arbeitscode", vec![Key::Word("arbeitscode".into())]),
            ("ÜBERWACHUNG", vec![Key::Concept("monitor")]),
            ("DURCHSÄTZEN", vec![Key::Concept("throughput")]),
            ("GROẞE", vec![Key::Word("grosse".into())]),
        ] {
            assert_eq!(
                meaningful_tokens(text).keys,
                keys.into_iter().collect(),
                "{text}"
            );
        }
    }

    #[test]
    fn token_cleanup_preserves_technology_aliases_before_splitting() {
        let tokens = meaningful_tokens(
            "C++, .NET, GitHub Actions, React.js — e.g. z. B. we'll, we're, don't, it's, ain't; \
             Kenntnisse, Erfahrungen, Aufgaben, Anforderungen, WÜNSCHENSWERT, skills, # + /",
        );
        assert_eq!(
            tokens.keys,
            [".NET", "C++", "GitHub Actions", "React"]
                .map(Key::Technology)
                .into_iter()
                .chain([Key::Concept("ci-cd")])
                .collect()
        );
        assert_ne!(
            meaningful_tokens("swift").keys,
            meaningful_tokens("Swift").keys
        );
        assert_ne!(
            meaningful_tokens("C++17").keys,
            meaningful_tokens("C++").keys
        );
    }
}
