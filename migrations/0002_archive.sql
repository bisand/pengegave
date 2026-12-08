-- The archive is per giver: the organizer and each spleis giver file a sent gift away
-- on their own. Sent gifts are kept until every giver has deleted their share.
ALTER TABLE contribution ADD COLUMN archived_at BIGINT;

-- Days after a gift is sent before it moves to the archive by itself; NULL = never.
ALTER TABLE account ADD COLUMN archive_after_days INT DEFAULT 30;
