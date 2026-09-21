CREATE TABLE run_stage_timings (
    run_id BIGINT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    prompt_build_ms BIGINT NOT NULL CHECK (prompt_build_ms >= 0),
    model_run_ms BIGINT NOT NULL CHECK (model_run_ms >= 0),
    normalization_ms BIGINT NOT NULL CHECK (normalization_ms >= 0),
    persistence_ms BIGINT NOT NULL CHECK (persistence_ms >= 0)
);

CREATE FUNCTION protect_run_stage_timings() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'run stage timings are immutable' USING ERRCODE = '23514';
END;
$$;

CREATE TRIGGER run_stage_timings_protect
BEFORE UPDATE ON run_stage_timings
FOR EACH ROW EXECUTE FUNCTION protect_run_stage_timings();
