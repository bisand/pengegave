-- The Android app's FCM registration token. Like apns_token, it follows the phone.
ALTER TABLE device ADD COLUMN fcm_token TEXT;
CREATE INDEX device_fcm ON device(fcm_token);
