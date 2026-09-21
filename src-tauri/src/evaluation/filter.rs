use super::{segments, CandidateRequirement, Version};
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
    text.trim_matches(|c: char| c == '#' || c == ':' || c.is_whitespace()).to_lowercase()
}

fn context_heading(text: &str) -> bool {
    matches!(heading(text).as_str(),
        "benefits" | "perks" | "compensation" | "salary" | "what we offer" | "our offer"
        | "about us" | "about the company" | "who we are" | "company overview"
        | "how to apply" | "application process" | "equal opportunity" | "diversity and inclusion")
}

pub(super) fn known_heading(text: &str) -> bool {
    context_heading(text) || matches!(heading(text).as_str(),
        "requirements" | "qualifications" | "required qualifications" | "preferred qualifications"
        | "what you bring" | "your profile" | "about you" | "skills" | "experience"
        | "responsibilities" | "your responsibilities" | "what you'll do" | "what you will do"
        | "the role" | "about the role" | "nice to have" | "must have")
}

fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

fn exclusion(requirement: &CandidateRequirement) -> Option<&'static str> {
    let text = requirement.text.to_lowercase();
    if contains_any(&text, &[
        "equal opportunity", "equal opportunities", "regardless of", "without regard to",
        "privacy policy", "cookie policy", "all rights reserved", "reasonable accommodation",
    ]) {
        return Some("Employer policy or legal boilerplate, not CV evidence.");
    }
    if contains_any(&text, &[
        "apply now", "click here", "submit your", "send your cv", "send your resume",
        "send your résumé", "application deadline", "applications close", "reference number",
        "recruitment agencies", "recruiting agencies",
    ]) {
        return Some("Application instructions, not a qualification to compare with a CV.");
    }
    if ["salary:", "compensation:", "job id:", "posted:", "job type:", "employment type:"]
        .iter().any(|prefix| text.starts_with(prefix)) {
        return Some("Job-ad metadata, not a qualification to compare with a CV.");
    }
    // Keep explicit candidate requirements even inside a mislabeled benefits section.
    let candidate = contains_any(&text, &[
        "you must", "you have", "you bring", "you will", "you'll", "must have", "required",
        "experience with", "experience in", "experience of", "proficien", "knowledge of",
        "ability to", "skilled in", "degree in", "fluent in", "fluency in", "certification",
        "work authorization", "work authorisation", "right to work", "work permit",
    ]);
    if !candidate && context_heading(&requirement.heading) {
        return Some("Company, benefits, or application section; no explicit candidate requirement.");
    }
    if !candidate && contains_any(&text, &[
        "we offer", "we provide", "our company", "our mission", "we are a", "we're a",
        "competitive salary", "paid time off", "paid leave", "health insurance", "dental insurance",
        "pension scheme", "pension plan", "free lunch", "gym membership", "annual leave",
    ]) {
        return Some("Employer background or benefits, not a candidate qualification.");
    }
    None
}

/// Local, deterministic prefilter. It never uses CV overlap to hide missing skills.
pub fn prepare(posting: &str) -> (Vec<CandidateRequirement>, FilterReport) {
    let mut selected = Vec::new();
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    // ponytail: English section/phrase rules; retain ambiguous text for Jev review.
    // Add language-specific rules when multilingual postings need equivalent filtering.
    let candidates = segments(posting, Version::V2);
    let truncated = candidates.len() > 2048;
    for requirement in candidates.into_iter().take(2048) {
        let duplicate_key = requirement.text.trim_end_matches(['.', '!', '?'])
            .split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let reason = if let Some(reason) = exclusion(&requirement) {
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
            reason: reason.unwrap_or("Potential qualification or role duty; retained for Jev to classify and compare."),
        });
    }
    (selected, FilterReport { algorithm: "cv-relevance.v2", truncated, items })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_context_not_missing_skills_and_applies_cap_after_filtering() {
        let posting = "About us\nWe are a software company.\nBenefits\nCompetitive salary. Paid time off.\nRequirements\nRust experience\nKubernetes certification required\nRust experience.\nResponsibilities\nBuild APIs with Node.js and .NET\nHow to apply\nSubmit your CV online.";
        let (selected, report) = prepare(posting);
        assert_eq!(selected.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), [
            "Rust experience", "Kubernetes certification required", "Build APIs with Node.js and .NET",
        ]);
        assert_eq!(report.items.iter().filter(|item| item.included).count(), 3);
        assert!(report.items.iter().all(|item| posting.contains(&item.requirement.text)));
        assert!(report.items.iter().any(|item| item.reason.starts_with("Duplicate")));
        let long = format!("Benefits:\n{}\nRequirements:\n{}", "Free lunch\n".repeat(80),
            (0..70).map(|i| format!("Skill {i} required\n")).collect::<String>());
        let (selected, report) = prepare(&long);
        assert_eq!(selected.len(), 64);
        assert_eq!(selected[0].text, "Skill 0 required");
        assert_eq!(report.items.iter().filter(|i| i.reason.starts_with("Not sent:")).count(), 6);
        assert!(prepare("Benefits\nFree lunch\n").0.is_empty());
        assert!(prepare("\n--\n").0.is_empty());
        assert_eq!(prepare("Benefits:\nWork authorization required\nRequirements:\nC++\nC#").0.len(), 3);
        assert_eq!(prepare("Preferred qualifications\nRust\nRequired qualifications\nRust").0.len(), 2);
        assert!(prepare("Salary: £70,000\nApply now").0.is_empty());
        let (_, report) = prepare(&"Free lunch\n".repeat(2050));
        assert!(report.truncated);
        assert_eq!(report.items.len(), 2048);
        // V1's existing segmentation/limit remains unchanged.
        assert_eq!(super::super::requirements(&long).len(), 64);
    }
}
