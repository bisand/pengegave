-- Times are unix seconds (BIGINT). Ids are UUIDv7 text, tokens base62.

CREATE TABLE device (
  id            TEXT PRIMARY KEY,
  secret_hash   TEXT NOT NULL,
  push_endpoint TEXT,
  push_p256dh   TEXT,
  push_auth     TEXT,
  created_at    BIGINT NOT NULL
);

-- A gift has one organizer (device_id) and one or more givers (contribution).
-- A spleis is a gift with a join_token: others join with it until join_deadline.
CREATE TABLE gift (
  id              TEXT PRIMARY KEY,
  token           TEXT NOT NULL UNIQUE,
  device_id       TEXT NOT NULL REFERENCES device(id),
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

CREATE INDEX gift_device ON gift(device_id);
CREATE INDEX gift_purge ON gift(purge_after);

-- Each giver's amount is private to that giver until the gift is opened;
-- after that everyone in the spleis sees the total, never each other's share.
CREATE TABLE contribution (
  gift_id    TEXT NOT NULL REFERENCES gift(id) ON DELETE CASCADE,
  device_id  TEXT NOT NULL REFERENCES device(id),
  from_label TEXT NOT NULL,
  amount_nok BIGINT NOT NULL CHECK (amount_nok > 0),
  sent_at    BIGINT,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (gift_id, device_id)
);

CREATE INDEX contribution_device ON contribution(device_id);
