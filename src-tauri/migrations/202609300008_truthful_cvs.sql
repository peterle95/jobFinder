CREATE TABLE cv_workspaces (
    evaluation_id BIGINT PRIMARY KEY REFERENCES evaluations(id) ON DELETE CASCADE,
    language TEXT NOT NULL CHECK (language IN ('en', 'de')),
    facts JSONB NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(facts) = 'array'),
    dismissed JSONB NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(dismissed) = 'array'),
    review JSONB,
    revision BIGINT NOT NULL CHECK (revision > 0)
);

CREATE TABLE reusable_cv_facts (
    id TEXT PRIMARY KEY CHECK (length(id) BETWEEN 1 AND 80),
    fact JSONB NOT NULL CHECK (jsonb_typeof(fact) = 'object')
);

-- Explicit replacement is a new generation. Ordinary edits retain provenance.
CREATE OR REPLACE FUNCTION protect_generated_documents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id OR NEW.evaluation_id <> OLD.evaluation_id
        OR NEW.kind <> OLD.kind OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'generated document identity is immutable' USING ERRCODE = '23514';
    END IF;
    IF NEW.generated_content IS DISTINCT FROM OLD.generated_content
        AND NEW.generation_run_id IS NOT DISTINCT FROM OLD.generation_run_id THEN
        RAISE EXCEPTION 'replacement requires a new generation run' USING ERRCODE = '23514';
    END IF;
    IF NEW.generation_run_id IS DISTINCT FROM OLD.generation_run_id AND NOT EXISTS (
        SELECT 1 FROM runs WHERE id = NEW.generation_run_id
        AND evaluation_id = NEW.evaluation_id AND purpose = 'document_generation' AND lifecycle = 'completed'
    ) THEN
        RAISE EXCEPTION 'replacement requires a completed generation run' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;
