//! Grammatical changes apply only to letter text, not the recorded CV sources.
use super::inline;

pub(super) fn article(text: &str) -> &'static str {
    let word = text.split_whitespace().next().unwrap_or_default();
    let lower = word.to_ascii_lowercase();
    if matches!(lower.as_str(), "a" | "an" | "the") {
        return "";
    }
    let consonant = lower.starts_with("uni")
        || lower.starts_with("user")
        || matches!(word, "UI" | "UX" | "UI/UX" | "US" | "UK");
    if (!consonant && lower.starts_with(['a', 'e', 'i', 'o', 'u']))
        || matches!(word, "HR" | "ML" | "MBA" | "SRE" | "SEO" | "SQL" | "FP&A")
    {
        "an "
    } else {
        "a "
    }
}

// Only inflect known verbs. Stripping "-ing" indiscriminately would change
// nouns such as "marketing" and miss spelling changes such as "writing".
fn verb(word: &str) -> Option<(&'static str, &'static str)> {
    Some(match word {
        "utilizing" => ("utilize", "utilized"),
        "utilising" => ("utilise", "utilised"),
        "using" => ("use", "used"),
        "developing" => ("develop", "developed"),
        "designing" => ("design", "designed"),
        "building" => ("build", "built"),
        "creating" => ("create", "created"),
        "implementing" => ("implement", "implemented"),
        "maintaining" => ("maintain", "maintained"),
        "managing" => ("manage", "managed"),
        "leading" => ("lead", "led"),
        "running" => ("run", "ran"),
        "writing" => ("write", "wrote"),
        "working" => ("work", "worked"),
        "collaborating" => ("collaborate", "collaborated"),
        "supporting" => ("support", "supported"),
        "testing" => ("test", "tested"),
        "deploying" => ("deploy", "deployed"),
        "integrating" => ("integrate", "integrated"),
        "automating" => ("automate", "automated"),
        "analyzing" => ("analyze", "analyzed"),
        "analysing" => ("analyse", "analysed"),
        "optimizing" => ("optimize", "optimized"),
        "optimising" => ("optimise", "optimised"),
        "leveraging" => ("leverage", "leveraged"),
        "providing" => ("provide", "provided"),
        "improving" => ("improve", "improved"),
        "conducting" => ("conduct", "conducted"),
        _ => return None,
    })
}

/// Return only a predicate that can follow the shared first-person subject.
pub(super) fn predicate(text: &str, past: bool) -> Option<String> {
    let text = text.strip_suffix('.').unwrap_or(text);
    let explicit = text.strip_prefix("I ");
    let clause = explicit.unwrap_or(text);
    let (word, rest) = clause.split_once(' ')?;
    let lower = word.to_ascii_lowercase();
    if rest.contains(", I ") || rest.contains(". ") {
        return None;
    }
    let be = if past { "was" } else { "am" };
    if let Some((present, ended)) = verb(&lower) {
        // Keep coordinated participles parallel, e.g. "building and testing".
        if rest
            .split("and ")
            .skip(1)
            .any(|part| part.split_whitespace().next().and_then(verb).is_some())
        {
            return Some(format!("{be} {lower} {rest}"));
        }
        let action = if past { ended } else { present };
        return Some(format!("{action} {rest}"));
    }
    if matches!(lower.as_str(), "responsible" | "involved" | "tasked") {
        return Some(format!("{be} {lower} {rest}"));
    }
    if explicit.is_some() {
        return Some(clause.to_owned());
    }
    const IRREGULAR: &str = "built wrote led ran set taught drove grew oversaw made won spent \
        cut took gave held read was";
    (lower.ends_with("ed") || IRREGULAR.split_whitespace().any(|verb| verb == lower))
        .then(|| inline(text))
}

/// Only introduce a first-person subject for recognizable profile fragments.
pub(super) fn first_person_profile(profile: &mut [String], german: bool) -> bool {
    let single = profile.len() == 1;
    let Some(line) = profile.first_mut() else {
        return false;
    };
    let text = line.trim();
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_end_matches('.');
    let (lead, article) = if german && text.starts_with("Erfahrung mit ") {
        ("Ich habe ", "")
    } else if !german
        && (text.starts_with("Experience in ") || text.starts_with("Experience with "))
    {
        ("I have ", "")
    } else if !german
        && (text.starts_with("Experienced in ") || text.starts_with("Passionate about "))
    {
        ("I am ", "")
    } else if !role_phrase(text, german) {
        return false;
    } else if german {
        ("Ich bin ", "")
    } else {
        ("I am ", article(text))
    };
    let mut description = text.to_owned();
    let lowercase = if german {
        matches!(
            first,
            "Ein" | "Eine" | "Erfahrene" | "Erfahrener" | "Motivierte" | "Motivierter"
        )
    } else {
        !matches!(first, "Rust" | "Python" | "Java" | "React")
    };
    if first == "A" {
        description.replace_range(..1, "a");
    } else if lowercase {
        description.replace_range(..first.len(), &inline(first));
    }
    if single && !text.ends_with(['.', '!', '?']) {
        description.push('.');
    }
    *line = format!("{lead}{article}{description}");
    true
}

fn role_phrase(text: &str, german: bool) -> bool {
    // For example, "Mentored a software engineer" is not a job title.
    const MODIFIERS: &str = "a an the ein eine experienced motivated erfahrene erfahrener \
        motivierte motivierter senior junior lead principal working software frontend backend \
        front-end back-end full-stack full stack web systems cloud data business project product \
        rust python java react ai ml it ux ui";
    const EN_ROLES: &str = "developer engineer consultant manager analyst student scientist \
        specialist designer graduate professional architect researcher programmer administrator intern";
    const DE_ROLES: &str = "entwickler ingenieur berater manager analyst student informatiker";
    const CONNECTORS: &[&str] = &[
        "with",
        "mit",
        "who",
        "specializing",
        "based",
        "at",
        "bei",
        "in",
        "für",
        "for",
    ];
    let phrase = text.split(['.', ',', ';']).next().unwrap_or_default();
    let title = phrase
        .split_whitespace()
        .take_while(|word| !CONNECTORS.contains(word))
        .collect::<Vec<_>>();
    let Some((role, modifiers)) = title.split_last() else {
        return false;
    };
    if !modifiers.iter().all(|word| {
        MODIFIERS
            .split_whitespace()
            .any(|item| item.eq_ignore_ascii_case(word))
    }) {
        return false;
    }
    let lower = role.to_lowercase();
    if german {
        DE_ROLES
            .split_whitespace()
            .any(|role| lower.trim_end_matches("in").ends_with(role))
    } else {
        EN_ROLES.split_whitespace().any(|role| role == lower)
    }
}
