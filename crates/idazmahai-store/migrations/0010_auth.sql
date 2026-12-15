-- 0010: account & authentication (design/02-db-schema.md §4.10). Secrets are stored only encrypted
-- or as Argon2id hashes; none of these columns reach the change log (the record redacts them).

CREATE TABLE auth_config (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  singleton INTEGER NOT NULL DEFAULT 1 CHECK (singleton = 1),
  username TEXT NOT NULL CHECK (length(trim(username)) > 0),
  password_hash TEXT NOT NULL CHECK (password_hash LIKE '$argon2id$%'),
  kek_salt BLOB NOT NULL CHECK (length(kek_salt) = 16),
  data_key_ciphertext BLOB NOT NULL,
  data_key_nonce BLOB NOT NULL CHECK (length(data_key_nonce) = 24),
  data_key_version INTEGER NOT NULL,
  totp_secret_ciphertext BLOB,
  totp_secret_nonce BLOB CHECK (totp_secret_nonce IS NULL OR length(totp_secret_nonce) = 24),
  totp_key_version INTEGER,
  totp_digits INTEGER, totp_period_secs INTEGER, totp_enabled_at INTEGER, totp_last_used_step INTEGER,
  failed_attempts INTEGER NOT NULL DEFAULT 0 CHECK (failed_attempts >= 0),
  locked_until INTEGER,
  password_changed_at INTEGER NOT NULL,
  auto_lock_after TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT AU1 CHECK (archived_at IS NULL AND trashed_at IS NULL),
  CONSTRAINT AU5 CHECK (
    (totp_secret_ciphertext IS NULL) = (totp_enabled_at IS NULL) AND
    (totp_secret_ciphertext IS NULL) = (totp_secret_nonce IS NULL) AND
    (totp_secret_ciphertext IS NULL) = (totp_digits IS NULL) AND
    (totp_secret_ciphertext IS NULL) = (totp_period_secs IS NULL) AND
    (totp_secret_ciphertext IS NULL) = (totp_key_version IS NULL))
) STRICT;
CREATE UNIQUE INDEX AU1 ON auth_config (singleton);
CREATE TRIGGER auth_config_au1 BEFORE DELETE ON auth_config
  BEGIN SELECT RAISE(ABORT, 'AU1: the account cannot be purged'); END;

CREATE TABLE recovery_codes (
  auth_id BLOB NOT NULL REFERENCES auth_config(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  hash TEXT NOT NULL CHECK (hash LIKE '$argon2id$%'),
  used_at INTEGER,
  PRIMARY KEY (auth_id, position)
) STRICT;
