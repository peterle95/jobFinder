ALTER TABLE runs
    ADD COLUMN provider TEXT NOT NULL DEFAULT 'jev'
        CHECK (octet_length(provider) BETWEEN 1 AND 64),
    ADD COLUMN endpoint TEXT NOT NULL DEFAULT 'https://api.typesafe.ai/v1/systemone'
        CHECK (octet_length(endpoint) BETWEEN 1 AND 2048);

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
        OR NEW.provider IS DISTINCT FROM OLD.provider
        OR NEW.endpoint IS DISTINCT FROM OLD.endpoint
        OR NEW.effort IS DISTINCT FROM OLD.effort
        OR NEW.duration_ms IS DISTINCT FROM OLD.duration_ms
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'run inputs and metadata are immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;
