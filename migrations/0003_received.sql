-- The account whose device opened the gift: "the ones you open are yours". Givers never
-- see it; it only lists the gift under Mottatt for the recipient.
ALTER TABLE gift ADD COLUMN recipient_account_id TEXT REFERENCES account(id) ON DELETE SET NULL;
CREATE INDEX gift_recipient ON gift(recipient_account_id);
