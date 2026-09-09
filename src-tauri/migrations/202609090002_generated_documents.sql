CREATE TABLE generated_documents (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    evaluation_id BIGINT NOT NULL REFERENCES evaluations(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('cv', 'cover_letter')),
    generated_content TEXT NOT NULL CHECK (octet_length(generated_content) BETWEEN 1 AND 1048576),
    content TEXT NOT NULL CHECK (octet_length(content) <= 1048576),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (evaluation_id, kind)
);

CREATE FUNCTION protect_generated_documents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id <> OLD.id
        OR NEW.evaluation_id <> OLD.evaluation_id
        OR NEW.kind <> OLD.kind
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'generated document identity and original content are immutable' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER generated_documents_protect
BEFORE UPDATE ON generated_documents
FOR EACH ROW EXECUTE FUNCTION protect_generated_documents();
