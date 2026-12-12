-- 0013: password recovery (AU7, AU8). The recovery key and every recovery code hold their own
-- copy of the data key, wrapped under a key derived from that recovery secret.

ALTER TABLE auth_config ADD COLUMN recovery_key_hash TEXT CHECK (recovery_key_hash IS NULL OR recovery_key_hash LIKE '$argon2id$%');
ALTER TABLE auth_config ADD COLUMN recovery_key_salt BLOB CHECK (recovery_key_salt IS NULL OR length(recovery_key_salt) = 16);
ALTER TABLE auth_config ADD COLUMN recovery_key_ciphertext BLOB;
ALTER TABLE auth_config ADD COLUMN recovery_key_nonce BLOB CHECK (recovery_key_nonce IS NULL OR length(recovery_key_nonce) = 24);
ALTER TABLE auth_config ADD COLUMN recovery_key_version INTEGER;
ALTER TABLE auth_config ADD COLUMN recovery_key_created_at INTEGER;
-- ALTER TABLE can't add NOT NULL without a default, so AU8 is enforced by triggers.
CREATE TRIGGER auth_config_au8_insert BEFORE INSERT ON auth_config
  WHEN NEW.recovery_key_hash IS NULL OR NEW.recovery_key_salt IS NULL OR NEW.recovery_key_ciphertext IS NULL
    OR NEW.recovery_key_nonce IS NULL OR NEW.recovery_key_version IS NULL OR NEW.recovery_key_created_at IS NULL
  BEGIN SELECT RAISE(ABORT, 'AU8: the account needs a recovery key'); END;
CREATE TRIGGER auth_config_au8_update BEFORE UPDATE ON auth_config
  WHEN NEW.recovery_key_hash IS NULL OR NEW.recovery_key_salt IS NULL OR NEW.recovery_key_ciphertext IS NULL
    OR NEW.recovery_key_nonce IS NULL OR NEW.recovery_key_version IS NULL OR NEW.recovery_key_created_at IS NULL
  BEGIN SELECT RAISE(ABORT, 'AU8: the account needs a recovery key'); END;

ALTER TABLE recovery_codes ADD COLUMN salt BLOB CHECK (salt IS NULL OR length(salt) = 16);
ALTER TABLE recovery_codes ADD COLUMN key_ciphertext BLOB;
ALTER TABLE recovery_codes ADD COLUMN key_nonce BLOB CHECK (key_nonce IS NULL OR length(key_nonce) = 24);
ALTER TABLE recovery_codes ADD COLUMN key_version INTEGER;
CREATE TRIGGER recovery_codes_au7_insert BEFORE INSERT ON recovery_codes
  WHEN NEW.salt IS NULL OR NEW.key_ciphertext IS NULL OR NEW.key_nonce IS NULL OR NEW.key_version IS NULL
  BEGIN SELECT RAISE(ABORT, 'AU7: a recovery code must escrow the data key'); END;
