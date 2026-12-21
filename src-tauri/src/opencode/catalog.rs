use super::{executable, execute, resolve_model, valid_model_reference, Invocation, ProcessResult};
use crate::{setup::Store, storage::StorageError};
use serde::Serialize;
use serde_json::Value;
use std::{path::Path, sync::Mutex, time::Duration};
use tauri::State;

const UNAVAILABLE: &str =
    "Could not load models from OpenCode. Check the connection and refresh models.";

#[derive(Clone, Serialize)]
pub(crate) struct Model {
    id: String,
    name: String,
    efforts: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Choices {
    models: Vec<Model>,
    current: Option<String>,
}

// Only references offered by the native catalog can become CLI arguments.
#[derive(Default)]
pub(crate) struct Catalog(Mutex<Vec<Model>>);

impl Catalog {
    pub(crate) fn check(&self, selected: Option<&str>) -> Result<(), StorageError> {
        let Some(reference) = selected else {
            return Ok(());
        };
        let (id, effort) = reference
            .split_once('#')
            .map_or((reference, None), |(id, e)| (id, Some(e)));
        if self.0.lock().is_ok_and(|models| {
            models.iter().any(|m| {
                m.id == id && effort.is_none_or(|value| m.efforts.iter().any(|e| e == value))
            })
        }) {
            return Ok(());
        }
        Err(StorageError {
            code: "model_unavailable",
            message: "Refresh OpenCode models and choose an available model and effort.",
        })
    }
}

fn reference(item: &Value) -> Option<String> {
    let provider = item["providerID"].as_str()?;
    let id = item["id"].as_str()?;
    let model = format!("{provider}/{id}");
    (valid_model_reference(&model)
        && !provider.contains('/')
        && !model.starts_with('-')
        && !model.contains('#'))
    .then_some(model)
}

fn parse(data: &Value) -> Option<Vec<Model>> {
    let mut models = Vec::new();
    for item in data.as_array()? {
        if item["enabled"] != true
            || item["type"] != "chat"
            || item["capabilities"]["output"]
                .as_array()
                .is_some_and(|outputs| !outputs.iter().any(|o| o == "text"))
        {
            continue;
        }
        let Some(id) = reference(item) else { continue };
        let name = item["name"]
            .as_str()
            .filter(|n| !n.trim().is_empty() && n.len() <= 256)
            .unwrap_or(&id)
            .to_owned();
        let efforts = item["variants"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["enabled"] != false)
            .filter_map(|v| v["id"].as_str())
            .filter(|effort| valid_model_reference(&format!("{id}#{effort}")))
            .map(str::to_owned)
            .collect();
        models.push(Model { id, name, efforts });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    Some(models)
}

async fn api(exe: &Path, cwd: &Path, path: &str) -> Option<Value> {
    let invocation = Invocation {
        executable: exe.to_owned(),
        current_directory: cwd.to_owned(),
        arguments: ["api", "get", path].into_iter().map(Into::into).collect(),
    };
    let ProcessResult::Finished {
        exit_code: Some(0),
        timed_out: false,
        io_failed: false,
        diagnostics_overflowed: false,
        diagnostics,
        ..
    } = execute(
        invocation,
        None,
        Some(Duration::from_secs(15)),
        None,
        |_| {},
    )
    .await
    else {
        return None;
    };
    let bytes: Vec<_> = diagnostics
        .into_iter()
        .filter(|d| d.stream == "stdout")
        .flat_map(|d| d.content)
        .collect();
    let mut envelope: Value = serde_json::from_slice(&bytes).ok()?;
    Some(envelope.get_mut("data")?.take())
}

async fn discover(cwd: &Path) -> Result<Choices, &'static str> {
    let exe = executable().await.ok_or("OpenCode was not found.")?;
    let (data, current) = tokio::join!(api(&exe, cwd, "/api/model"), resolve_model(&exe, cwd));
    let models = parse(&data.ok_or(UNAVAILABLE)?).ok_or(UNAVAILABLE)?;
    let current = match current {
        Some(model) => Some(model),
        None => api(&exe, cwd, "/api/model/default")
            .await
            .as_ref()
            .and_then(reference),
    };
    Ok(Choices { models, current })
}

#[tauri::command]
pub(crate) async fn opencode_models(
    store: State<'_, Store>,
    catalog: State<'_, Catalog>,
) -> Result<Choices, &'static str> {
    let config = store
        .load()
        .config
        .ok_or("Save local settings before loading OpenCode models.")?;
    let choices = discover(Path::new(&config.working_directory)).await?;
    *catalog.0.lock().map_err(|_| UNAVAILABLE)? = choices.models.clone();
    Ok(choices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_exposes_only_enabled_chat_models_and_their_own_efforts() {
        let data = json!([
            {"id":"a","providerID":"demo","name":"Model A","type":"chat","enabled":true,
             "settings":{"headers":"PRIVATE"},"variants":[{"id":"high"},{"id":"bad#level"},{"id":"off","enabled":false}]},
            {"id":"b","providerID":"demo","type":"chat","enabled":true},
            {"id":"c","providerID":"demo","type":"chat","enabled":false},
            {"id":"d","providerID":"demo","type":"image","enabled":true},
            {"id":"e","providerID":"demo","type":"chat","enabled":true,"capabilities":{"output":["audio"]}}
        ]);
        let models = parse(&data).unwrap();
        assert_eq!(models.len(), 2);
        assert!(!serde_json::to_string(&models).unwrap().contains("PRIVATE"));
        let catalog = Catalog(Mutex::new(models));
        for id in ["demo/a", "demo/a#high", "demo/b"] {
            catalog.check(Some(id)).unwrap();
        }
        for id in [
            "demo/b#high",
            "demo/a#off",
            "demo/a#bad#level",
            "demo/c",
            "--auto",
        ] {
            assert!(catalog.check(Some(id)).is_err());
        }
    }

    #[tokio::test]
    #[ignore = "requires installed OpenCode with at least one enabled chat model"]
    async fn installed_opencode_lists_models() {
        let workspace = tempfile::tempdir().unwrap();
        let choices = discover(workspace.path()).await.unwrap();
        assert!(!choices.models.is_empty());
        println!(
            "{} chat models, {} with effort options",
            choices.models.len(),
            choices
                .models
                .iter()
                .filter(|m| !m.efforts.is_empty())
                .count()
        );
    }
}
