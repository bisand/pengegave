-- Admins sign in on the admin listener (src/admin.rs). Only an account with an address can be one.
ALTER TABLE account ADD COLUMN is_admin BOOLEAN NOT NULL DEFAULT false
  CHECK (NOT is_admin OR email_hash IS NOT NULL);

-- An admin's browser: first waiting for its code (code_hash set), then signed in (code_hash NULL).
CREATE TABLE admin_session (
  secret_hash TEXT PRIMARY KEY,
  account_id  TEXT NOT NULL REFERENCES account(id) ON DELETE CASCADE,
  code_hash   TEXT,
  attempts    INT NOT NULL DEFAULT 0,
  seen_at     BIGINT NOT NULL,
  expires_at  BIGINT NOT NULL
);

-- What admins did. Ids only, no foreign keys: the log outlives what it is about.
CREATE TABLE admin_log (
  id       TEXT PRIMARY KEY,
  at       BIGINT NOT NULL,
  admin_id TEXT NOT NULL,
  tailnet  TEXT NOT NULL,
  action   TEXT NOT NULL,
  target   TEXT NOT NULL,
  ok       BOOLEAN NOT NULL DEFAULT false
);
