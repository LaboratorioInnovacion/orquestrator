CREATE TABLE chat_settings (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  codex_model TEXT NOT NULL
) STRICT;
