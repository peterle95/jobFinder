-- A 2000-character Unicode requirement can exceed a B-tree text key's limit.
-- Keep its complete exact-match statement, with md5 (immutable, unlike sha256
-- over bytea) as the fixed-size uniqueness key. Writes guard on full-statement
-- equality so a hash collision fails closed instead of overwriting another
-- qualification.
ALTER TABLE remembered_qualifications
    DROP CONSTRAINT remembered_qualifications_pkey,
    DROP CONSTRAINT remembered_qualifications_normalized_statement_check,
    ADD CHECK (octet_length(normalized_statement) BETWEEN 1 AND 24000);
CREATE UNIQUE INDEX remembered_qualifications_statement_key
ON remembered_qualifications ((md5(normalized_statement)));

-- Corrections are new reports attached to new Runs; the original accepted
-- report, inputs, and diagnostics retain their existing immutability guards.
CREATE TABLE recalculated_reports (
    evaluation_id BIGINT NOT NULL REFERENCES evaluations(id) ON DELETE CASCADE,
    run_id BIGINT PRIMARY KEY,
    report JSONB NOT NULL,
    FOREIGN KEY (evaluation_id, run_id) REFERENCES runs(evaluation_id, id)
);

CREATE TRIGGER recalculated_reports_protect
BEFORE UPDATE ON recalculated_reports
FOR EACH ROW EXECUTE FUNCTION protect_diagnostics();

CREATE VIEW current_evaluation_reports AS
SELECT e.id AS evaluation_id,
       COALESCE(c.report, e.accepted_report) AS report,
       COALESCE(c.run_id, e.accepted_run_id, (
           SELECT r.id FROM runs r
           WHERE r.evaluation_id = e.id AND r.lifecycle = 'completed'
             AND r.purpose = 'evaluation'
           ORDER BY r.created_at, r.id LIMIT 1
       )) AS run_id
FROM evaluations e
LEFT JOIN LATERAL (
    SELECT report, run_id FROM recalculated_reports
    WHERE evaluation_id = e.id ORDER BY run_id DESC LIMIT 1
) c ON TRUE;
