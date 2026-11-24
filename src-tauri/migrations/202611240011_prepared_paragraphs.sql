ALTER TABLE evaluations ADD COLUMN prepared_paragraphs BYTEA
    CHECK (octet_length(prepared_paragraphs) <= 65536);

CREATE FUNCTION protect_prepared_paragraphs() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'submitted Prepared Paragraphs are immutable' USING ERRCODE = '23514';
END;
$$;

CREATE TRIGGER prepared_paragraphs_are_immutable
BEFORE UPDATE ON evaluations FOR EACH ROW
WHEN (OLD.inputs_sealed AND NEW.prepared_paragraphs IS DISTINCT FROM OLD.prepared_paragraphs)
EXECUTE FUNCTION protect_prepared_paragraphs();
