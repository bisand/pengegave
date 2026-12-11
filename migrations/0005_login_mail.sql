-- One row per login code mailed, keyed by the address's HMAC: caps codes per address.
-- Rows older than an hour are purged.
CREATE TABLE login_mail (
    email_hash TEXT NOT NULL,
    sent_at BIGINT NOT NULL
);
CREATE INDEX login_mail_hash ON login_mail(email_hash, sent_at);
