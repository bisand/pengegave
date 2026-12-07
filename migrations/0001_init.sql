CREATE TABLE device (
  id            TEXT PRIMARY KEY,
  secret_hash   TEXT NOT NULL,
  push_endpoint TEXT,
  push_p256dh   TEXT,
  push_auth     TEXT,
  created_at    INTEGER NOT NULL
);

CREATE TABLE gift (
  id              TEXT PRIMARY KEY,
  token           TEXT NOT NULL UNIQUE,
  device_id       TEXT NOT NULL REFERENCES device(id),
  recipient_label TEXT NOT NULL,
  amount_nok      INTEGER NOT NULL CHECK (amount_nok > 0),
  message         TEXT,
  theme           TEXT NOT NULL,
  unlock_at       INTEGER,
  status          TEXT NOT NULL CHECK (status IN ('created', 'opened', 'sent', 'cancelled')),
  opened_at       INTEGER,
  sent_at         INTEGER,
  created_at      INTEGER NOT NULL,
  purge_after     INTEGER NOT NULL
);

CREATE INDEX gift_device ON gift(device_id);
CREATE INDEX gift_purge ON gift(purge_after);
