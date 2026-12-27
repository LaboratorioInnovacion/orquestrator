CREATE TABLE IF NOT EXISTS ssh_servers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),
    username TEXT NOT NULL,
    host_key TEXT NOT NULL,
    jump TEXT REFERENCES ssh_servers(id) ON DELETE RESTRICT CHECK(jump IS NULL OR jump<>id),
    last_test TEXT,
    tested_at TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS ssh_servers_by_jump ON ssh_servers(jump);
CREATE TABLE IF NOT EXISTS ssh_patch_reports (
    server_id TEXT PRIMARY KEY REFERENCES ssh_servers(id) ON DELETE CASCADE,
    checked_at TEXT NOT NULL,
    demo INTEGER NOT NULL CHECK(demo IN (0,1)),
    inventory TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS chat_server_bindings (
    session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    server_id TEXT NOT NULL REFERENCES ssh_servers(id) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS chat_server_bindings_by_server ON chat_server_bindings(server_id);
CREATE TABLE IF NOT EXISTS chat_patch_reports (
    run TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    snapshot TEXT NOT NULL
) STRICT;
