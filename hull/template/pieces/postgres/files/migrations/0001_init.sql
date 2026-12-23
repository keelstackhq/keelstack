-- Plain Postgres only: no vendor extensions, so any managed Postgres can run it.
-- Replace this placeholder table with your first real schema. Never edit an applied migration:
-- add a new file (`0002_<what>.sql`).
CREATE TABLE IF NOT EXISTS notes (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    body       TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
