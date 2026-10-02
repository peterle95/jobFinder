CREATE TABLE application_content_library (
    id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    revision BIGINT NOT NULL DEFAULT 0 CHECK (revision >= 0),
    content JSONB NOT NULL DEFAULT '{"facts":[],"passages":[]}' CHECK (jsonb_typeof(content) = 'object')
);
INSERT INTO application_content_library (id) VALUES (TRUE);
