-- The file of a call's refined transcript (transcript-export design.md,
-- decision 1).
--
-- A new table, empty for the calls already finished: only a call that
-- becomes `finished` while the autosave is on gets a `waiting` row, in the
-- same transaction. The row goes with its call; the file stays on the disk.

-- `state`: `waiting` (the second pass or the write is ahead), `saved` (with
-- `path` and `saved_at`) or `failed` (with `error`: what the manager reads).
-- `auto`: 1 for the autosave, 0 for a file the manager saved from the page.
CREATE TABLE transcript_exports (
  call_id    TEXT PRIMARY KEY NOT NULL REFERENCES calls (id) ON DELETE CASCADE,
  state      TEXT NOT NULL CHECK (state IN ('waiting', 'saved', 'failed')),
  auto       INTEGER NOT NULL CHECK (auto IN (0, 1)),
  path       TEXT,
  saved_at   INTEGER,
  error      TEXT,
  updated_at INTEGER NOT NULL,
  CHECK ((state = 'saved') = (path IS NOT NULL)),
  CHECK ((path IS NULL) = (saved_at IS NULL)),
  CHECK ((state = 'failed') = (error IS NOT NULL)),
  CHECK (auto = 1 OR state = 'saved')
) STRICT;
