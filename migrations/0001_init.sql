-- Times are unix seconds (BIGINT). Ids are UUIDv7 text, tokens base62.

-- Who owns gifts. Every device starts with an anonymous account of its own; logging
-- in with an email code joins the device to that email's account. Only a keyed hash
-- of the address is kept (email_hash): it finds the account, it can't be mailed.
CREATE TABLE account (
  id         TEXT PRIMARY KEY,
  email_hash TEXT UNIQUE,
  created_at BIGINT NOT NULL
);

CREATE TABLE device (
  id            TEXT PRIMARY KEY,
  account_id    TEXT NOT NULL REFERENCES account(id),
  secret_hash   TEXT NOT NULL,
  push_endpoint TEXT,
  push_p256dh   TEXT,
  push_auth     TEXT,
  created_at    BIGINT NOT NULL
);

CREATE INDEX device_account ON device(account_id);

-- One pending email login per device.
CREATE TABLE login_code (
  device_id  TEXT PRIMARY KEY REFERENCES device(id) ON DELETE CASCADE,
  email_hash TEXT NOT NULL,
  code_hash  TEXT NOT NULL,
  attempts   INT NOT NULL DEFAULT 0,
  created_at BIGINT NOT NULL,
  expires_at BIGINT NOT NULL
);

CREATE INDEX login_code_email ON login_code(email_hash, created_at);

-- A gift has one organizer (account_id) and one or more givers (contribution).
-- A spleis is a gift with a join_token: others join with it until join_deadline.
CREATE TABLE gift (
  id              TEXT PRIMARY KEY,
  token           TEXT NOT NULL UNIQUE,
  account_id      TEXT NOT NULL REFERENCES account(id),
  recipient_label TEXT NOT NULL,
  message         TEXT,
  theme           TEXT NOT NULL,
  wrapping        TEXT NOT NULL,
  unlock_at       BIGINT,
  status          TEXT NOT NULL CHECK (status IN ('created', 'opened', 'sent', 'cancelled')),
  opened_at       BIGINT,
  sent_at         BIGINT,
  created_at      BIGINT NOT NULL,
  purge_after     BIGINT NOT NULL,
  join_token      TEXT UNIQUE,
  min_nok         BIGINT,
  max_nok         BIGINT,
  join_deadline   BIGINT
);

CREATE INDEX gift_account ON gift(account_id);
CREATE INDEX gift_purge ON gift(purge_after);

-- Each giver's amount is private to that giver until the gift is opened;
-- after that everyone in the spleis sees the total, never each other's share.
CREATE TABLE contribution (
  gift_id    TEXT NOT NULL REFERENCES gift(id) ON DELETE CASCADE,
  account_id TEXT NOT NULL REFERENCES account(id),
  from_label TEXT NOT NULL,
  amount_nok BIGINT NOT NULL CHECK (amount_nok > 0),
  sent_at    BIGINT,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (gift_id, account_id)
);

CREATE INDEX contribution_account ON contribution(account_id);
