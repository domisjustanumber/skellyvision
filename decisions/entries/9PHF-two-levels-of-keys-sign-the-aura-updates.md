# 9PHF — Two levels of keys sign the updates of the Aura

**Status:** accepted, 2026-12-31 (user). It is not absorbed: no normative document covers the image of the
Aura.

## Decision

1. A root key signs the certificate of a signing key. The signing key signs the bundles. The keyring of the
   image holds only the certificate of the root.
2. The private key of the root is only in the password manager of the user. It is not on GitHub.
3. The secrets `AURA_RAUC_KEY`, `AURA_RAUC_CERT` and `AURA_RAUC_ROOT` hold the signing key, its certificate and
   the certificate of the root. This rule replaces decision 6 of
   [ADR-S83C](S83C-luckfox-aura-emmc-image-with-ab-slots.md). The other decisions of that entry stay. No
   private key goes into the repository.
4. `tools/make_signing_keys.py` makes the keys. The user runs it for a release. The image build uses it for
   development keys. A key folder with no `root.pem` also works: its `cert.pem` is then the root.
5. The build stops when the root did not sign the signing certificate. The CI job stops when only some of the
   secrets are there, and when a tag has no secrets.
6. The keys are EC keys on the curve P-384. The root is valid for 30 years and a signing certificate for 10
   years.

## Reason

- A device keeps the root of its image until an update. With one key for both, a new signing key needs a
  change on each device, and that change needs the old key.
- The root is necessary only to make a signing key. So it does not have to be on a computer or on GitHub.
- The dates are long, because a date does not stop a stolen key. RAUC checks the certificate at the signing
  time of the bundle, and the signer writes that time.
- A private EC key has 6 lines, which are easy to keep in a password manager.
- A release with development keys gives devices that can never take an update.

## Consequences

- Before the first release, the user makes the keys. A device with a development image needs a bundle that
  the old key signed again, or a new image over USB.
- A device accepts a stolen signing key until its image has a certificate revocation list. The tool does not
  make that list. An update with a new signing key can bring it.

## Evidence

RAUC 1.15.2 of the image build, 2026-12-31, one run with throwaway keys and `use-bundle-signing-time=true`. The
script is [`9PHF-key-levels.sh`](../scripts/9PHF-key-levels.sh).

| The key of the bundle | The keyring | RAUC |
|---|---|---|
| Signing key 1, and signing key 2 of the same root | root | accepts |
| Signing key of another root | root | refuses |
| A key with a certificate that signing key 1 signed | root | refuses |
| Signing key 1, revoked | root and revocation list | refuses |
| Signing key 2, bundle made after the list | root and revocation list | accepts |
| Signing key 1, signed again with an old key | old key | accepts |

RAUC also refuses each bundle that is older than the revocation list.

A LuckFox Aura, 2026-12-31, one run, with development keys. The Aura had the old single key. It took a bundle
with a new root in its image, which the old key signed again. The trial of the update passed. After that:

- The Aura refused a bundle that only the old key signed ("self-signed certificate").
- It took a bundle that a second signing key of the new root signed. This was the first bundle with that key,
  and nothing changed on the Aura before it. The trial passed, and three cameras streamed for 15 s with no
  lost image.

## Alternatives rejected

- **One self-signed key, as before.** It is simpler, but a stolen or lost key ends the updates.
- **The certificate of the root in the repository.** Then a build with other keys needs a change of a file.

## Open work

See [open-work.md](../open-work.md).
