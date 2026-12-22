CREATE TABLE IF NOT EXISTS memory_observations (
    id TEXT NOT NULL UNIQUE,
    project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('decision','fact','bug','preference','handoff')),
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    tags TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE TABLE IF NOT EXISTS session_summaries (
    session TEXT PRIMARY KEY REFERENCES sessions(id),
    observation TEXT NOT NULL UNIQUE REFERENCES memory_observations(id) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS memory_by_project ON memory_observations(project,updated_at DESC);
CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(
    title, content, tags, content='memory_observations', content_rowid='rowid',
    tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS memory_fts_insert AFTER INSERT ON memory_observations BEGIN
    INSERT INTO memory_fts(rowid,title,content,tags) VALUES(new.rowid,new.title,new.content,new.tags);
END;
CREATE TRIGGER IF NOT EXISTS memory_fts_delete AFTER DELETE ON memory_observations BEGIN
    INSERT INTO memory_fts(memory_fts,rowid,title,content,tags) VALUES('delete',old.rowid,old.title,old.content,old.tags);
END;
CREATE TRIGGER IF NOT EXISTS memory_fts_update AFTER UPDATE OF title,content,tags ON memory_observations BEGIN
    INSERT INTO memory_fts(memory_fts,rowid,title,content,tags) VALUES('delete',old.rowid,old.title,old.content,old.tags);
    INSERT INTO memory_fts(rowid,title,content,tags) VALUES(new.rowid,new.title,new.content,new.tags);
END;
CREATE TABLE IF NOT EXISTS profile_snapshots (
    run TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    version TEXT NOT NULL,
    hash TEXT NOT NULL,
    policy_json TEXT NOT NULL,
    memory_ids_json TEXT NOT NULL
) STRICT;

