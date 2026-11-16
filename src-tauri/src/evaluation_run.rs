//! Shared Evaluation start/retry execution, terminal validation and recording.
#[cfg(test)]
use crate::operation_tests;
use crate::{
    active_operation::Operation, command_store::CommandStore, evaluation, jev, opencode,
    setup::Config, storage,
};
use tauri::ipc::Channel;

pub(crate) async fn execute(
    backend: &CommandStore<'_>,
    config: &Config,
    evaluation: storage::Evaluation,
    prior_run_id: Option<String>,
    timeout_ms: Option<u64>,
    on_event: Channel<opencode::RunEvent>,
    operation: &Operation<'_>,
) -> Result<storage::Evaluation, storage::StorageError> {
    let prompt = format!("{}: cv-relevance.v2 local filter, then classify up to 64 segments; score only required/preferred qualifications with weights 3/1; compare top-6 frozen career chunks; discover all saved corrections in groups of 18 (at most 20 options), independently verify applicability (full >= 0.70, positive components >= 0.50), compose verified components only at >= 0.70; confirmations/exact corrections take precedence; equivalent contradictory verdicts stay unknown. Selected snapshots: {}.", evaluation::PROMPT_VERSION, evaluation.snapshots.len());
    let identities = evaluation
        .snapshots
        .iter()
        .map(|snapshot| snapshot.source_path.clone())
        .collect::<Vec<_>>();
    let result = async {
        let remembered = backend
            .remembered()
            .await?
            .into_iter()
            .map(|q| (q.normalized_statement, q.verdict))
            .collect();
        let transport = jev::Transport::from_config(config);
        let output = jev::evaluate_with_transport(
            &transport,
            &evaluation.posting,
            &evaluation.snapshots,
            &remembered,
            timeout_ms,
            operation.cancellation(),
            |event| {
                if !matches!(&event.detail, opencode::RunEventDetail::Finished { .. }) {
                    let _ = on_event.send(event);
                }
            },
            std::env::var("JOBFINDER_FAKE_JEV").ok(),
        )
        .await;
        #[cfg(test)]
        operation_tests::pause(config, operation_tests::Phase::OutputReady).await;
        let mut output = operation.accept_output(output);
        #[cfg(test)]
        operation_tests::pause(config, operation_tests::Phase::Accepting).await;
        let mut run_lifecycle = output.lifecycle.to_string();
        let mut evaluation_lifecycle = match run_lifecycle.as_str() {
            "completed" => "accepted",
            "failed" => "failed",
            "cancelled" => "cancelled",
            _ => "incomplete",
        };
        let report = if run_lifecycle == "completed" {
            output
                .report
                .as_ref()
                .and_then(|value| evaluation::normalize_accepted_report(value, &identities))
        } else {
            None
        };
        if evaluation_lifecycle == "accepted" && report.is_none() {
            run_lifecycle = "failed".into();
            evaluation_lifecycle = "failed";
            output.lifecycle = "failed";
            output.outcome = "rejected_output";
            output.report = None;
        } else {
            output.report = report.clone();
        }
        let terminal_event = opencode::finished_event(&output);
        backend
            .append(
                storage::PersistRunRequest {
                    evaluation_id: evaluation.id.clone(),
                    prior_run_id,
                    prompt,
                    prompt_version: evaluation::PROMPT_VERSION.into(),
                    contract_version: evaluation::CONTRACT_VERSION.into(),
                    model: output.resolved_model.unwrap_or("unresolved".into()),
                    provider: transport.provider.clone(),
                    endpoint: transport.endpoint.clone(),
                    effort: output.effort.unwrap_or("unresolved".into()),
                    lifecycle: run_lifecycle,
                    diagnostics: output
                        .diagnostics
                        .into_iter()
                        .map(|diagnostic| storage::DiagnosticInput {
                            kind: diagnostic.stream.to_string(),
                            content: diagnostic.content,
                        })
                        .collect(),
                },
                Some((evaluation_lifecycle, report)),
            )
            .await?;
        let loaded = backend.load(&evaluation.id).await?;
        // Engine completion is not terminal acceptance. Announce only a recorded,
        // reloadable result (in memory for Session, committed for PostgreSQL).
        let _ = on_event.send(terminal_event);
        Ok(loaded)
    }
    .await;
    result
}
