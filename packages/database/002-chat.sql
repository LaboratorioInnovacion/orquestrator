CREATE TABLE chat_sessions (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  updated_at TEXT NOT NULL DEFAULT (utc_now())
) STRICT;

CREATE INDEX chat_sessions_recent ON chat_sessions(updated_at DESC, id DESC);

CREATE TABLE chat_turns (
  session_id TEXT NOT NULL REFERENCES chat_sessions(id),
  request_id TEXT NOT NULL UNIQUE,
  position INTEGER NOT NULL,
  prompt TEXT NOT NULL,
  answer TEXT,
  model TEXT NOT NULL,
  usage INTEGER CHECK (usage >= 0),
  state TEXT NOT NULL CHECK (state IN ('pending', 'completed', 'failed')),
  error TEXT,
  created_at TEXT NOT NULL DEFAULT (utc_now()),
  PRIMARY KEY (session_id, position)
) STRICT;

CREATE UNIQUE INDEX chat_one_pending ON chat_turns(session_id) WHERE state = 'pending';

CREATE INDEX chat_pending_started ON chat_turns(created_at) WHERE state = 'pending';
