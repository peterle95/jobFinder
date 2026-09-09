CREATE TABLE evaluations (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    posting TEXT NOT NULL CHECK (octet_length(posting) BETWEEN 1 AND 1048576),
    lifecycle TEXT NOT NULL DEFAULT 'submitted'
        CHECK (lifecycle IN ('submitted', 'running', 'accepted', 'failed', 'incomplete', 'cancelled')),
    accepted_report JSONB,
    inputs_sealed BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE source_snapshots (
    evaluation_id BIGINT NOT NULL REFERENCES evaluations(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    source_path TEXT NOT NULL CHECK (octet_length(source_path) BETWEEN 1 AND 32768),
    content BYTEA NOT NULL,
    byte_length BIGINT NOT NULL CHECK (byte_length >= 0 AND byte_length = octet_length(content)),
    modified_unix_ms BIGINT CHECK (modified_unix_ms >= 0),
    PRIMARY KEY (evaluation_id, position)
);

CREATE TABLE runs (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    evaluation_id BIGINT NOT NULL REFERENCES evaluations(id) ON DELETE CASCADE,
    prior_run_id BIGINT,
    prompt TEXT NOT NULL CHECK (octet_length(prompt) BETWEEN 1 AND 1048576),
    prompt_version TEXT NOT NULL CHECK (octet_length(prompt_version) BETWEEN 1 AND 128),
    contract_version TEXT NOT NULL CHECK (octet_length(contract_version) BETWEEN 1 AND 128),
    model TEXT NOT NULL CHECK (octet_length(model) BETWEEN 1 AND 256),
    effort TEXT NOT NULL CHECK (octet_length(effort) BETWEEN 1 AND 128),
    lifecycle TEXT NOT NULL
        CHECK (lifecycle IN ('queued', 'running', 'completed', 'failed', 'incomplete', 'cancelled')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    started_at TIMESTAMPTZ,
    finished_at TIMESTAMPTZ,
    UNIQUE (evaluation_id, id),
    FOREIGN KEY (evaluation_id, prior_run_id)
        REFERENCES runs(evaluation_id, id)
        DEFERRABLE INITIALLY DEFERRED,
    CHECK (prior_run_id IS NULL OR prior_run_id <> id)
);

CREATE INDEX runs_evaluation_created_idx ON runs(evaluation_id, created_at, id);

CREATE TABLE diagnostics (
    evaluation_id BIGINT NOT NULL REFERENCES evaluations(id) ON DELETE CASCADE,
    run_id BIGINT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    kind TEXT NOT NULL CHECK (octet_length(kind) BETWEEN 1 AND 32),
    content BYTEA NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, position),
    FOREIGN KEY (evaluation_id, run_id)
        REFERENCES runs(evaluation_id, id)
        DEFERRABLE INITIALLY DEFERRED
);

CREATE FUNCTION protect_evaluation_inputs() RETURNS trigger LANGUAGE plpgsql AS $$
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
    RETURN NEW;
END;
$$;

CREATE TRIGGER evaluations_protect_inputs
BEFORE UPDATE ON evaluations
FOR EACH ROW EXECUTE FUNCTION protect_evaluation_inputs();

-- Child rows are deleted only through ON DELETE CASCADE from their owning
-- Evaluation; the command API exposes no direct child delete. DELETE is
-- therefore allowed here so cascades can complete, while INSERT after sealing
-- and all UPDATEs remain blocked.
CREATE FUNCTION protect_source_snapshots() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    sealed BOOLEAN;
BEGIN
    IF TG_OP = 'INSERT' THEN
        SELECT inputs_sealed INTO sealed FROM evaluations WHERE id = NEW.evaluation_id;
    ELSE
        SELECT bool_or(inputs_sealed) INTO sealed
        FROM evaluations
        WHERE id IN (OLD.evaluation_id, NEW.evaluation_id);
    END IF;
    IF sealed THEN
        RAISE EXCEPTION 'submitted source snapshots are immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER source_snapshots_protect
BEFORE INSERT OR UPDATE ON source_snapshots
FOR EACH ROW EXECUTE FUNCTION protect_source_snapshots();

CREATE FUNCTION protect_run_history() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id
        OR NEW.evaluation_id <> OLD.evaluation_id
        OR NEW.prior_run_id IS DISTINCT FROM OLD.prior_run_id
        OR NEW.prompt IS DISTINCT FROM OLD.prompt
        OR NEW.prompt_version IS DISTINCT FROM OLD.prompt_version
        OR NEW.contract_version IS DISTINCT FROM OLD.contract_version
        OR NEW.model IS DISTINCT FROM OLD.model
        OR NEW.effort IS DISTINCT FROM OLD.effort
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'run inputs and metadata are immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER runs_protect_history
BEFORE UPDATE ON runs
FOR EACH ROW EXECUTE FUNCTION protect_run_history();

CREATE FUNCTION protect_diagnostics() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'diagnostics are immutable' USING ERRCODE = '23514';
    RETURN NULL;
END;
$$;

CREATE TRIGGER diagnostics_protect
BEFORE UPDATE ON diagnostics
FOR EACH ROW EXECUTE FUNCTION protect_diagnostics();
