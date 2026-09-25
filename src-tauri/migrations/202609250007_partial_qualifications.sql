ALTER TABLE remembered_qualifications
    DROP CONSTRAINT remembered_qualifications_verdict_check,
    ADD CONSTRAINT remembered_qualifications_verdict_check
        CHECK (verdict IN ('have', 'partially_have', 'have_not'));
