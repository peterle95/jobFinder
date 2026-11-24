use super::*;

fn compose_for_requirements(cv: &str, titles: &[&str]) -> Output {
    let criteria: Vec<Value> = titles
        .iter()
        .map(|title| json!({"title": title, "status": "meets"}))
        .collect();
    compose(&Request {
        posting: "",
        report: Some(&json!({"criteria": criteria})),
        snapshots: &[("cv.md", cv.as_bytes())],
        kinds: &["cv".into(), "cover_letter".into()],
        company: None,
        role: None,
        focus: None,
        source: None,
        source_url: None,
        short_form: false,
        letter_date: LETTER_TEST_DATE,
    })
    .unwrap()
}

#[test]
fn clar_ai_requirements_find_genuine_evidence_not_the_company_name() {
    let web = "Built and shipped a full-stack customer portal in React, TypeScript and Node.js so dispatchers could see open requests.";
    let api = "Designed REST APIs backed by PostgreSQL for the portal, enforcing access controls.";
    let ai = "Used AI to generate and review code.";
    let cv = format!(
        "# Nora Linden\n\n## Experience\n\n### Developer\n\n- {web}\n- {api}\n- {ai}\n\n## Skills\n\n- TypeScript\n"
    );
    let output = compose_for_requirements(&cv, &[
        "Software Engineering: You write clean code fast and can spin up full-stack web applications from scratch (e.g. in React, Typescript and NodeJS or Python).",
        "You'll design architectures, define APIs, and implement full-stack solutions that combine frontend interactivity with backend intelligence.",
        "CLAR AI",
        "TypeScript",
    ]);
    let requirements = &output.coverage.requirements;
    assert!(
        requirements[2].evidence.is_empty(),
        "AI alone is not Evidence"
    );
    for (index, expected) in [(0, web), (1, api), (0, "TypeScript"), (3, "TypeScript")] {
        assert!(
            requirements[index]
                .evidence
                .iter()
                .any(|line| line.text == expected),
            "missing {expected:?} for {:?}",
            requirements[index].title
        );
    }
    assert!(output
        .letter
        .unwrap()
        .lines
        .iter()
        .all(|line| line.text != ai));
}

#[test]
fn bilingual_concepts_select_untranslated_evidence_and_skills() {
    const BULLET: &str = "Automated data imports and documented integrations.";
    let cv = format!(
        "# Nora Linden\n\n## Experience\n\n### Developer\n\n- {BULLET}\n\n\
         ## Skills\n\n- **Methods**: code review, accessibility\n"
    );
    let output = compose_for_requirements(
        &cv,
        &[
            "AUTOMATISIERUNG der Importe und DOKUMENTATION von Integrationen",
            "Automation of imports and documentation of integrations",
            "Code-Reviews und Versionskontrolle für zuverlässige Software",
            "Barrierefreiheit",
            "Barrierefreiheit und maschinelles Lernen",
        ],
    );
    let evidence = &output.coverage.requirements;
    assert_eq!(evidence[0].evidence, evidence[1].evidence);
    assert_eq!(evidence[0].evidence[0].text, BULLET);
    assert_eq!(evidence[2].evidence[0].text, "code review");
    assert_eq!(evidence[3].evidence[0].text, "accessibility");
    assert!(
        evidence[4].evidence.is_empty(),
        "one ordinary key is not enough"
    );
}

#[test]
fn accepted_coverage_counts_distinct_keys_and_weights_missing_keys_at_one() {
    // Two CV blocks, so each present key has weight 1 + ln(3/2).
    let cv = parse_cv(
        "## Skills\n\n- TypeScript\n- fullstack\n",
        DocumentLanguage::English,
    );
    let matcher = Matcher::new(&cv);
    let report = json!({"criteria": [
        {"title": "Full-Stack, full stack, FULLSTACK and TypeScript", "status": "meets"},
        {"title": "Full-Stack, TypeScript and Python", "status": "meets"},
        {"title": "Full-Stack and TypeScript", "status": "misses"}
    ]});
    let requirements = requirements_from_report(&report).unwrap();
    let item = meaningful_tokens("full-stack");
    let weight = 1.0 + (3.0_f32 / 2.0).ln();
    for (index, expected) in [(0, 0.5), (1, weight / (2.0 * weight + 1.0))] {
        let actual = matcher.coverage(&requirements[index], &item).unwrap();
        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
    }
    assert_eq!(matcher.coverage(&requirements[2], &item), None);
}

#[test]
fn below_threshold_only_exact_matches_qualify_and_keep_their_partial_rank() {
    let cv = "# Nora Linden\n\n## Skills\n\n- **Skills**: TypeScript, full-stack, Rust, design security\n";
    let output = compose_for_requirements(
        cv,
        &[
            "TypeScript, full stack, design, security, Esperanto, paint, drill, excavate, carve, polish, scrub, weave, fold, knead, mend, stitch, glaze, tile, sculpt, sand, weld, forge, whittle",
            "Rust",
        ],
    );
    let requirements = &output.coverage.requirements;
    let evidence: Vec<_> = requirements[0]
        .evidence
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(evidence, ["TypeScript", "full-stack"]);
    assert_eq!(requirements[1].evidence[0].text, "Rust");
    assert!(output.documents[0]
        .content
        .contains("Rust, TypeScript, full-stack"));
}

#[test]
fn ordinary_words_do_not_get_the_exact_match_exception_in_prose() {
    let cv = "# Nora Linden\n\n## Experience\n\n### Developer\n\n\
              - I react quickly to outages.\n\n## Skills\n\n- Databases#, source code, react\n";
    let output = compose_for_requirements(
        cv,
        &[
            "You must have experience with databases",
            "Databases",
            "Maintain source code and document integrations",
            "React, TypeScript and accessibility",
        ],
    );
    let requirements = &output.coverage.requirements;
    assert!(requirements[0].evidence.is_empty());
    assert_eq!(requirements[1].evidence[0].text, "Databases#");
    assert_eq!(requirements[2].evidence[0].text, "source code");
    assert_eq!(requirements[3].evidence.len(), 1);
    assert_eq!(requirements[3].evidence[0].text, "react");
}

#[test]
fn filtering_skills_keeps_the_bold_group_label_intact() {
    let cv = "# Nora Linden\n\n## Skills\n\n- **Web:** React, TypeScript\n";
    let output = compose_for_requirements(cv, &["TypeScript"]);
    assert!(output.documents[0]
        .content
        .contains("- **Web:** TypeScript"));
}
