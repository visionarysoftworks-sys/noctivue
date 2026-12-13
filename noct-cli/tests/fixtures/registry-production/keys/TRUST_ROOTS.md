# Trust roots and key ceremony

## Production roles (active as of snapshot 2)

| Role | Key id | Public key | Fingerprint |
| --- | --- | --- | --- |
| Registry root (catalog/snapshot signer) | `noctivue-production-root-2026` | `7a359fb8fd0ed7b6e25ff41f2476949ff4e4b5bcd0baa6504b2542557c928c39` | `sha256:579443a1249d066377f7d66656bcde067acdf053dd4d15cf286df81fbc7f26fe` |
| Publisher (package signer) | `noctivue-publisher-2026` | `225c5af8f5da0135d74241d37a6e9231e7b7ee937091d0a5530ff880c72c7ffe` | `sha256:314f4f61da196b4aa288373ddbefe04a58a63b9d67f500ad5aa1d2130f2f55fe` |

Both keys were generated on 2026-12-13 as raw 32-byte Ed25519 seeds. The private
seeds are stored **outside both git repositories** at
`%APPDATA%\noctivue\registry-keys\` with an ACL granting only the current user.
Neither private seed is committed here. The registry root signs catalog
snapshots; the publisher key signs package archives; the roles are deliberately
separate.

Clients must pin the registry root fingerprint out-of-band (in SDK/CLI config),
not from a key file served by this index. The publisher key binding is
authenticated by the signed catalog record for each package version.

## Bootstrap history

- Snapshot 1 (`index/v1/history/snapshot-1/`) was signed by the reproducible
  staging key `noctivue-staging-root-2026` and installed before the production
  root existed. It is retained for audit only and is **not** a production trust
  root.
- Snapshot 2 is the active catalog, signed by
  `noctivue-production-root-2026`. All new snapshots use the production root.
