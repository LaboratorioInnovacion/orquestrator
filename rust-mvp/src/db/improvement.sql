CREATE TABLE IF NOT EXISTS improvement_tasks (
    id TEXT PRIMARY KEY,
    repository TEXT NOT NULL,
    objective TEXT NOT NULL,
    acceptance TEXT NOT NULL,
    directory TEXT NOT NULL UNIQUE,
    branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
) STRICT;

CREATE TABLE IF NOT EXISTS improvement_checks (
    id TEXT PRIMARY KEY,
    task TEXT NOT NULL REFERENCES improvement_tasks(id),
    state TEXT NOT NULL CHECK(state IN ('running','passed','failed','cancelled','timed_out','interrupted')),
    output BLOB NOT NULL DEFAULT X'',
    truncated INTEGER NOT NULL DEFAULT 0,
    started_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    finished_at TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS improvement_checks_by_task ON improvement_checks(task);
CREATE UNIQUE INDEX IF NOT EXISTS improvement_check_running ON improvement_checks(task) WHERE state='running';

UPDATE improvement_checks
SET state='interrupted', finished_at=CURRENT_TIMESTAMP
WHERE state='running';
