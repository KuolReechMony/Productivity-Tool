# idazmahai-vault

Login, two-factor authentication, password recovery and secret encryption for Idazmahai
(core spec §11.2 and §13.1, rules **AU1–AU8**). Depends only on [`idazmahai-core`](../idazmahai-core/README.md)
and does no database or file I/O.

## Key hierarchy

```text
password ──Argon2id(kek_salt; cost from the stored PHC hash)──► KEK
KEK ──XChaCha20-Poly1305──► data key (random 256-bit, stored wrapped in AuthConfig)
data key ──XChaCha20-Poly1305──► TOTP secret (and, later, integration credentials)

each recovery code ─┐
24-word recovery key ┴─Argon2id──► key that wraps its own copy of the data key (KeyEscrow)
```

Changing the password re-wraps only the data key; nothing else is re-encrypted. Because
the recovery secrets escrow the data key, a forgotten password can be reset without losing
any secret.

## API

All flows are methods on [`Vault`](src/auth.rs) (`Vault::new()` uses the production cost
`KdfParams::RECOMMENDED`: 64 MiB, t = 3, p = 1). They take the account record
`&mut idazmahai_core::auth::AuthConfig`, change it in memory, and return the result.

| Method | Rules | Returns |
|---|---|---|
| `setup(clock, username, password)` | AU1, AU8 | the new `AuthConfig`, the `DataKey`, the 24-word recovery key (show once) |
| `unlock(auth, clock, password, code)` | AU2, AU3, AU6 | the `DataKey` |
| `change_password(auth, clock, old, new, code)` | AU4 | — |
| `reset_password_with_recovery_code(auth, clock, code, new)` | AU6, AU7 | the `DataKey` |
| `reset_password_with_recovery_key(auth, clock, words, new)` | AU7 | the `DataKey` |
| `regenerate_recovery_key(auth, clock, password, code)` | AU8 | new 24 words |
| `begin_totp_enrollment(auth, key)` | AU5 | `TotpEnrollment` (otpauth URI + base32 to show) |
| `confirm_totp(auth, clock, key, enrollment, code)` | AU5 | 10 recovery codes (show once) |
| `disable_totp(auth, clock, password, code)` | AU5 | — |
| `regenerate_recovery_codes(auth, clock, key, code)` | AU8 | 10 new recovery codes |

Argument types: passwords and recovery keys are `&SecretString`, codes are `&str` (`Option<&str>` where 2FA may be off). See `cargo doc -p idazmahai-vault --open`.
Lower-level helpers: `encrypt(&DataKey, plaintext)` / `decrypt(&DataKey, &EncryptedSecret)`.

### Caller obligations

- **Save `AuthConfig` after every call, including failed ones.** A wrong password increments
  the failure counter and may set `locked_until` (**AU3**); a TOTP or recovery code is marked
  used (**AU2**, **AU6**). Not saving those changes would let an attacker retry freely or reuse a code.
  Save it with `WriteTx::save_auth` in `idazmahai-store`.
- Keep the `DataKey` only while the app is unlocked; dropping it zeroizes it.
- Show recovery codes and the recovery key exactly once; only their hashes and escrows are stored.

## Properties

- TOTP: RFC 6238, SHA-1, 6 digits, 30 s step, ±1 step accepted, and a step can't be reused.
- Recovery codes: 10 per enrolment, `xxxxx-xxxxx` from a base32 alphabet (50 bits), single use,
  stored as Argon2id hashes.
- Recovery key: 24 BIP-39 words (256 bits of entropy); case and spacing are ignored.
- Lockout: after 5 consecutive failures, 30 s, doubling per further failure up to 15 min.
- One error message (`AU2: wrong password or code`) for every wrong credential.
- Secrets live in `secrecy`/`zeroize` types; `DataKey`, `TotpEnrollment` and `EncryptedSecret`
  print as `<redacted>`. The crate never logs.

## Tests

`tests/auth.rs` (flows) and unit tests in `src/lib.rs` (encryption round trip, tamper
detection, nonce uniqueness, Argon2 parameters). Tests use `Vault::with_params(KdfParams::INSECURE_FOR_TESTS)`
so they run fast; never use that outside tests.

```sh
cargo test -p idazmahai-vault
```
