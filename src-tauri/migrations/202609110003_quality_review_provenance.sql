ALTER TABLE runs
    ADD COLUMN purpose TEXT NOT NULL DEFAULT 'evaluation'
        CHECK (purpose IN ('evaluation', 'document_generation')),
    ADD COLUMN duration_ms BIGINT CHECK (duration_ms >= 0);

ALTER TABLE evaluations
    ADD COLUMN accepted_run_id BIGINT,
    ADD CONSTRAINT evaluations_accepted_run_fk
        FOREIGN KEY (id, accepted_run_id)
        REFERENCES runs(evaluation_id, id)
        DEFERRABLE INITIALLY DEFERRED;

ALTER TABLE generated_documents
    ADD COLUMN generation_run_id BIGINT,
    ADD CONSTRAINT generated_documents_generation_run_fk
        FOREIGN KEY (evaluation_id, generation_run_id)
        REFERENCES runs(evaluation_id, id)
        DEFERRABLE INITIALLY DEFERRED;

CREATE OR REPLACE FUNCTION protect_evaluation_inputs() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'evaluation identity is immutable' USING ERRCODE = '23514';
    END IF;
    IF OLD.inputs_sealed AND (NEW.posting IS DISTINCT FROM OLD.posting OR NOT NEW.inputs_sealed) THEN
        RAISE EXCEPTION 'submitted evaluation inputs are immutable' USING ERRCODE = '23514';
    END IF;
    IF OLD.accepted_report IS NOT NULL AND NEW.accepted_report IS DISTINCT FROM OLD.accepted_report THEN
        RAISE EXCEPTION 'accepted report is immutable' USING ERRCODE = '23514';
    END IF;
    IF NEW.accepted_run_id IS DISTINCT FROM OLD.accepted_run_id
        AND NOT (
            OLD.accepted_report IS NULL
            AND NEW.accepted_report IS NOT NULL
            AND OLD.accepted_run_id IS NULL
            AND NEW.accepted_run_id IS NOT NULL
        ) THEN
        RAISE EXCEPTION 'accepted run provenance is immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION protect_run_history() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id
        OR NEW.evaluation_id <> OLD.evaluation_id
        OR NEW.prior_run_id IS DISTINCT FROM OLD.prior_run_id
        OR NEW.purpose IS DISTINCT FROM OLD.purpose
        OR NEW.prompt IS DISTINCT FROM OLD.prompt
        OR NEW.prompt_version IS DISTINCT FROM OLD.prompt_version
        OR NEW.contract_version IS DISTINCT FROM OLD.contract_version
        OR NEW.model IS DISTINCT FROM OLD.model
        OR NEW.effort IS DISTINCT FROM OLD.effort
        OR NEW.duration_ms IS DISTINCT FROM OLD.duration_ms
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'run inputs and metadata are immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION protect_generated_documents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id
        OR NEW.evaluation_id <> OLD.evaluation_id
        OR NEW.kind <> OLD.kind
        OR NEW.generated_content IS DISTINCT FROM OLD.generated_content
        OR NEW.generation_run_id IS DISTINCT FROM OLD.generation_run_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'generated document identity, original content, and provenance are immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;
