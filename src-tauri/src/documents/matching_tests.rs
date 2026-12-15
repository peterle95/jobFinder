use super::*;

#[test]
fn german_component_forms_select_verbatim_cv_evidence() {
    let output = compose_for_requirements(
        "# Nora Linden\n\n## Experience\n\n### Developer\n\n- Built reusable components for a booking form.\n- Designed a dashboard for dispatchers.\n",
        &[
            "Komponenten",
            "Web-Komponenten",
            "Webkomponenten",
            "UIKomponenten",
            "komponentenbasiert",
            "komponentenbasierten",
            "komponentenbasierte",
            "Webdesign",
        ],
    );
    for requirement in &output.coverage.requirements[..7] {
        assert_eq!(
            requirement.evidence.first().map(|line| line.text.as_str()),
            Some("Built reusable components for a booking form."),
            "{}",
            requirement.title
        );
    }
    assert!(output.coverage.requirements[7].evidence.is_empty());
}

#[test]
fn seo_and_suchmaschinenoptimierung_select_each_others_cv_evidence() {
    for (bullet, title) in [
        (
            "Audited SEO for the booking portal.",
            "Suchmaschinenoptimierung",
        ),
        ("Betreute die Suchmaschinenoptimierung.", "SEO"),
        ("Reviewed search engine optimisation.", "SEO"),
    ] {
        let cv = format!("# Nora Linden\n\n## Experience\n\n### Developer\n\n- {bullet}\n");
        let output = compose_for_requirements(&cv, &[title, "Optimierung"]);
        let requirements = &output.coverage.requirements;
        assert_eq!(
            requirements[0]
                .evidence
                .first()
                .map(|line| line.text.as_str()),
            Some(bullet),
            "{title}"
        );
        assert!(requirements[1].evidence.is_empty());
    }
}

fn compose_for_requirements(cv: &str, titles: &[&str]) -> Output {
    let criteria: Vec<Value> = titles
        .iter()
        .map(|title| json!({"title": title, "status": "meets"}))
        .collect();
    let primary_cv = PrimaryCv {
        path: "cv.md".into(),
        text: cv.into(),
    };
    compose(
        &Request {
            posting: "",
            report: Some(&json!({"criteria": criteria})),
            kinds: &["cv".into(), "cover_letter".into()],
            company: None,
            role: None,
            focus: None,
            source: None,
            source_url: None,
            short_form: false,
            letter_date: LETTER_TEST_DATE,
            requested_language: None,
        },
        DocumentLanguage::English,
        &primary_cv,
        PreparedInput::NotConfigured,
    )
    .unwrap()
}

#[test]
fn web_requirements_find_exact_evidence_without_reversing_tailwind_css() {
    let tailwind = "Styled customer dashboards with Tailwind CSS.";
    let css = "Maintained the help pages using CSS3.";
    let html = "Built accessible forms with HTML5.";
    let js = "Added keyboard shortcuts in JavaScript.";
    let cv = format!(
        "# Nora Linden\n\n## Experience\n\n### Developer\n\n- {tailwind}\n- {css}\n- {html}\n- {js}\n"
    );
    let output = compose_for_requirements(
        &cv,
        &[
            "Strong knowledge of HTML, CSS and JavaScript",
            "Sehr gute Kenntnisse in HTML, CSS und JavaScript",
            "CSS",
            "Tailwind CSS",
        ],
    );
    let requirements = &output.coverage.requirements;
    for requirement in &requirements[..2] {
        for expected in [tailwind, css, html, js] {
            assert!(requirement
                .evidence
                .iter()
                .any(|line| line.text == expected));
        }
    }
    assert!(requirements[2]
        .evidence
        .iter()
        .any(|line| line.text == tailwind));
    assert_eq!(requirements[3].evidence.len(), 1);
    assert_eq!(requirements[3].evidence[0].text, tailwind);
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
fn german_requirement_filler_does_not_dilute_evidence() {
    const BULLET: &str =
        "Built React interfaces and worked in agile teams with PostgreSQL databases.";
    let cv = format!("# Nora Linden\n\n## Experience\n\n### Developer\n\n- {BULLET}\n");
    let output = compose_for_requirements(
        &cv,
        &[
            "Erste relevante Berufserfahrung mit React o.ä. im agilen Umfeld",
            "Erste relevante passende Berufserfahrung: 2 Jahre agile Arbeit mit Datenbanken, Berichten, Migrationen und Kundenportalen im vergleichbaren Umfeld o. ä. oder Ähnliches",
        ],
    );
    for requirement in &output.coverage.requirements {
        assert!(
            requirement.evidence.iter().any(|line| line.text == BULLET),
            "missing evidence for {:?}",
            requirement.title
        );
    }
}

#[test]
fn german_filler_raises_react_and_agile_coverage() {
    let report = json!({"criteria": [{
        "title": "Erste relevante Berufserfahrung mit React o.ä. im agilen Umfeld",
        "status": "meets"
    }]});
    let requirements = requirements_from_report(&report, None).unwrap();
    let item = evidence_tokens("Built React interfaces in agile teams.");
    // With unit weights the old tokenizer counted seven keys: React, agile,
    // erste, relevante, o, ae, and Umfeld. React already bypassed rejection;
    // the regression is the coverage score, not whether Evidence is accepted.
    let mut before = requirements[0].clone();
    before
        .tokens
        .keys
        .extend(["erste", "relevante", "o", "ae", "umfeld"].map(|word| Key::Word(word.into())));
    let matcher = Matcher::default();
    assert_eq!(matcher.coverage(&before, &item), Some(2.0 / 7.0));
    assert_eq!(matcher.coverage(&requirements[0], &item), Some(1.0));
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
    let requirements = requirements_from_report(&report, None).unwrap();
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

#[test]
fn interview_and_mapping_verbs_read_as_the_collaboration_skills() {
    let cv = "# Nora Linden\n\n## Skills\n\n- **Collaboration:** demos, customer interviews, and workflow mapping\n";
    let output = compose_for_requirements(
        cv,
        &["Interview customers to map workflows and validate changes"],
    );
    let evidence: Vec<_> = output.coverage.requirements[0]
        .evidence
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(evidence, ["customer interviews", "workflow mapping"]);
}

#[test]
fn a_rule_compound_shares_its_rules_with_the_plain_word() {
    const BULLET: &str = "Dokumentierte, welche CRM-Felder der Kalenderimport lesen durfte, und prüfte diese Regeln mit dem Supportteam.";
    let cv = parse_cv(
        &format!(
            "## Erfahrung

### Entwicklerin

- Sichtete Supporttickets und gruppierte Anfragen nach Teams.
- {BULLET}
"
        ),
        DocumentLanguage::German,
    );
    let report = json!({"criteria": [{
        "title": "Zugriffskontrollen und Aufbewahrungsregeln für Kundendaten dokumentieren",
        "status": "meets"
    }]});
    let requirements = requirements_from_report(&report, None).unwrap();
    assert!(Matcher::new(&cv)
        .coverage(&requirements[0], &meaningful_tokens(BULLET))
        .is_some());
}

#[test]
fn partial_skill_overlap_orders_unmatched_items_without_claiming_evidence() {
    let cv = "# Nora Linden\n\n## Skills\n\n\
              - **Cloud:** Docker\n\
              - **Web:** HTML, CSS, and accessibility\n\
              - **Collaboration:** customer interviews, demos, and technical documentation\n";
    let output = compose_for_requirements(
        cv,
        &[
            "You must make frontend dashboards accessible, including keyboard navigation.",
            "Du dokumentierst Zugriffskontrollen und Regeln für die Aufbewahrung von Kundendaten.",
        ],
    );
    assert!(output
        .coverage
        .requirements
        .iter()
        .all(|requirement| requirement.evidence.is_empty()));
    let content = &output.documents[0].content;
    let web = content
        .find("**Web:** accessibility, HTML, and CSS")
        .expect(content);
    let collaboration = content
        .find("**Collaboration:** technical documentation, customer interviews, and demos")
        .expect(content);
    let cloud = content.find("**Cloud:** Docker").expect(content);
    assert!(web < cloud && collaboration < cloud, "{content}");
}

#[test]
fn a_phrase_keeps_the_plain_concepts_of_its_words() {
    const BULLET: &str = "Ran customer demos of a booking workflow, wrote down the points where users hesitated, and confirmed the revised steps with the same group the following week.";
    let cv = parse_cv(
        &format!(
            "## Experience

### Intern

- Reviewed support tickets and grouped requests by team.
- {BULLET}
"
        ),
        DocumentLanguage::English,
    );
    for title in [
        "Run customer interviews to map workflows and validate changes with users.",
        "Interview customers to map workflows and validate changes",
    ] {
        let report = json!({"criteria": [{"title": title, "status": "meets"}]});
        let requirements = requirements_from_report(&report, None).unwrap();
        assert!(
            Matcher::new(&cv)
                .coverage(&requirements[0], &meaningful_tokens(BULLET))
                .is_some(),
            "{title}"
        );
    }
}

#[test]
fn german_teamgeist_finds_collaborated_evidence() {
    const BULLET: &str = "Collaborated with the design team to refine the booking form.";
    let cv = format!("# Nora Linden\n\n## Experience\n\n### Developer\n\n- {BULLET}\n");
    for title in [
        "Teamgeist",
        "teamfähig",
        "Teamplayer",
        "Zusammenarbeit",
        "teamwork",
        "collaboration",
    ] {
        let output = compose_for_requirements(&cv, &[title]);
        assert!(
            output.coverage.requirements[0]
                .evidence
                .iter()
                .any(|line| line.text == BULLET),
            "{title}"
        );
    }

    const GERMAN_BULLET: &str = "Entwickelte im Team mit den Designern einen Buchungsablauf.";
    let cv = format!("# Nora Linden\n\n## Experience\n\n### Developer\n\n- {GERMAN_BULLET}\n");
    let output = compose_for_requirements(&cv, &["Teamgeist"]);
    assert!(output.coverage.requirements[0]
        .evidence
        .iter()
        .any(|line| line.text == GERMAN_BULLET));

    const CROSS_FUNCTIONAL_BULLET: &str =
        "Worked in a cross-functional team to ship the booking form.";
    let cv =
        format!("# Nora Linden\n\n## Experience\n\n### Developer\n\n- {CROSS_FUNCTIONAL_BULLET}\n");
    let output = compose_for_requirements(&cv, &["Teamgeist"]);
    assert!(output.coverage.requirements[0]
        .evidence
        .iter()
        .any(|line| line.text == CROSS_FUNCTIONAL_BULLET));
}

#[test]
fn generic_team_mention_does_not_count_as_teamwork_evidence() {
    let cv = "# Nora Linden\n\n## Experience\n\n### Developer\n\n\
              - Sent the weekly summary to the team on Friday.\n";
    let output = compose_for_requirements(cv, &["Teamgeist"]);
    assert!(output.coverage.requirements[0].evidence.is_empty());
}

#[test]
fn german_tracking_requirement_finds_analytics_evidence() {
    for bullet in [
        "Implemented web analytics and tracking events for the booking portal.",
        "Used Google Analytics to measure signup funnels.",
        "Set up Matomo to measure signup funnels for the booking portal.",
    ] {
        let cv = format!("# Nora Linden\n\n## Experience\n\n### Developer\n\n- {bullet}\n");
        let output = compose_for_requirements(&cv, &["Erfahrung mit Tracking"]);
        assert!(
            output.coverage.requirements[0]
                .evidence
                .iter()
                .any(|line| line.text == bullet),
            "{bullet}"
        );
    }
}

#[test]
fn a_ci_service_is_evidence_for_ci_cd() {
    const BULLET: &str = "Containerised the dashboard with Docker and added a GitHub Actions deployment check that exercised the most common request paths before each release.";
    let cv = parse_cv(
        &format!(
            "## Experience

### Intern

- Reviewed support tickets and grouped requests by team.
- {BULLET}
"
        ),
        DocumentLanguage::English,
    );
    let report = json!({"criteria": [{
        "title": "Drive Real-World Impact: Own the go-live process from CI/CD pipelines to runtime monitoring.",
        "status": "meets"
    }]});
    let requirements = requirements_from_report(&report, None).unwrap();
    assert!(Matcher::new(&cv)
        .coverage(&requirements[0], &meaningful_tokens(BULLET))
        .is_some());
}

#[test]
fn technical_alone_does_not_move_a_skill_forward() {
    let cv = "# Nora Linden\n\n## Skills\n\n\
              - **Collaboration:** customer interviews, technical documentation, and demos\n";
    let output = compose_for_requirements(
        cv,
        &["Spot recurring technical patterns and turn them into reusable building blocks."],
    );
    let content = &output.documents[0].content;
    assert!(
        content
            .contains("**Collaboration:** customer interviews, technical documentation, and demos"),
        "{content}"
    );
}
