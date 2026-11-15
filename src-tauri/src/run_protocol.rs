//! Shared Run protocol types for the Evaluation decision engine.
//! Document generation is deterministic and does not use this protocol.
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunDiagnostic {
    pub stream: &'static str,
    pub content: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEvent {
    pub contract_version: &'static str,
    #[serde(flatten)]
    pub detail: RunEventDetail,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RunEventDetail {
    Started,
    RequirementsFiltered {
        filter: crate::evaluation::filter::FilterReport,
    },
    Activity {
        timestamp: u64,
        activity: &'static str,
    },
    Finished {
        lifecycle: &'static str,
        outcome: &'static str,
        exit_code: Option<i32>,
        resolved_model: Option<String>,
        effort: Option<String>,
        report: Option<Value>,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunOutput {
    pub contract_version: &'static str,
    pub lifecycle: &'static str,
    pub outcome: &'static str,
    pub exit_code: Option<i32>,
    pub resolved_model: Option<String>,
    pub effort: Option<String>,
    pub report: Option<Value>,
    #[serde(skip_serializing)]
    pub diagnostics: Vec<RunDiagnostic>,
}

pub(crate) fn finished_event(output: &RunOutput) -> RunEvent {
    RunEvent {
        contract_version: output.contract_version,
        detail: RunEventDetail::Finished {
            lifecycle: output.lifecycle,
            outcome: output.outcome,
            exit_code: output.exit_code,
            resolved_model: output.resolved_model.clone(),
            effort: output.effort.clone(),
            report: output.report.clone(),
        },
    }
}
