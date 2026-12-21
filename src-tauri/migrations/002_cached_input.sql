BEGIN;
ALTER TABLE requests ADD COLUMN cached_input INTEGER;
PRAGMA user_version = 2;
COMMIT;
