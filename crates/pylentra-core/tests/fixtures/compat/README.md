# Files written by every released version

`compat_files.rs` opens them with the current code. One folder per tag, holding what that
release's own types and stores write: `connections.toml`, `settings.toml`, `known_hosts`,
`snippets.toml` (from 0.3.0) and `export.toml` (from 0.6.0). All 17 tags build; no file is
written by hand. `future/` is hand-written: a version that does not exist yet.

Never edit a tag folder to make a test pass: a failure there is data a user would lose.

## Regenerating, or adding a release

    crates/pylentra-core/tests/fixtures/compat/generate.sh v0.11.0

then raise the folder counts in `compat_files.rs`. Needs network access for crates.io the
first time; each tag takes about 90 seconds and 400 MB in a temporary folder
(`COMPAT_WORK` chooses where). The output does not depend on the date or on chance.
The host key in `known_hosts` is a public key whose private half was never stored.

## What older versions cannot express

`generate.rs` gives every version the same input; a version ignores the fields it does not
have, and what it refuses is left out.

| Versions | Missing |
|---|---|
| 0.1.x | the `Auto` connection, `Dynamic` forwards, colors, icons, notes, snippets, export, all settings but theme, font and language |
| 0.2.x | `Dynamic` forwards, notes, snippets, export, the SFTP settings |
| 0.3.x | `Dynamic` forwards, export, the SFTP settings |
| 0.4.x, 0.5.x | export, the SFTP settings |
| 0.6.0 to 0.7.x | the SFTP settings |
