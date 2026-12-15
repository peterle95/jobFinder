//! Matched Technologies: names from a curated built-in list that both the
//! posting's requirement sentences and the Primary CV contain.
//!
//! Fixed rules; no model, no dictionary and no network. Only names from the
//! list can ever be reported, so generic words ("APIs", "Datenbanken", "KI")
//! never become a match.

use std::{ops::Range, sync::OnceLock};

/// One technology: the display name used in the letter and the spellings that
/// count as naming it. An alias written in lower case matches in any ASCII
/// case; an alias with a capital letter matches only as written, for names
/// that are also ordinary words (Swift, Spring, Rails, Flask, Spark).
pub(crate) struct Technology {
    pub(crate) name: &'static str,
    aliases: &'static [&'static str],
}

const fn technology(name: &'static str, aliases: &'static [&'static str]) -> Technology {
    Technology { name, aliases }
}

pub(super) const CSS: &str = "CSS";
pub(super) const TAILWIND_CSS: &str = "Tailwind CSS";
const SASS: &str = "Sass";

/// The curated list. Never add generic words (API, REST, database, AI, cloud,
/// frontend, Excel ...): an entry must name one specific technology.
pub(crate) const TECHNOLOGIES: &[Technology] = &[
    // Languages
    technology("Python", &["python"]),
    technology("TypeScript", &["typescript"]),
    technology("JavaScript", &["javascript"]),
    technology("Java", &["java"]),
    technology("Kotlin", &["kotlin"]),
    technology("Rust", &["rust"]),
    technology("C++", &["c++"]),
    technology("C#", &["c#", "csharp"]),
    // The bare word "go" is never matched.
    technology("Go", &["golang"]),
    technology("Ruby", &["ruby"]),
    technology("PHP", &["php"]),
    technology("Swift", &["Swift"]),
    technology("Scala", &["scala"]),
    technology("SQL", &["sql"]),
    technology("Bash", &["bash"]),
    technology("PowerShell", &["powershell"]),
    technology("Dart", &["dart"]),
    technology("Elixir", &["elixir"]),
    technology("Haskell", &["haskell"]),
    // Web and frameworks
    technology("HTML", &["html", "html5"]),
    technology(CSS, &["css", "css3"]),
    technology("SCSS", &["scss"]),
    technology(SASS, &["sass"]),
    technology("React", &["react", "reactjs", "react.js"]),
    technology("Angular", &["angular"]),
    technology("Vue", &["vue", "vue.js", "vuejs"]),
    technology("Svelte", &["svelte"]),
    technology("Next.js", &["next.js", "nextjs"]),
    technology("Node.js", &["node.js", "nodejs"]),
    technology("Django", &["django"]),
    technology("Flask", &["Flask"]),
    technology("FastAPI", &["fastapi"]),
    technology("Spring Boot", &["spring boot"]),
    technology("Spring", &["Spring"]),
    technology(".NET", &[".net", "dotnet"]),
    technology("Rails", &["Rails", "ruby on rails"]),
    technology("Laravel", &["laravel"]),
    technology("Tauri", &["tauri"]),
    technology(TAILWIND_CSS, &["tailwind css", "tailwindcss", "tailwind"]),
    technology("GraphQL", &["graphql"]),
    technology("NPM", &["npm"]),
    technology("Webpack", &["webpack"]),
    technology("Vite", &["vite"]),
    // Data
    technology("PostgreSQL", &["postgresql", "postgres"]),
    technology("MySQL", &["mysql"]),
    technology("SQLite", &["sqlite"]),
    technology("MongoDB", &["mongodb"]),
    technology("Redis", &["redis"]),
    technology("Elasticsearch", &["elasticsearch"]),
    technology("Kafka", &["kafka"]),
    technology("Apache Spark", &["Apache Spark", "Spark"]),
    technology("Snowflake", &["snowflake"]),
    technology("dbt", &["dbt"]),
    technology("Airflow", &["airflow"]),
    technology("pandas", &["pandas"]),
    // Analytics
    technology("Google Analytics", &["google analytics"]),
    technology("Matomo", &["matomo"]),
    // Cloud and DevOps
    technology("AWS", &["aws"]),
    technology("Azure", &["azure"]),
    technology("Google Cloud", &["google cloud", "gcp"]),
    technology("Docker", &["docker"]),
    technology("Kubernetes", &["kubernetes", "k8s"]),
    technology("Terraform", &["terraform"]),
    technology("Ansible", &["ansible"]),
    technology("Jenkins", &["jenkins"]),
    technology("GitHub Actions", &["github actions"]),
    technology("GitLab CI", &["gitlab ci"]),
    technology("Git", &["git"]),
    technology("Linux", &["linux"]),
    // AI tools
    technology("Claude Code", &["claude code"]),
    technology("Claude", &["claude"]),
    technology("MCP", &["mcp"]),
    technology("OpenAI", &["openai"]),
    technology("LangChain", &["langchain"]),
    technology("PyTorch", &["pytorch"]),
    technology("TensorFlow", &["tensorflow"]),
    technology("scikit-learn", &["scikit-learn"]),
];

/// Technologies named in `text`, each once, in order of first appearance.
///
/// At each position the longest alias wins and its span is consumed, so
/// "Claude Code" never also counts as "Claude" and "Spring Boot" never as
/// "Spring". A match needs a boundary on both sides: the text's start or end,
/// or a character that is neither alphanumeric nor `+` or `#`.
#[cfg(test)]
pub(crate) fn mentioned(text: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for (_, name) in mentions(text) {
        if !found.contains(&name) {
            found.push(name);
        }
    }
    found
}

/// Same aliases and boundaries as `mentioned`, retaining spans so Evidence
/// matching can consume each technology before splitting ordinary words.
pub(super) fn mentions(text: &str) -> impl Iterator<Item = (Range<usize>, &'static str)> + '_ {
    static ALIASES: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    let aliases = ALIASES.get_or_init(|| {
        let mut aliases: Vec<_> = TECHNOLOGIES
            .iter()
            .flat_map(|technology| {
                technology
                    .aliases
                    .iter()
                    .map(move |alias| (*alias, technology.name))
            })
            .collect();
        aliases.sort_by_key(|(alias, _)| std::cmp::Reverse(alias.len()));
        aliases
    });
    // ASCII lowercasing keeps every byte offset, so a span found in `lower`
    // is the same span in `text`.
    let lower = text.to_ascii_lowercase();
    let mut index = 0;
    std::iter::from_fn(move || {
        while let Some(character) = text[index..].chars().next() {
            if boundary(text[..index].chars().next_back()) {
                if let Some(&(alias, name)) = aliases.iter().find(|&&(alias, name)| {
                    let haystack = if alias.chars().any(|c| c.is_ascii_uppercase()) {
                        text
                    } else {
                        lower.as_str()
                    };
                    haystack[index..].starts_with(alias)
                        && boundary(text[index + alias.len()..].chars().next())
                        && (name != SASS
                            || sass_context(&lower[..index], &lower[index + alias.len()..]))
                }) {
                    let start = index;
                    index += alias.len();
                    return Some((start..index, name));
                }
            }
            index += character.len_utf8();
        }
        None
    })
}

// Unlike SCSS, Sass is also an ordinary word, even when capitalized at
// sentence start. Require stylesheet terminology or an adjacent CSS alias
// in a list; don't infer a mention from capitalization alone.
fn sass_context(before: &str, after: &str) -> bool {
    let word = |ch: char| !ch.is_alphanumeric();
    let css_alias = |word| matches!(word, "css" | "css3" | "scss");
    let spaces = [' ', '\t'];
    let after = after.trim_start_matches(spaces);
    let after_word = after.split(word).next().unwrap_or_default();
    let before = before.trim_end_matches(spaces);
    matches!(after_word, "stylesheet" | "stylesheets" | "preprocessor")
        || [",", "/", " and", " und"].into_iter().any(|separator| {
            before.strip_suffix(separator).is_some_and(|text| {
                text.trim_end_matches(spaces)
                    .rsplit(word)
                    .next()
                    .is_some_and(css_alias)
            })
        })
        || [",", "/", "and ", "und "].into_iter().any(|separator| {
            after.strip_prefix(separator).is_some_and(|text| {
                text.trim_start_matches(spaces)
                    .split(word)
                    .next()
                    .is_some_and(css_alias)
            })
        })
}

#[derive(Clone, Debug)]
pub(super) struct MatchedTechnology {
    pub(super) name: &'static str,
    // Provenance for the in-memory letter, not the persisted explanation.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) posting_requirement: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) posting_span: Range<usize>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) cv_span: Range<usize>,
}

/// Up to `limit` common technologies in posting order, with the first mention
/// in each source. Each input requirement is a separate line.
pub(super) fn matched(
    posting_requirements: &str,
    cv_text: &str,
    limit: usize,
) -> Vec<MatchedTechnology> {
    let mut cv_spans = std::collections::BTreeMap::new();
    for (span, name) in mentions(cv_text) {
        cv_spans.entry(name).or_insert(span);
    }
    posting_requirements
        .lines()
        .flat_map(|line| mentions(line).map(move |(span, name)| (line, span, name)))
        .filter_map(|(line, posting_span, name)| {
            let cv_span = cv_spans.remove(name)?;
            Some(MatchedTechnology {
                name,
                posting_requirement: line.to_owned(),
                posting_span,
                cv_span,
            })
        })
        .take(limit)
        .collect()
}

fn boundary(neighbour: Option<char>) -> bool {
    neighbour
        .is_none_or(|character| !(character.is_alphanumeric() || matches!(character, '+' | '#')))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INNOSOLV: &str = include_str!("../fixtures/examples/innosolv/posting.txt");

    fn matched_names(posting: &str, cv: &str, limit: usize) -> Vec<&'static str> {
        matched(posting, cv, limit)
            .into_iter()
            .map(|technology| technology.name)
            .collect()
    }

    /// The requirement sentences the evaluation filter selects, as the letter
    /// reads them.
    fn selected(posting: &str) -> String {
        crate::evaluation::filter::prepare(posting)
            .0
            .into_iter()
            .map(|requirement| requirement.text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_innosolv_requirements_name_five_technologies_and_no_generic_words() {
        assert_eq!(
            mentioned(&selected(INNOSOLV)),
            ["Claude", "Python", "TypeScript", "Claude Code", "MCP"]
        );
    }

    #[test]
    fn the_cv_must_name_the_same_technology() {
        let posting = selected(INNOSOLV);
        let cv = "Built Python and TypeScript services.\nAutomated reviews with Claude Code and MCP servers.";
        assert_eq!(
            matched_names(&posting, cv, 3),
            ["Python", "TypeScript", "Claude Code"],
            "the CV's only \"Claude\" is inside \"Claude Code\""
        );
        assert_eq!(
            matched_names(&posting, "I use claude code every day.", 3),
            ["Claude Code"]
        );
        assert!(matched_names("Experience with Claude Code.", "Claude", 3).is_empty());
        assert!(matched_names("Experience with Claude.", "Claude Code", 3).is_empty());
    }

    #[test]
    fn spellings_and_boundaries() {
        for (text, name) in [
            ("Typescript", Some("TypeScript")),
            ("TYPESCRIPT", Some("TypeScript")),
            ("Postgres", Some("PostgreSQL")),
            ("NodeJS", Some("Node.js")),
            ("We use Node.js.", Some("Node.js")),
            ("k8s", Some("Kubernetes")),
            ("TypeScript-Kenntnisse", Some("TypeScript")),
            ("(Python)", Some("Python")),
            ("Python, Rust", Some("Python")),
            ("C++", Some("C++")),
            ("C#", Some("C#")),
            ("Golang", Some("Go")),
            ("Pythonentwicklung", None),
            ("Go", None),
            ("go to market", None),
            ("JavaScript", Some("JavaScript")),
            ("C++17", None),
        ] {
            assert_eq!(mentioned(text).first().copied(), name, "{text:?}");
        }
        assert_eq!(mentioned("C, C++ and C#"), ["C++", "C#"]);
    }

    #[test]
    fn web_technology_aliases_respect_case_and_boundaries() {
        assert_eq!(
            matched_names(
                "HTML, CSS, SCSS, NPM, Webpack and Vite",
                "HTML5, CSS3, scss, npm, webpack and vite",
                6,
            ),
            ["HTML", "CSS", "SCSS", "NPM", "Webpack", "Vite"]
        );
        assert!(mentioned("Don't sass people or mistake pnpm and invite for tools.").is_empty());
    }

    #[test]
    fn sass_claims_need_technology_context_and_do_not_claim_scss() {
        assert_eq!(
            matched_names("CSS, Sass and SCSS", "Maintained Sass stylesheets.", 3),
            ["Sass"]
        );
        assert!(matched_names("SCSS", "Maintained Sass stylesheets.", 3).is_empty());
        assert!(matched_names("CSS, Sass", "Sass your manager at your peril.", 3).is_empty());
        assert_eq!(mentioned("Kenntnisse in CSS und Sass"), ["CSS", "Sass"]);
        assert_eq!(mentioned("CSS.\nSass your manager at your peril."), ["CSS"]);
    }

    #[test]
    fn names_that_are_ordinary_words_match_only_as_written() {
        assert_eq!(mentioned("Swift and SwiftUI"), ["Swift"]);
        assert!(mentioned("swift delivery").is_empty());
        assert_eq!(mentioned("Spring Boot services"), ["Spring Boot"]);
        assert_eq!(mentioned("spring boot services"), ["Spring Boot"]);
        assert!(mentioned("in spring we hire").is_empty());
        assert!(mentioned("rails and flask and a spark").is_empty());
        assert_eq!(
            mentioned("Rails, Flask, Spark"),
            ["Rails", "Flask", "Apache Spark"]
        );
    }

    #[test]
    fn generic_words_are_never_technologies() {
        for text in [
            "API",
            "APIs",
            "REST",
            "Datenbank",
            "Datenbanken",
            "database",
            "databases",
            "KI",
            "AI",
            "ML",
            "CRM",
            "ERP",
            "Dashboard",
            "Dashboards",
            "Automation",
            "Automationen",
            "cloud",
            "Cloud",
            "frontend",
            "Frontend",
            "backend",
            "Backend",
            "Excel",
            "Chrome",
            "Chrome-Extensions",
            "Apple",
            "Apple-Equipment",
        ] {
            assert!(mentioned(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn posting_order_and_the_limit_decide() {
        let cv = "Python, Kotlin and Rust";
        let posting = "Rust, Kotlin and Python";
        assert_eq!(matched_names(posting, cv, 3), ["Rust", "Kotlin", "Python"]);
        assert_eq!(matched_names(posting, cv, 2), ["Rust", "Kotlin"]);
        assert_eq!(mentioned("Rust, rust and RUST"), ["Rust"]);
    }
}
