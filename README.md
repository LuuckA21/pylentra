# Pylentra

Pylentra is a desktop SSH connection manager for Linux and Windows. Keep your
servers in a searchable library with groups, open them in terminal tabs, chain
jump hosts, and manage local, remote and dynamic (SOCKS) port forwards, with
secrets stored in the OS keychain and signed automatic updates.

- Quick connect: type `user@host` and go, then save it if you like.
- Import your servers from `~/.ssh/config` with a preview.
- Export the whole library to one TOML file (no passwords) and import it on
  another computer, with a preview.
- Colors and icons for connections and groups; a welcome screen with recent
  connections.
- Split tabs: up to 4 panes per tab, each with its own session
  (Ctrl+Shift+D / Ctrl+Shift+E to split, Alt+arrows to move between panes;
  merge open tabs from a tab's menu).
- SFTP file panel on every session: browse the server, download and upload
  files and folders by dialog or drag-and-drop, with a queue and progress.
- Terminal themes (Dracula, Nord, Solarized), automatic reconnection and
  confirmation before closing live sessions.

Built with Rust, [Tauri 2](https://tauri.app) and Svelte. The UI is available
in English and Italian.

## Install

Download the latest build from the
[Releases page](https://github.com/LuuckA21/pylentra/releases/latest) and
check it against `SHA256SUMS.txt` (`sha256sum -c SHA256SUMS.txt`).

- **Linux, AppImage:** `chmod +x Pylentra_*.AppImage && ./Pylentra_*.AppImage`
- **Linux, Debian/Ubuntu:** `sudo apt install ./Pylentra_*_amd64.deb`
- **Windows:** run the `Pylentra_*-setup.exe` installer (per-user, no admin
  rights needed).

Once installed, Pylentra checks for updates at startup and shows a banner
offering to install and restart. On `.deb` installs, installing the update
asks for your administrator password (it runs `dpkg -i` through `pkexec`,
`zenity` or `kdialog`); you can also install the new `.deb` by hand.

## Saved files

Your connections, snippets and settings are saved in files, and these rules
cover moving between versions:

- A newer version opens the files of older ones without losing anything.
- From 0.11 on, up to and including all 1.x releases, an older version can also
  edit files saved by a newer one. What it does not know is written back
  unchanged, unless you change that very value. A connection whose login type it
  does not know is listed as "Requires a newer version of Pylentra": you can
  move or delete it, but not open, edit or duplicate it. A port forward of an
  unknown type never starts and carries the same label; the rest of the
  connection works.
- One exception: port forwards have no fixed identity in the file. If a single
  save replaces one, or edits one and also adds or removes another, data a newer
  version stored in them can, in rare cases, be lost or move from one to the
  other.
- An export leaves out connections and port forwards of an unknown type and
  says how many. The snippets of a left-out connection, and details this version
  does not know, are not exported either. An import shows such connections as
  not selectable, and leaves such forwards out with a note.
- 0.10 and older open connections and snippets saved by 0.11 or later
  read-only, without changing them, and refuse their exports. If a file holds a
  type they do not know, they show an empty library. They may reset settings
  they do not know; if they cannot read the settings file at all, they reset
  every setting and keep the old file aside.
- A connections or snippets file saved in the format of a future 2.0 opens
  read-only, and may show empty. Its exports are refused.

## Known limitations

- **RSA user keys.** The underlying `rsa` crate has a known timing
  side-channel ([RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071),
  no upstream fix). It is only exploitable by a hostile or compromised server
  that times your signatures during authentication. Prefer ed25519 keys.
- **SHA-1 RSA (`ssh-rsa`) is refused**, for host keys and RSA user keys, as in
  OpenSSH 8.8 and later. A server that only offers it (OpenSSH before 7.2)
  cannot be reached if its host key is RSA, and RSA user keys are refused
  there: use an ed25519 or ECDSA key, or update the server.
- **Key files on network paths** (`\\host\share`, `//host/share`) are never
  checked when saving or previewing an import, but they are read when you
  connect, which on Windows contacts that host. The import preview flags them.
- **Linux without a Secret Service** (GNOME Keyring, KWallet, ...): saved
  credentials cannot be stored, so they are asked at every connection. If you
  start a keyring after Pylentra, restart the app.
- **Windows builds are unsigned.** SmartScreen shows "Windows protected your
  PC": click **More info**, then **Run anyway**.
- **Windows icon cache.** After an update that changes the app icon, a
  taskbar pin or Start menu shortcut can keep showing the old one until
  Windows refreshes its icon cache: restart, or run `ie4uinit.exe -show`.
- **`known_hosts`:** `@cert-authority` lines (host certificates) are not
  supported, and the trust prompt warns about them. Pylentra only reads
  `~/.ssh/known_hosts` and the system-wide `ssh_known_hosts`
  (`/etc/ssh/ssh_known_hosts`, on Windows `%ProgramData%\ssh\ssh_known_hosts`)
  and never writes to them. `@revoked` lines and wildcard or negated host
  patterns in those files are honoured.
  `HostKeyAlias`, `UserKnownHostsFile` and `GlobalKnownHostsFile` in
  `~/.ssh/config` are ignored: keys are looked up under the connection's host
  in those two files and Pylentra's own.
- **Host key type.** Pylentra asks the server first for the key types it
  already knows for that host. If the server only offers a different type (for
  example it replaced its ECDSA key with an ed25519 one), the connection is
  blocked as a changed key: if the change is expected, forget the old key
  (or remove it with `ssh-keygen -R`) and connect again.
- **SFTP.** No rename, delete, new folder or permission editing yet. A
  copied file is never more open than its source: it gets the source's read
  and write permissions at most (0600 when they are unknown), never the
  execute bit, and a replaced file keeps its own permissions. Folders get the
  default permissions. On Windows, a new uploaded file gets the server's
  default permissions, a replaced one keeps its own, and downloaded files get
  the Windows defaults.
  Symbolic links and special files are skipped. If the connection drops during
  an upload, a `<name>.<n>.pylentra-tmp` file can remain on the server (never
  a corrupted destination). Without the server's `posix-rename` extension, a
  close or dropped connection right between removing the old file and
  renaming the new one leaves the complete new file under its temp name. Very
  large folders (tens of thousands of entries) list slowly; a listing stops
  after 30 seconds and shows what it has. Files with very
  long names (over about 240 bytes) are skipped with an error, since the
  temp name would exceed the system's file name limit; names over 1 KiB are
  not listed at all, and a folder whose path exceeds 4 KiB cannot be opened.
  A folder transfer whose paths together exceed 64 MiB stops with a
  safety-limit error. On Windows, server names shaped like 8.3
  short names (`INSTAL~1.EXE`) are not listed or downloaded.
- **Very fast output** (for example `cat` of a huge file) is slowed to the
  speed the terminal can draw it, also while the window is minimized (the
  system then slows the app down). Until it catches up, file transfers and port
  forwards of that session wait too.
- **macOS is not supported** in v1.

## Build from source

Requirements: Rust 1.90 or newer, Node 22, pnpm 10, and on Linux the Tauri
system packages:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev
```

```sh
pnpm install
pnpm tauri dev     # run in development
pnpm tauri build   # AppImage + .deb on Linux, NSIS installer on Windows
```

`pnpm tauri build` produces signed updater artifacts, so it needs the signing
key (see below). For a local build without it:

```sh
pnpm tauri build --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

Checks: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`, `pnpm --dir ui lint|check|test`.

### Icons

The sources are `src-tauri/icons/source/icon.svg` (full size) and `icon-small.svg`
(hand-tuned for 16 to 32 px). After editing them, from the repo root run, in this order:

```sh
pnpm tauri icon src-tauri/icons/source/icon.svg   # regenerates src-tauri/icons/
python3 scripts/icons-small.py                    # small-size PNG and icon.ico (pip install cairosvg pillow)
```

`tauri icon` also writes Square*Logo.png, StoreLogo.png, android/, ios/ and 64x64.png,
which the app does not use; delete them before committing.

## Releasing

One-time setup of the updater signing key:

1. `pnpm tauri signer generate -w ~/.tauri/pylentra.key`. Keep the private key
   and its password safe; never commit them. Losing the key means installed
   copies can no longer auto-update.
2. Paste the printed public key into `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`.
3. Store the key file content as `TAURI_SIGNING_PRIVATE_KEY` and its password
   as `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Best as secrets of an environment
   named `release` (Settings → Environments → New environment `release` →
   Deployment branches: _Selected branches_, add `main` → add the two
   secrets), so workflows on other branches cannot read them; then delete
   any repository-level copies. Plain repository secrets also work.

Without Node: the key is a plain [minisign](https://github.com/jedisct1/minisign)
key pair, base64-encoded. Run `minisign -G -p pylentra.pub -s pylentra.key`,
then use the base64 of `pylentra.pub` as `pubkey` and the base64 of
`pylentra.key` as `TAURI_SIGNING_PRIVATE_KEY` (PowerShell:
`[Convert]::ToBase64String([IO.File]::ReadAllBytes("pylentra.key"))`;
Linux: `base64 -w0 pylentra.key`).

The current public key is minisign key ID `590862C6663206ED`.

Per release, open a PR that:

1. bumps `version` in `[workspace.package]` of the root `Cargo.toml` and runs
   `cargo update -w` so `Cargo.lock` follows;
2. adds the `## [X.Y.Z] - YYYY-MM-DD` section to `CHANGELOG.md`: it becomes
   the release notes, and the release stops if it is missing.

Walk through [`docs/release-checklist.md`](docs/release-checklist.md) on that
PR's Preview build bundles. When the PR lands on `main`, the `Release` workflow
sees a version without a tag and:

- checks that the signing key works and matches the public key in the app;
- creates the `vX.Y.Z` tag on that commit and a **draft** release with the
  notes;
- builds and signs Linux (AppImage, `.deb`) and Windows (NSIS) packages;
- verifies every signature, then attaches `latest.json` and `SHA256SUMS.txt`.

Check the draft and publish it. Installed apps only see published releases.
The workflow can also be run by hand on `main` (Actions → Release → Run
workflow) for a version without a tag. If a run fails, use **Re-run failed
jobs**: a fresh run sees the tag the first one created and stops.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
