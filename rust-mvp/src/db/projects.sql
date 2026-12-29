CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY, title TEXT NOT NULL, objective TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 0 CHECK(active IN (0,1))
) STRICT;
CREATE TABLE IF NOT EXISTS chat_project_bindings (
    session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    project TEXT NOT NULL REFERENCES projects(id)
) STRICT;
CREATE TABLE IF NOT EXISTS tasks (
    project TEXT NOT NULL REFERENCES projects(id),
    key TEXT NOT NULL, role TEXT NOT NULL, instruction TEXT NOT NULL,
    session TEXT NOT NULL UNIQUE REFERENCES sessions(id),
    queued INTEGER NOT NULL DEFAULT 1 CHECK(queued IN (0,1)),
    approved INTEGER NOT NULL DEFAULT 0 CHECK(approved IN (0,1)),
    current_run TEXT REFERENCES runs(id),
    PRIMARY KEY(project,key)
) STRICT;
CREATE TABLE IF NOT EXISTS task_dependencies (
    project TEXT NOT NULL, task TEXT NOT NULL, prerequisite TEXT NOT NULL,
    PRIMARY KEY(project,task,prerequisite),
    FOREIGN KEY(project,task) REFERENCES tasks(project,key),
    FOREIGN KEY(project,prerequisite) REFERENCES tasks(project,key)
) STRICT;
CREATE TABLE IF NOT EXISTS task_reviews (
    run TEXT PRIMARY KEY REFERENCES runs(id),
    decision TEXT NOT NULL CHECK(decision IN ('approve','revise','retry')),
    note TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS runs_by_session ON runs(session);
CREATE TABLE IF NOT EXISTS plan_drafts (
    run TEXT PRIMARY KEY REFERENCES runs(id),
    session TEXT NOT NULL UNIQUE REFERENCES sessions(id),
    title TEXT NOT NULL, objective TEXT NOT NULL,
    project TEXT UNIQUE REFERENCES projects(id)
) STRICT;
