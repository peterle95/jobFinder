CREATE TABLE remembered_qualifications (
    normalized_statement TEXT PRIMARY KEY
        CHECK (octet_length(normalized_statement) BETWEEN 1 AND 2000),
    verdict TEXT NOT NULL CHECK (verdict IN ('have', 'have_not')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
