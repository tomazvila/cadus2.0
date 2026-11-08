-- The learner's time zone (D-TZ1). The browser reports the IANA name, and the
-- server stores it here. NULL means the learner has not reported a zone yet,
-- and the day boundary then falls back to the configured zone, else UTC.
-- The existing row policy of `user_settings` covers the new column.
ALTER TABLE user_settings ADD COLUMN timezone text
    CHECK (timezone IS NULL OR (octet_length(timezone) BETWEEN 1 AND 64));
