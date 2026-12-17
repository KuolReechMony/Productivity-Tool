-- The account and authentication. Secrets are stored only encrypted or as Argon2id hashes;
-- none of these columns reach the change log (the record redacts them). The recovery key and
-- every recovery code hold their own copy of the data key (AU7, AU8).

CREATE TABLE auth_config (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  singleton  INTEGER NOT NULL DEFAULT 1 CHECK (singleton = 1),
  username   TEXT NOT NULL CHECK (length(trim(username)) > 0),
  password_hash TEXT NOT NULL CHECK (password_hash LIKE '$argon2id$%'),
  kek_salt      BLOB NOT NULL CHECK (length(kek_salt) = 16),
  data_key_ciphertext BLOB NOT NULL,
  data_key_nonce      BLOB NOT NULL CHECK (length(data_key_nonce) = 24),
  data_key_version    INTEGER NOT NULL,
  totp_secret_ciphertext BLOB,
  totp_secret_nonce      BLOB CHECK (totp_secret_nonce IS NULL OR length(totp_secret_nonce) = 24),
  totp_key_version       INTEGER,
  totp_digits            INTEGER, totp_period_secs INTEGER, totp_enabled_at INTEGER, totp_last_used_step INTEGER,
  failed_attempts        INTEGER NOT NULL DEFAULT 0 CHECK (failed_attempts >= 0),
  locked_until           INTEGER,
  password_changed_at    INTEGER NOT NULL,
  auto_lock_after        TEXT,
  recovery_key_hash      TEXT CHECK (recovery_key_hash IS NULL OR recovery_key_hash LIKE '$argon2id$%'),
  recovery_key_salt      BLOB CHECK (recovery_key_salt IS NULL OR length(recovery_key_salt) = 16),
  recovery_key_ciphertext BLOB,
  recovery_key_nonce      BLOB CHECK (recovery_key_nonce IS NULL OR length(recovery_key_nonce) = 24),
  recovery_key_version    INTEGER,
  recovery_key_created_at INTEGER,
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
  hash     TEXT NOT NULL CHECK (hash LIKE '$argon2id$%'),
  used_at  INTEGER,
  salt     BLOB CHECK (salt IS NULL OR length(salt) = 16),
  key_ciphertext BLOB,
  key_nonce      BLOB CHECK (key_nonce IS NULL OR length(key_nonce) = 24),
  key_version    INTEGER,
  PRIMARY KEY (auth_id, position)
) STRICT;

-- AU8: the account always has a recovery key.
CREATE TRIGGER auth_config_au8_insert BEFORE INSERT ON auth_config
  WHEN NEW.recovery_key_hash IS NULL OR NEW.recovery_key_salt IS NULL OR NEW.recovery_key_ciphertext IS NULL
    OR NEW.recovery_key_nonce IS NULL OR NEW.recovery_key_version IS NULL OR NEW.recovery_key_created_at IS NULL
  BEGIN SELECT RAISE(ABORT, 'AU8: the account needs a recovery key'); END;
CREATE TRIGGER auth_config_au8_update BEFORE UPDATE ON auth_config
  WHEN NEW.recovery_key_hash IS NULL OR NEW.recovery_key_salt IS NULL OR NEW.recovery_key_ciphertext IS NULL
    OR NEW.recovery_key_nonce IS NULL OR NEW.recovery_key_version IS NULL OR NEW.recovery_key_created_at IS NULL
  BEGIN SELECT RAISE(ABORT, 'AU8: the account needs a recovery key'); END;

-- AU7: a recovery code escrows the data key.
CREATE TRIGGER recovery_codes_au7_insert BEFORE INSERT ON recovery_codes
  WHEN NEW.salt IS NULL OR NEW.key_ciphertext IS NULL OR NEW.key_nonce IS NULL OR NEW.key_version IS NULL
  BEGIN SELECT RAISE(ABORT, 'AU7: a recovery code must escrow the data key'); END;
