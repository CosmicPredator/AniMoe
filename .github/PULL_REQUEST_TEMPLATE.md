## Summary

<!-- What does this PR change and why? Keep it short and concrete. -->

## Related issues

<!-- Closes #... / Fixes #... / Relates to #... -->

## Changes

<!-- Bullet list of the meaningful changes. Mention screens or crates touched. -->

-

## How tested

<!-- What did you run or check? Screenshots or captures are welcome, especially for UI changes. -->
<!-- Never include credentials, tokens or personal data in captures or logs. -->

-

## Checklist

- [ ] I ran `cargo fmt --all -- --check`.
- [ ] I ran `cargo check --workspace --all-features --all-targets`.
- [ ] I ran `cargo clippy --workspace --all-targets --all-features -- -D warnings`.
- [ ] I checked the change on the relevant screen(s) or, for platform-only changes, documented what could not be verified locally.
- [ ] I updated docs/comments and `CHANGELOG.md` where the change warrants it.
- [ ] I did not commit `crates/app/src/credential.rs` or any secrets.
- [ ] UI changes use design tokens and the existing component patterns (no hardcoded colours/sizes/timings).
