-- The iOS app's APNs device token (hex). Web Push keeps its own columns.
ALTER TABLE device ADD COLUMN apns_token TEXT;
CREATE INDEX device_apns ON device(apns_token);
