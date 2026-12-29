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

CREATE TABLE IF NOT EXISTS improvement_proposals (
    id TEXT PRIMARY KEY,
    task TEXT NOT NULL REFERENCES improvement_tasks(id),
    state TEXT NOT NULL CHECK(state IN ('generating','pending','applying','applied','discarded','failed','interrupted')),
    summary TEXT,
    changes TEXT,
    error TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    reviewed_at TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS improvement_proposals_by_task ON improvement_proposals(task);
CREATE UNIQUE INDEX IF NOT EXISTS improvement_proposal_open ON improvement_proposals(task)
    WHERE state IN ('generating','pending','applying');

UPDATE improvement_proposals
SET state='interrupted', error='Se interrumpió la propuesta. Revisá el diff de la copia antes de volver a intentarlo.'
WHERE state IN ('generating','applying');

CREATE TABLE IF NOT EXISTS improvement_preview_checks (
    check_id TEXT PRIMARY KEY REFERENCES improvement_checks(id),
    proposal TEXT NOT NULL REFERENCES improvement_proposals(id),
    base_commit TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS improvement_agent_checks (
    check_id TEXT PRIMARY KEY REFERENCES improvement_preview_checks(check_id)
) STRICT;

CREATE TABLE IF NOT EXISTS improvement_chats (
    task TEXT PRIMARY KEY REFERENCES improvement_tasks(id),
    session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS improvement_chats_by_session ON improvement_chats(session);

CREATE TABLE IF NOT EXISTS improvement_agent_progress (
    proposal TEXT PRIMARY KEY REFERENCES improvement_proposals(id) ON DELETE CASCADE,
    checkpoint TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS improvement_test_profiles (
    task TEXT PRIMARY KEY REFERENCES improvement_tasks(id) ON DELETE CASCADE,
    profile TEXT NOT NULL CHECK(profile IN ('cargo','npm','unittest','pytest'))
) STRICT;

CREATE TABLE IF NOT EXISTS improvement_application_bases (
    proposal TEXT PRIMARY KEY REFERENCES improvement_proposals(id),
    base_commit TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS improvement_deliveries (
    proposal TEXT PRIMARY KEY REFERENCES improvement_application_bases(proposal),
    check_id TEXT NOT NULL REFERENCES improvement_checks(id),
    branch TEXT NOT NULL,
    commit_id TEXT NOT NULL,
    prepared INTEGER NOT NULL DEFAULT 0 CHECK(prepared IN (0,1))
) STRICT;
