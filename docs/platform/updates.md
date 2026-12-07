# Updates

Dirigent can update its own server binary (feature PLAT-11 in [FEATURES.md](../FEATURES.md)). An update is checked,
verified and installed in steps, and a failed update rolls back to the previous binary.

## Checking for updates

Open Settings, then System. "Check for updates" asks the configured update address for the release manifest. The
request must use HTTPS and does not follow redirects to another host. The check gives up after 10 seconds.

## What is verified

Every update has to pass these checks, in this order, before anything on disk changes:

1. **Signature.** The manifest must be signed with the release key compiled into the binary. A manifest with a bad
   signature is refused.
2. **Digest and size.** The downloaded artifact must match the SHA-256 digest and the exact size in the signed manifest.
   A truncated or altered download is refused.
3. **Version.** The new version must be newer than the running one. A downgrade is refused unless it is allowed
   explicitly.

Manifests are limited to 64 KB and artifacts to 512 MB.

## Installing

The new binary is written to a staging file next to the running binary. The installation is an atomic rename, so the
server is either the old binary or the new one, never a half-written file. The previous binary is kept.

After the rename, Dirigent runs a self-check on the new binary. If the self-check fails, the previous binary is restored
automatically and the update is reported as rolled back.

## Rollback

You do not need to do anything for a failed update: the rollback is automatic. To return to the previous version by
hand, stop the server and put the kept previous binary back in place of the current one. The previous binary is named
after the current binary with a suffix; the interface shows its path.

Windows can lock the running binary, so an update there can fail before the rename. In that case the old version keeps
running and nothing is changed.

## Notes

- Only the `stable` channel exists for now.
- Agent versions are pinned separately, in the catalog. Pinning an agent stops its install and update from moving to
  another version.
