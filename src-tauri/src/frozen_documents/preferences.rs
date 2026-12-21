//! Language-scoped Writing Preferences shared by both generators.
use crate::documents::DocumentLanguage;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preference {
    pub rule: String,
    pub language: String,
    pub review_id: String,
}

pub(crate) fn language_name(language: DocumentLanguage) -> &'static str {
    match language {
        DocumentLanguage::English => "english",
        DocumentLanguage::German => "german",
    }
}

pub(super) fn rules_for(preferences: &[Preference], language: DocumentLanguage) -> Vec<String> {
    preferences
        .iter()
        .filter(|p| p.language == "both" || p.language == language_name(language))
        .map(|p| p.rule.clone())
        .collect()
}

pub(super) fn append_preferences(prompt: &mut String, preferences: &[Preference]) {
    if !preferences.is_empty() {
        prompt.push_str("\nWriting preferences (cover letter only; apply only for the indicated language, never add unsupported claims):\n");
        for preference in preferences {
            prompt.push_str(&format!(
                "{}: {}\n",
                preference.language,
                preference.rule.replace('_', " ")
            ));
        }
    }
}
