//! Opt-in diagnostics through the same storage/decision boundaries as the desktop.
//! Never prints credentials, source paths, career text, or complete postings.
#![allow(dead_code)]
mod active_operation;
mod command_store;
mod company;
mod company_site;
mod documents;
mod evaluation;
mod frozen_documents;
mod jev;
mod opencode;
mod provider;
mod secrets;
mod setup;
mod sources;
mod storage;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use storage::QualificationVerdict::{self, Have, HaveNot, PartiallyHave};

fn signal(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            if word.contains('@')
                || word.contains("://")
                || word.contains('\\')
                || word.contains('/')
            {
                "<REDACTED>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(320)
        .collect()
}

fn mix<'a>(verdicts: impl Iterator<Item = &'a QualificationVerdict>) -> Value {
    let mut counts = BTreeMap::new();
    for verdict in verdicts {
        *counts
            .entry(
                serde_json::to_value(verdict)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
            .or_insert(0) += 1;
    }
    json!(counts)
}

fn decisions(run: &storage::Run) -> (BTreeMap<String, jev::Answer>, BTreeMap<String, jev::Answer>) {
    let mut classes = BTreeMap::new();
    let mut matches = BTreeMap::new();
    for diagnostic in run.diagnostics.iter().filter(|d| {
        matches!(
            d.kind.as_str(),
            "jev" | "clef-flash" | "clef-omni" | "local" | "laya"
        )
    }) {
        if let Ok(response) = serde_json::from_slice::<jev::Response>(&diagnostic.content) {
            for (id, answer) in response.answers {
                if id.contains('_') {
                    matches.insert(id, answer);
                } else {
                    classes.insert(id, answer);
                }
            }
        }
    }
    (classes, matches)
}

fn count(counts: &mut BTreeMap<String, usize>, key: impl Into<String>) {
    *counts.entry(key.into()).or_default() += 1;
}

async fn boundary() -> (setup::Store, command_store::Session) {
    secrets::initialize("local.jobfinder.desktop".into());
    let config = std::path::PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA missing"));
    let local =
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA missing"));
    (
        setup::Store::new(
            config.join("local.jobfinder.desktop"),
            local.join("local.jobfinder.desktop"),
        ),
        Default::default(),
    )
}

async fn audit() {
    let (store, session) = boundary().await;
    let backend = command_store::CommandStore::resolve(&store, &session)
        .await
        .expect("storage boundary unavailable");
    assert!(
        matches!(backend, command_store::CommandStore::Postgres(_)),
        "audit needs saved history"
    );
    let saved = backend
        .remembered()
        .await
        .expect("remembered boundary unavailable");
    println!(
        "PROFILE count={} mix={}",
        saved.len(),
        mix(saved.iter().map(|q| &q.verdict))
    );
    let mut totals = BTreeMap::new();
    let mut samples = Vec::new();
    for entry in backend
        .list("")
        .await
        .expect("history unavailable")
        .into_iter()
        .take(20)
    {
        let record = backend
            .load(&entry.id)
            .await
            .expect("Evaluation unavailable");
        let (chunks, _) = evaluation::chunks(&record.snapshots);
        for run in record
            .runs
            .iter()
            .filter(|r| r.effort == "structured-decision")
        {
            let (classes, answers) = decisions(run);
            count(
                &mut totals,
                format!("runs:{}:{}", run.prompt_version, run.lifecycle),
            );
            for answer in classes.values() {
                count(
                    &mut totals,
                    format!("classification:{}:{}", run.prompt_version, answer.choice),
                );
            }
            for (id, answer) in &answers {
                let kind = if id.contains("_m") {
                    "remembered"
                } else {
                    "career"
                };
                count(
                    &mut totals,
                    format!(
                        "decisions:{}:{kind}:{}",
                        run.prompt_version,
                        if answer.choice.starts_with('m') && kind == "remembered" {
                            "selected"
                        } else {
                            &answer.choice
                        }
                    ),
                );
                if kind == "remembered"
                    && (answer.choice.starts_with('m') || answer.choice == "applies")
                {
                    count(
                        &mut totals,
                        format!(
                            "memory_confidence:{}:{}",
                            run.prompt_version,
                            if answer.confidence < 0.70 {
                                "below_0.70"
                            } else if answer.confidence < 0.85 {
                                "0.70_to_0.84"
                            } else {
                                "at_least_0.85"
                            }
                        ),
                    );
                }
            }
            println!(
                "RUN eval={} run={} version={} lifecycle={} classes={} matches={} chunks={}",
                record.id,
                run.id,
                run.prompt_version,
                run.lifecycle,
                classes.len(),
                answers.len(),
                chunks.len()
            );
        }
        let command_store::CommandStore::Postgres(pool) = &backend else {
            unreachable!()
        };
        let mut sealed = None;
        for run in record
            .runs
            .iter()
            .rev()
            .filter(|r| r.effort == "structured-decision" && r.lifecycle == "completed")
        {
            if let Some(report) = storage::load_run_report(pool, &record.id, &run.id)
                .await
                .expect("sealed report unavailable")
            {
                sealed = Some((run, report));
                break;
            }
        }
        let Some((run, report)) = sealed else {
            continue;
        };
        let (classes, answers) = decisions(run);
        let expected_profile_count = answers
            .iter()
            .filter(|(id, _)| id.contains("_memory"))
            .flat_map(|(_, a)| a.probabilities.keys())
            .filter_map(|id| id.strip_prefix('m')?.parse::<usize>().ok())
            .max()
            .map(|i| i + 1);
        let as_of = saved
            .iter()
            .filter(|q| q.updated_at <= run.created_at)
            .collect::<Vec<_>>();
        let stored_profile = run
            .diagnostics
            .iter()
            .find(|d| d.kind == "qualification_profile")
            .map(|d| serde_json::from_slice::<Value>(&d.content).unwrap());
        let reconstructed = if expected_profile_count == Some(as_of.len()) {
            Some(json!(as_of
                .iter()
                .enumerate()
                .map(|(i, q)| (
                    format!("m{i}"),
                    json!({"statement":q.normalized_statement,"verdict":q.verdict})
                ))
                .collect::<BTreeMap<_, _>>()))
        } else {
            None
        };
        let profile = stored_profile.as_ref().or(reconstructed.as_ref());
        println!(
            "PROFILE_AT_RUN run={} offered={} unchanged_saved_before_run={} mapping={}",
            run.id,
            expected_profile_count.map_or("unrecorded".into(), |n| n.to_string()),
            as_of.len(),
            if stored_profile.is_some() {
                "stored"
            } else if reconstructed.is_some() {
                "timestamp/count_reconstruction"
            } else {
                "unrecoverable"
            }
        );
        let (_, historical_filter) = evaluation::filter::prepare(&record.posting);
        for item in historical_filter.items.iter().filter(|i| !i.included) {
            count(
                &mut totals,
                format!(
                    "excluded_sealed_filter:{}:{}",
                    run.prompt_version, item.reason
                ),
            );
        }
        for criterion in report["criteria"].as_array().unwrap() {
            count(
                &mut totals,
                format!(
                    "sealed_report:{}:{}",
                    run.prompt_version,
                    criterion["status"].as_str().unwrap()
                ),
            );
            if criterion["qualification"]["source"] == "remembered" {
                count(
                    &mut totals,
                    format!("sealed_report:{}:remembered", run.prompt_version),
                );
            }
            if criterion["status"] != "unknown" {
                continue;
            }
            let (_, filter) = evaluation::filter::prepare(&record.posting);
            let title = criterion["title"].as_str().unwrap();
            let Some(item) = filter
                .items
                .iter()
                .find(|item| item.requirement.text == title)
            else {
                count(
                    &mut totals,
                    format!(
                        "sealed_unknown:{}:classification-excluded/no-scoreable-requirements",
                        run.prompt_version
                    ),
                );
                continue;
            };
            let r = &item.requirement;
            let matching = answers
                .iter()
                .filter(|(id, _)| id.starts_with(&format!("{}_", r.id)))
                .collect::<Vec<_>>();
            let memories = matching
                .iter()
                .filter(|(id, _)| id.contains("_m"))
                .collect::<Vec<_>>();
            let verified_matching = matches!(
                run.prompt_version.as_str(),
                "evaluation.jev.v4" | "evaluation.jev.v5"
            );
            let category = if !item.included
                || classes
                    .get(&r.id)
                    .is_none_or(|a| !matches!(a.choice.as_str(), "must_have" | "nice_to_have"))
            {
                "classification-excluded"
            } else if if verified_matching {
                criterion["rationale"]
                    .as_str()
                    .unwrap()
                    .contains("Saved corrections disagree")
            } else {
                memories
                    .iter()
                    .any(|(_, a)| a.choice == "conflict" && a.confidence >= 0.85)
            } {
                "remembered-conflict"
            } else if memories.iter().any(|(id, a)| {
                let selected = if verified_matching {
                    matches!(a.choice.as_str(), "applies" | "equivalent" | "covered")
                } else {
                    a.choice.starts_with('m') || a.choice == "applies"
                };
                let required = if !verified_matching {
                    0.85
                } else if id.ends_with("_partial") {
                    evaluation::MIN_PARTIAL_CONFIDENCE
                } else {
                    evaluation::MIN_QUALIFICATION_CONFIDENCE
                };
                selected && a.confidence < required
            }) {
                "remembered-low-confidence"
            } else if memories.is_empty() {
                "career-unknown/no-memory-decisions"
            } else {
                "career-unknown/remembered-unknown"
            };
            count(
                &mut totals,
                format!("sealed_unknown:{}:{category}", run.prompt_version),
            );
            if criterion.get("suggestion").is_some() {
                count(
                    &mut totals,
                    format!("sealed_unknown:{}:suggestion-only", run.prompt_version),
                );
            }
            let mut sample = json!({"eval": record.id, "run": run.id, "version": run.prompt_version,
                "reportRun": run.id, "id": r.id, "requirement": signal(title),
                "heading": signal(&r.heading), "included": item.included, "category": category,
                "classification": classes.get(&r.id).map(|a| json!({"choice": a.choice, "confidence": a.confidence})),
                "answers": matching.iter().map(|(id,a)| json!({"id": id, "choice": a.choice, "confidence": a.confidence})).collect::<Vec<_>>(),
                "careerChunks": chunks.len(), "queriedChunks": evaluation::retrieve(title, &chunks).iter().map(|c| &c.id).collect::<Vec<_>>(),
                "status": criterion["status"], "qualification": criterion.get("qualification").map(|q| json!({"source": q["source"], "verdict": q["verdict"]})),
                "suggestion": criterion.get("suggestion").map(|q| json!({"statement": signal(q["statement"].as_str().unwrap()), "verdict": q["verdict"]})),
                "evidenceCount": criterion["evidence"].as_array().unwrap().len(), "rationale": signal(criterion["rationale"].as_str().unwrap()),
                "memoryMapping": if stored_profile.is_some() { "stored qualification_profile" } else if reconstructed.is_some() { "timestamp/count reconstruction; deleted/overwritten entries cannot be ruled out" } else { "unrecoverable: historical request/profile was not saved" }});
            let terms = |s: &str| {
                s.split_whitespace()
                    .filter(|w| w.len() > 3)
                    .map(str::to_lowercase)
                    .collect::<std::collections::BTreeSet<_>>()
            };
            let query = terms(title);
            let mut related = saved
                .iter()
                .enumerate()
                .map(|(i, q)| {
                    (
                        query.intersection(&terms(&q.normalized_statement)).count(),
                        i,
                        q,
                    )
                })
                .collect::<Vec<_>>();
            related.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
            sample["relatedCurrentSaved"] = json!(related.into_iter().filter(|(score,_,_)| *score > 0).take(5).map(|(_,i,q)|
                json!({"id": format!("m{i}"), "statement": signal(&q.normalized_statement), "verdict": q.verdict, "updatedAfterRun": q.updated_at > run.created_at})).collect::<Vec<_>>());
            sample["selectedMapping"] = json!(memories.iter().filter(|(_,a)| a.choice.strip_prefix('m').is_some_and(|s| s.parse::<usize>().is_ok()))
                .filter_map(|(_,a)| profile.and_then(|p| p.get(&a.choice)).map(|q| json!({"id": a.choice, "statement": signal(q["statement"].as_str().unwrap()), "verdict": q["verdict"]}))).collect::<Vec<_>>());
            sample["groupVerdictMix"] = profile
                .map(|p| {
                    json!(answers
                        .iter()
                        .filter(|(id, _)| id.starts_with(&format!("{}_memory", r.id))
                            && !id[id.find("_memory").unwrap() + 7..].contains('_'))
                        .map(|(id, answer)| {
                            let mut counts = BTreeMap::new();
                            for memory_id in answer.probabilities.keys() {
                                if let Some(q) = p.get(memory_id) {
                                    count(&mut counts, q["verdict"].as_str().unwrap());
                                }
                            }
                            (id.clone(), counts)
                        })
                        .collect::<BTreeMap<_, _>>())
                })
                .unwrap_or(Value::Null);
            samples.push(sample);
        }
        // Excluded segments never become unknown Criteria: count them separately.
        for a in classes
            .values()
            .filter(|a| !matches!(a.choice.as_str(), "must_have" | "nice_to_have"))
        {
            count(
                &mut totals,
                format!(
                    "excluded_sealed_classification:{}:{}",
                    run.prompt_version, a.choice
                ),
            );
        }
    }
    println!("TOTALS {}", json!(totals));
    // Spread samples across Evaluations, then include the reported English example.
    let mut chosen = Vec::new();
    for sample in samples.iter().filter(|s| {
        s["version"] == "evaluation.jev.v3" && s["category"] == "remembered-low-confidence"
    }) {
        if chosen.len() < 6 {
            chosen.push(sample);
        }
    }
    for sample in samples
        .iter()
        .filter(|s| s["version"] == "evaluation.jev.v3")
    {
        if chosen.len() < 10 && !chosen.contains(&sample) {
            chosen.push(sample);
        }
    }
    for sample in &samples {
        if chosen.len() < 10 && !chosen.iter().any(|s: &&Value| s["eval"] == sample["eval"]) {
            chosen.push(sample);
        }
    }
    for sample in chosen {
        println!("SAMPLE {}", serde_json::to_string(sample).unwrap());
    }
    println!("CAVEAT sealed reports precede later Confirmations. Old profile IDs are mapped only when timestamp/count reconstruction agrees, and are still not certified; current related statements updated after a Run were not known evidence in that Run. All frozen chunks reach top-6 when careerChunks <= 6.");
    backend.close().await;
}

async fn live() {
    secrets::initialize("local.jobfinder.desktop".into());
    assert!(
        std::env::var_os("JOBFINDER_FAKE_JEV").is_none(),
        "live check refuses fake decisions"
    );
    let posting = "Requirements:\nRust programming knowledge\nExperience administering PostgreSQL databases\nYou possess excellent communication skills in English and can articulate complex technical topics and solutions clearly and concisely.\nOttime capacità di comunicazione in inglese\nExperience with Python and AWS\nAbility to program in JavaScript\nExperience with Python and Haskell\nSQLite database administration skills\nFrench at B2 level\nNative English fluency\nEnglish C2 certification\nKotlin development experience\nAbility to explain software architecture to non-technical stakeholders\nCommunication skills: you explain your thoughts in a clear, organized, concise and accurate manner.\nWe don’t use CSS libraries such as Tailwind, so you will need to know how to write pure CSS.";
    let mut remembered = (0..96)
        .map(|i| (format!("unrelated inventory tool {i}"), HaveNot))
        .collect::<BTreeMap<_, _>>();
    for (statement, verdict) in [
        ("I know the Rust programming language", Have),
        ("I have administered PostgreSQL databases", Have),
        ("Professional working proficiency in English", Have),
        (
            "I clearly and concisely explain complex technical solutions in English",
            Have,
        ),
        ("aaa Python programming experience", Have),
        ("aaaa experience developing Python programs", Have),
        ("zzz AWS cloud experience", Have),
        ("I can program in JavaScript and TypeScript", Have),
        ("I have experience with Python and Kubernetes", HaveNot),
        ("SQLite database administration", PartiallyHave),
        ("French B2 proficiency", HaveNot),
        ("Native-level English with a C2 certificate", HaveNot),
        ("I develop software using Kotlin", Have),
        ("Experience developing software in Kotlin", HaveNot),
        ("clear verbal and written communication skills", Have),
        ("strong knowledge of html5 css3 and javascript es6", Have),
    ] {
        remembered.insert(storage::normalize_qualification(statement), verdict);
    }
    let text = "Made software architecture understandable to non-technical business stakeholders by explaining design trade-offs in plain language.";
    let snapshots = [storage::Snapshot {
        position: 0,
        source_path: "synthetic-cv.md".into(),
        content: text.as_bytes().to_vec(),
        byte_length: text.len() as i64,
        modified_unix_ms: None,
    }];
    let (_sender, receiver) = tokio::sync::watch::channel(false);
    let started = std::time::Instant::now();
    let output = jev::evaluate(posting, &snapshots, &remembered, None, receiver, |_| {}).await;
    println!(
        "LIVE version={} lifecycle={} outcome={} elapsed_ms={}",
        evaluation::PROMPT_VERSION,
        output.lifecycle,
        output.outcome,
        started.elapsed().as_millis()
    );
    let report = output
        .report
        .expect("live check did not produce an accepted report");
    let expected = [
        "meets",
        "meets",
        "meets",
        "meets",
        "meets",
        "meets",
        "partially_meets",
        "partially_meets",
        "misses",
        "unknown",
        "unknown",
        "unknown",
        "meets",
        "meets",
        "meets",
    ];
    let mut failed = Vec::new();
    for (i, (criterion, expected)) in report["criteria"]
        .as_array()
        .unwrap()
        .iter()
        .zip(expected)
        .enumerate()
    {
        let actual = criterion["status"].as_str().unwrap();
        let origin = if criterion["qualification"]["source"] == "remembered" {
            "remembered"
        } else if !criterion["evidence"].as_array().unwrap().is_empty() {
            "career"
        } else {
            "unresolved"
        };
        println!("CASE r{i} expected={expected} actual={actual} origin={origin}");
        if actual != expected
            || (!(9..13).contains(&i) && origin != "remembered")
            || (i == 12 && origin != "career")
        {
            failed.push(i);
        }
        if i == 4 {
            let support = criterion["qualification"]["supportingQualifications"]
                .as_array()
                .expect("compound needs verified sources, not a single-statement shortcut");
            assert!(support.len() >= 2 && support.iter().all(|q| q["verdict"] == "have"));
            assert!(support
                .iter()
                .any(|q| q["statement"].as_str().unwrap().contains("aws")));
            assert!(support
                .iter()
                .any(|q| q["statement"].as_str().unwrap().contains("python")));
        }
        if i == 11
            && !criterion["rationale"]
                .as_str()
                .unwrap()
                .contains("disagree")
        {
            failed.push(i);
        }
    }
    assert_eq!(
        report["criteria"].as_array().unwrap().len(),
        expected.len(),
        "classification lost a repro qualification"
    );
    for diagnostic in output.diagnostics.iter().filter(|d| d.stream == "jev") {
        let response: jev::Response = serde_json::from_slice(&diagnostic.content).unwrap();
        println!("ANSWERS {}", json!(response.answers.iter().filter(|(id,a)| !id.contains("_memory") || !matches!(a.choice.as_str(), "unknown" | "different"))
            .map(|(id,a)| (id, json!({"choice": a.choice,"confidence": a.confidence,"probability": a.probabilities[&a.choice]}))).collect::<BTreeMap<_,_>>()));
    }
    assert!(failed.is_empty(), "semantic recall failures at {failed:?}");
}

async fn minimal() {
    secrets::initialize("local.jobfinder.desktop".into());
    assert!(std::env::var_os("JOBFINDER_FAKE_JEV").is_none());
    let only = std::env::args().nth(2);
    let started = std::time::Instant::now();
    let mut checked = 0;
    let mut failed = Vec::new();
    for (label, requirement, statements) in [
        ("compound", "Experience with Python and AWS", vec!["I have experience programming in Python", "I have experience using AWS"]),
        ("translation", "Ottime capacità di comunicazione in inglese", vec!["Professional working proficiency in English"]),
        ("english", "You possess excellent communication skills in English and can articulate complex technical topics and solutions clearly and concisely.", vec!["Professional working proficiency in English", "I clearly and concisely explain complex technical solutions in English"]),
        ("communication", "Communication skills: you explain your thoughts in a clear, organized, concise and accurate manner.", vec!["clear verbal and written communication skills"]),
        ("english-general", "You possess excellent communication skills in English and can articulate complex technical topics and solutions clearly and concisely.", vec!["Professional working proficiency in English", "clear verbal and written communication skills", "good communication and collaboration skills with the ability to work effectively with technical and non technical stakeholders"]),
        ("english-technical", "You possess excellent communication skills in English and can articulate complex technical topics and solutions clearly and concisely.", vec!["Professional working proficiency in English", "ability to produce clear and comprehensive technical documentation"]),
        ("css", "We don’t use CSS libraries such as Tailwind, so you will need to know how to write pure CSS.", vec!["strong knowledge of html5 css3 and javascript es6"]),
        ("conflict", "Kotlin development experience", vec!["I develop software using Kotlin"]),
        ("career", "Ability to explain software architecture to non-technical stakeholders", vec![]),
        ("english-only", "You possess excellent communication skills in English and can articulate complex technical topics and solutions clearly and concisely.", vec!["Professional working proficiency in English", "Fluent English communication"]),
        ("years", "At least three years of professional experience developing React applications", vec!["Two years of professional experience developing React applications"]),
        ("domain", "Experience developing React Native mobile applications", vec!["Experience developing React web applications"]),
    ] {
        if only.as_deref().is_some_and(|name| name != label) { continue; }
        checked += 1;
        let mut remembered = statements.into_iter().map(|s| (storage::normalize_qualification(s), Have)).collect::<BTreeMap<_, _>>();
        if label == "conflict" { remembered.insert("experience developing software in kotlin".into(), HaveNot); }
        let text = "Made software architecture understandable to non-technical business stakeholders by explaining design trade-offs in plain language.";
        let snapshots = if label == "career" { vec![storage::Snapshot { position: 0, source_path: "synthetic-cv.md".into(), content: text.as_bytes().to_vec(), byte_length: text.len() as i64, modified_unix_ms: None }] } else { vec![] };
        let (_sender, receiver) = tokio::sync::watch::channel(false);
        let output = jev::evaluate(&format!("Requirements:\n{requirement}"), &snapshots, &remembered, None, receiver, |_| {}).await;
        let report = output.report.expect("minimal live case failed operationally");
        println!("MINIMAL {label} status={} qualification={}", report["criteria"][0]["status"], report["criteria"][0]["qualification"]);
        for d in output.diagnostics.iter().filter(|d| d.stream == "jev") {
            let response: jev::Response = serde_json::from_slice(&d.content).unwrap();
            println!("DECISIONS {label} {}", json!(response.answers.iter().map(|(id,a)| (id, json!({"choice":a.choice,"confidence":a.confidence,"probabilities":a.probabilities}))).collect::<BTreeMap<_,_>>()));
        }
        let expected = match label { "conflict" | "years" | "domain" => "unknown", "english-only" | "english-general" => "partially_meets", _ => "meets" };
        if report["criteria"][0]["status"] != expected { failed.push(label); }
        if label == "conflict" && !report["criteria"][0]["rationale"].as_str().unwrap().contains("disagree") { failed.push(label); }
        if label == "career" { assert!(!report["criteria"][0]["evidence"].as_array().unwrap().is_empty()); }
        assert_eq!(report["criteria"].as_array().unwrap().len(), 1);
        if label == "compound" { assert_eq!(report["criteria"][0]["qualification"]["supportingQualifications"].as_array().unwrap().len(), 2); }
        if label == "english-technical" && report["criteria"][0]["status"] == "meets" {
            let support = report["criteria"][0]["qualification"]["supportingQualifications"].as_array().expect("English and technical communication need complementary sources");
            assert!(support.len() >= 2);
            assert!(support.iter().any(|q| q["statement"].as_str().unwrap().contains("english")));
            assert!(support.iter().any(|q| q["statement"].as_str().unwrap().contains("technical")));
        }
    }
    println!(
        "MINIMAL checked={checked} failures={} elapsed_ms={}",
        failed.len(),
        started.elapsed().as_millis()
    );
    assert!(checked > 0, "unknown minimal case");
    assert!(failed.is_empty(), "minimal recall failures: {failed:?}");
}

fn status_counts(report: &Value) -> Value {
    let mut counts = BTreeMap::new();
    for c in report["criteria"].as_array().unwrap() {
        count(&mut counts, c["status"].as_str().unwrap());
    }
    json!(counts)
}

fn replay_request(
    evaluation_id: String,
    original_id: &str,
    run: &storage::Run,
    transport: &jev::Transport,
    model: String,
    diagnostics: Vec<opencode::RunDiagnostic>,
) -> storage::PersistRunRequest {
    storage::PersistRunRequest { evaluation_id, prior_run_id: None,
        prompt: format!("{}: replay frozen inputs from Evaluation {original_id} Run {}; full-profile discovery, binary applicability verification and verified-positive composition; Rust scores and binds provenance.", evaluation::PROMPT_VERSION, run.id),
        prompt_version: evaluation::PROMPT_VERSION.into(), contract_version: evaluation::CONTRACT_VERSION.into(),
        model, provider: transport.provider.clone(), endpoint: transport.endpoint.clone(),
        effort: "structured-decision".into(), lifecycle: "completed".into(),
        diagnostics: diagnostics.into_iter().map(|d| storage::DiagnosticInput { kind: d.stream.into(), content: d.content }).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(crate) static ENGINE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[tokio::test]
    async fn replay_records_executed_transport_not_historical_provider_or_custom_endpoint() {
        for (provider, endpoint) in [
            ("local", "http://127.0.0.1:8080/v1/systemone"),
            ("laya", "https://community.example/v1/systemone"),
            ("jev", "https://custom.example/v1/systemone"),
        ] {
            let original = storage::Run {
                id: "old-run".into(),
                prior_run_id: None,
                purpose: "evaluation".into(),
                duration_ms: None,
                stage_timings: None,
                prompt: String::new(),
                prompt_version: String::new(),
                contract_version: String::new(),
                model: "old-model".into(),
                provider: provider.into(),
                endpoint: endpoint.into(),
                effort: "structured-decision".into(),
                lifecycle: "completed".into(),
                created_at: String::new(),
                started_at: None,
                finished_at: None,
                diagnostics: vec![],
            };
            let transport = jev::Transport::jev();
            let (_sender, receiver) = tokio::sync::watch::channel(false);
            let output = jev::evaluate_with_transport(
                &transport,
                "Rust experience",
                &[],
                &BTreeMap::new(),
                None,
                receiver,
                |_| {},
                Some("success".into()),
            )
            .await;
            assert_eq!(output.lifecycle, "completed");
            let request = replay_request(
                "new-eval".into(),
                "old-eval",
                &original,
                &transport,
                output.resolved_model.unwrap(),
                output.diagnostics,
            );
            assert_eq!(request.provider, "jev");
            assert_eq!(request.endpoint, "https://api.typesafe.ai/v1/systemone");
            assert_ne!(request.model, "old-model");
            assert!(request.diagnostics.iter().any(|d| d.kind == "jev"));
            assert!(!request
                .diagnostics
                .iter()
                .any(|d| d.kind == "local" || d.kind == "laya"));
        }
    }
}

async fn replay(id: &str, persist: bool) {
    assert!(std::env::var_os("JOBFINDER_FAKE_JEV").is_none());
    let (store, session) = boundary().await;
    let backend = command_store::CommandStore::resolve(&store, &session)
        .await
        .expect("storage unavailable");
    let original = backend.load(id).await.expect("Evaluation unavailable");
    let run = original
        .runs
        .iter()
        .rev()
        .find(|r| r.effort == "structured-decision" && r.lifecycle == "completed")
        .expect("no completed provider Run");
    let command_store::CommandStore::Postgres(pool) = &backend else {
        panic!("replay needs saved history")
    };
    let old_report = storage::load_run_report(pool, id, &run.id)
        .await
        .unwrap()
        .expect("no sealed report for this Run");
    let remembered = backend
        .remembered()
        .await
        .unwrap()
        .into_iter()
        .filter(|q| persist || q.updated_at <= run.created_at)
        .map(|q| (q.normalized_statement, q.verdict))
        .collect::<BTreeMap<_, _>>();
    let (_sender, receiver) = tokio::sync::watch::channel(false);
    let start = std::time::Instant::now();
    let transport = jev::Transport::jev();
    let output = jev::evaluate_with_transport(
        &transport,
        &original.posting,
        &original.snapshots,
        &remembered,
        None,
        receiver,
        |_| {},
        None,
    )
    .await;
    println!("REPLAY eval={id} prior_run={} version={} profile={} profile_basis={} lifecycle={} outcome={} elapsed_ms={}", run.id,
        evaluation::PROMPT_VERSION, remembered.len(), if persist { "full_current" } else { "unchanged_saved_before_original_run" }, output.lifecycle, output.outcome, start.elapsed().as_millis());
    let report = output.report.expect("replay failed operationally");
    assert_eq!(output.lifecycle, "completed");
    let paths = original
        .snapshots
        .iter()
        .map(|s| s.source_path.clone())
        .collect::<Vec<_>>();
    assert!(evaluation::normalize_accepted_report(&report, &paths).is_some());
    println!(
        "RECALL before={} after={} remembered={}",
        status_counts(&old_report),
        status_counts(&report),
        report["criteria"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["qualification"]["source"] == "remembered")
            .count()
    );
    for diagnostic in output.diagnostics.iter().filter(|d| d.stream == "jev") {
        let response: jev::Response = serde_json::from_slice(&diagnostic.content).unwrap();
        for (id, answer) in response
            .answers
            .iter()
            .filter(|(id, _)| id.ends_with("_memory_resolve"))
        {
            println!(
                "REPLAY_COMPOSITION {id} choice={} confidence={}",
                answer.choice, answer.confidence
            );
        }
    }
    for old in old_report["criteria"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] == "unknown")
    {
        if let Some(new) = report["criteria"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["title"] == old["title"])
        {
            println!(
                "REPLAY_CRITERION {}",
                json!({"requirement": signal(old["title"].as_str().unwrap()), "before": old["status"], "after": new["status"], "source": new["qualification"]["source"], "matchKind": new["qualification"]["matchKind"],
                "savedStatement": new["qualification"]["statement"].as_str().map(signal), "originalSupport": new["qualification"]["supportingQualifications"].as_array().map(|items| items.iter().map(|q| json!({"statement":signal(q["statement"].as_str().unwrap()),"verdict":q["verdict"]})).collect::<Vec<_>>())})
            );
        }
    }
    if id == "112" {
        let english = report["criteria"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| {
                c["title"]
                    .as_str()
                    .unwrap()
                    .starts_with("You possess excellent communication skills in English")
            })
            .expect("English repro was lost in classification");
        assert_eq!(english["status"], "meets", "preexisting English AND technical communication should resolve the historical compound");
        let support = english["qualification"]["supportingQualifications"]
            .as_array()
            .map(|q| {
                q.iter()
                    .map(|s| s["statement"].as_str().unwrap())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| vec![english["qualification"]["statement"].as_str().unwrap()]);
        assert!(support.iter().any(|s| s.contains("english") || s.contains("englisch")), "full English credit needs an actual language source, not unrelated skills or the question's examples");
        assert!(
            support
                .iter()
                .any(|s| s.contains("technical") || s.contains("technisch")),
            "full compound credit needs an actual technical communication source"
        );
    }
    if persist {
        // Start Evaluation from history with the same frozen bytes; sealed reports stay immutable.
        let created = backend
            .create(storage::CreateEvaluationRequest {
                posting: original.posting.clone(),
                prepared_paragraphs: original.prepared_paragraphs.clone(),
                snapshots: original
                    .snapshots
                    .iter()
                    .map(|s| storage::SnapshotInput {
                        source_path: s.source_path.clone(),
                        content: s.content.clone(),
                        modified_unix_ms: s.modified_unix_ms.map(|n| n as u64),
                    })
                    .collect(),
            })
            .await
            .unwrap();
        let new_run = backend
            .append(
                replay_request(
                    created.id.clone(),
                    id,
                    run,
                    &transport,
                    output.resolved_model.unwrap(),
                    output.diagnostics,
                ),
                Some(("accepted", Some(report.clone()))),
            )
            .await
            .unwrap();
        let reloaded = backend.load(&created.id).await.unwrap();
        assert_eq!(reloaded.accepted_report.as_ref(), Some(&report));
        assert_eq!(reloaded.report_run_id.as_deref(), Some(new_run.id.as_str()));
        assert_eq!(reloaded.posting, original.posting);
        assert_eq!(reloaded.snapshots.len(), original.snapshots.len());
        assert_eq!(new_run.prompt_version, evaluation::PROMPT_VERSION);
        assert!(reloaded
            .snapshots
            .iter()
            .zip(&original.snapshots)
            .all(|(a, b)| a.content == b.content && a.source_path == b.source_path));
        assert_eq!(
            backend.load(id).await.unwrap().runs.len(),
            original.runs.len()
        );
        assert_eq!(
            storage::load_run_report(pool, id, &run.id)
                .await
                .unwrap()
                .as_ref(),
            Some(&old_report)
        );
        println!("PERSISTED eval={} run={} accepted=true frozen_inputs_identical=true original_report_preserved=true", created.id, new_run.id);
    }
    backend.close().await;
}

#[tokio::main]
async fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("audit") => audit().await,
        Some("live") => live().await,
        Some("minimal") => minimal().await,
        Some("replay") => {
            replay(
                &std::env::args().nth(2).expect("Evaluation ID required"),
                false,
            )
            .await
        }
        Some("retry") => {
            replay(
                &std::env::args().nth(2).expect("Evaluation ID required"),
                true,
            )
            .await
        }
        _ => panic!("usage: cargo run --example recall -- audit|live|minimal|replay ID|retry ID"),
    }
}
