# Changelog

All notable changes to Pylentra are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [0.11.0] - 2026-12-23

From this version on, saved files stay compatible (issue #33). The format of connections, snippets and exports changes, so going back to 0.10 or older becomes read-only: those versions do not change your connections or snippets, show an empty library if a file holds a type they do not know, refuse exports from this version, and may reset settings they do not know; if they cannot read the settings file at all, they reset every setting and keep the old file aside.

### Added

- A connection whose login type comes from a newer version is listed with "Requires a newer version of Pylentra": it can be moved or deleted, not opened, edited or duplicated.
- A port forward of a type from a newer version is shown with the same label and never starts; the rest of the connection works.
- Exports leave out connections and port forwards of an unknown type and say how many; snippets of a left-out connection, and details this version does not know, are not exported either. Imports show such connections as not selectable and leave such forwards out, with a note.

### Changed

- Saved connections are now format version 4, snippets version 2 and exports version 2, and these stay the same from 0.11 through all of 1.x. Files from older versions still open without losing anything.
- Saving keeps fields, colors, icons, themes and types this version does not know, unless you change that very value. One exception: port forwards have no fixed identity in the file. If a single save replaces one, or edits one and also adds or removes another, data a newer version stored in them can, in rare cases, be lost or move from one to the other.

### Security

- Dependencies updated for new advisories in `curve25519-dalek`, `p521`/`ecdsa`, `serde_json`, `url` and `cookie`. P-521 user keys do not need to be replaced: Pylentra always signed with plain SHA-512, which the `p521` advisory (RUSTSEC-2026-0662) lists as safe.

## [0.10.0] - 2026-11-16

Nothing saved changes format: going back to 0.9.x loses nothing.

### Security

- `@revoked` lines (host patterns included, so `@revoked *` covers every host) in Pylentra's `known_hosts`, `~/.ssh/known_hosts` and the system `ssh_known_hosts` refuse their key on every hop, even if it is also saved in Pylentra or accepted by another line; the error shows the fingerprint and the file that revokes it, and it cannot be bypassed.
- Wildcard and negated host patterns (`*`, `?`, `!`, also as `[pattern]:port`) in `~/.ssh/known_hosts` and the system `ssh_known_hosts` are honoured, so a key that differs from a pattern line is blocked as a changed key, but only when no line records the presented key (as OpenSSH).
- A host key is accepted when any line of any of the three files records it, as in OpenSSH: a key in `~/.ssh/known_hosts` now connects even if Pylentra saved a different key of the same type for that host, which used to be blocked as a changed key.
- The trust prompt warns when a `@cert-authority` line covers the host: host certificates are still not checked, so confirm the fingerprint with your administrator before trusting it.

## [0.9.0] - 2026-11-15

Security release (issue #31). Nothing saved changes format: going back to 0.8.x
loses nothing. Some connections that used to work are now refused on purpose:
servers that only offer SHA-1 `ssh-rsa`, and host names with spaces, separators
or invisible characters (see below).

### Security

- russh updated to 0.65.1 (RUSTSEC-2026-0495, an agent-server bug; Pylentra only uses the agent client, so it was not affected).
- Channels a server opens on its own (session, X11, agent, direct TCP and Unix socket) are refused; only connections for your remote forwards are accepted, so a hostile server can no longer exhaust memory with them.
- Editing a connection's host, port or user forgets its saved password and passphrase, so the saved password never reaches the new server; Pylentra asks for them again on the next connection.
- SHA-1 RSA signatures (`ssh-rsa`) are no longer accepted for host keys or used for RSA user keys, as in OpenSSH 8.8 and later; `rsa-sha2-256` and `rsa-sha2-512` still work. Servers older than OpenSSH 7.2 that only offer `ssh-rsa` now fail with a clear error, for the host key and for RSA user keys.
- A keyboard-interactive login that asks more than 32 questions at once is refused, so a hostile server can no longer stall the app with a huge prompt.
- Terminal output is slowed to the speed the terminal can draw it (at most 4 MB waiting), so a server flooding output can no longer grow the app's memory without bound.
- A known host that presents a key of a type Pylentra has no key for, while keys of other types are known for it, is blocked as a changed key instead of asking to trust a new key, so an attacker can no longer turn a key change into a routine first-connection prompt. Pylentra now asks each server (jump hosts included) for the key types it already knows for that host first, so hosts known only by an ECDSA or RSA key keep connecting.
- The system-wide `ssh_known_hosts` (`/etc/ssh/ssh_known_hosts`, on Windows `%ProgramData%\ssh\ssh_known_hosts`) is read, never written, like `~/.ssh/known_hosts`: a host whose key is listed there connects without a prompt, and a different key is blocked.
- A host with characters other than letters, digits and `. - _ : %` (spaces, control characters, invisible format characters such as zero-width spaces and bidi controls, `,`, `#`, `[`, `;`, `$`, quotes and the like) is refused when a connection is saved, imported or quick-connected, and is never written to Pylentra's `known_hosts`, so a crafted host name can no longer add trust for other hosts, make a host's entry unusable, make a host look like another in a prompt or put a shell command in the copyable `ssh-keygen -R` hint, which is not shown for such hosts saved earlier. IPv6 addresses, international domain names and ordinary host names are not affected.
- Port forwarding is bounded: each forward and each session's remote forwards serve at most 128 connections at once (more are refused), connecting to a destination and opening a tunnel time out after the connect timeout, and a forward request the server never answers fails after that timeout instead of freezing the terminal.
- Port forwards in an imported library never start by themselves: the import preview lists each connection's forwards, and you start them from the panel.
- Saving or importing a connection never checks whether a key at a network path (`\\host\share`, `//host/share`, also with mixed separators) exists, so Windows no longer contacts that host; the import preview flags such keys, which are still read when you connect.
- Importing a very large `~/.ssh/config` no longer takes minutes: with very many wildcard `Host` blocks, very long lines or long `ProxyJump` lists only the first hosts are read, with a note, and a host whose `HostName` would exceed 1 KiB once `%h` is expanded is listed but cannot be imported.
- Connection, snippet and export files are created readable by you only (0600 on Linux and macOS); an existing file gets this mode the next time Pylentra saves it. A symlinked config file is replaced by a regular file when saved.
- A remote forward whose port the server reports as already used by another forward of the session is rejected instead of replacing that forward's route.
- Forwards stored in `connections.toml` that the editor would refuse (a listening address that is not an IP address, port 0) are no longer auto-started; they show as failed in the forwards panel.
- SFTP names longer than 1 KiB are left out of listings and skipped by transfers, a remote folder path longer than 4 KiB is refused, and a folder transfer stops with a safety-limit error once its paths exceed 64 MiB, so a hostile server can no longer exhaust memory with huge names or deep trees.
- On Windows, SFTP names that Windows treats as devices (`COM¹`–`COM³`, `LPT¹`–`LPT³`, `COM0`, `LPT0`, `CONIN$`, `CONOUT$`, also with an extension) and names shaped like 8.3 short names (`INSTAL~1.EXE`), which could stand for a differently named local file, are left out of listings and skipped by downloads.
- An SFTP listing returns what it has, marked incomplete, after 30 seconds, so a server sending names very slowly can no longer block cancelling a transfer in that session.
- SFTP downloads and uploads no longer reset a file's permissions to the default: a new file gets at most the source's read and write permissions (0600 when unknown) and never the execute bit, and an overwritten file keeps its own, so a private file stays private on the other side. On Windows, a new uploaded file gets the server's default permissions, an overwritten one keeps its own, and downloads are unchanged.
- The native folder and file dialogs of SFTP downloads and uploads have a title naming the action and the server (for example "Download from example.com into…").
- A terminal link (OSC 8) asks before opening, showing the address it really goes to rather than its text, and opens only `http` and `https` addresses, in your browser. Before, the confirmation did not wait for your answer and the link could open inside the app.

## [0.8.0] - 2026-11-10

Nothing saved changes format: going back to 0.7.x loses nothing. Settings gain
two fields (whether hidden files are shown and the width of the file panel),
which older versions ignore and keep.

### Added

- SFTP file panel: the "Files" button in a session's status bar opens a panel
  on the right of that terminal (30% of its width; drag its edge to resize).
  It starts in your home directory on the server and lets you browse, download
  and upload files and whole folders. It works on every session, including
  quick connect and sessions through jump hosts, and uses the same login as
  the terminal.
- Select several items with Ctrl/Shift + click, or with Space and
  Shift+arrows. Downloads ask for the destination folder in the system dialog
  each time. Uploads take files or folders from the system dialog or dragged
  from your file manager onto the panel.
- Transfers go into a queue per session, one at a time, with progress and a
  Cancel button. When a file already exists, Pylentra asks per file to
  overwrite, skip or cancel, with "Apply to all" for the rest of the transfer.
- An interrupted or cancelled transfer never leaves a truncated file: data is
  written to a temporary file and renamed when complete. The modification
  date is kept; other permissions are the destination's defaults.
- Symbolic links, special files and names that are not valid on this system
  (for example on Windows) are skipped and listed with the reason.
- A "Show hidden" toggle; it and the panel width are remembered between
  runs.

## [0.7.2] - 2026-11-10

Nothing saved changes format: going back to 0.7.1 loses nothing. A connection
already saved with an empty forward destination still opens, but needs one
before it can be saved again.

### Fixed

- A Local or Remote forward with an empty destination host can no longer be
  saved from the connection form: it could never start. The core refuses it
  too.

## [0.7.1] - 2026-11-09

Nothing saved changes format: going back to 0.7.0 loses nothing.

### Added

- Settings → Security → "Clear all" forgets every host key Pylentra saved,
  after a confirmation. Each server asks to verify its fingerprint again on
  the next connection. `~/.ssh/known_hosts` is never changed.

### Security

- The update plugin moves to zip 9.5, fixing RUSTSEC-2026-0367, 0368, 0369
  and 0429 in how update bundles are unpacked. They were not reachable in
  practice (a bundle is unpacked only after its signature is verified), but
  the ignores are gone. Building from source now needs Rust 1.90.

## [0.7.0] - 2026-10-31

Nothing saved changes format: going back to 0.6.x loses nothing.

### Added

- Merge tabs into a split screen: right-click a tab (or press the Menu key,
  or Shift+F10, on it) and choose "Merge into …" to put its sessions beside
  the other tab's focused pane, up to 4 panes per tab. "Move … to a new tab"
  takes the focused pane of a split tab back out. Sessions are not
  reconnected: terminal, scrollback, forwards and open prompts stay as they
  are.

## [0.6.0] - 2026-10-30

Nothing saved changes format: going back to 0.5.x loses nothing.

### Added

- Export and import the library, to move it to another computer or keep a
  backup. Use Settings → Library or the sidebar "⋯" menu ("Export library…"
  and "Import library…"). Export saves one TOML file, in the place you pick
  in the system "Save as" dialog (proposed name
  `pylentra-export-YYYY-MM-DD.toml`), with groups, connections (forwards,
  notes, colors and icons included) and snippets. No password or passphrase
  is ever written: keys are saved only as paths, and the app settings are not
  exported. If the snippets file cannot be read, the library is exported
  without snippets and a warning says so. A name typed without an extension
  gets `.toml`; if that file already exists, nothing is written and a message
  asks for another name.
- Import opens the system "Open" dialog and then a preview: connections that
  are already in the library (same name) are unticked and marked "already
  present", missing key files are flagged, and each jump host is shown as
  imported with the connection, matched to an existing one with the same
  name, or left out. Groups with the same name are merged, and a summary
  shows the groups and snippets that will arrive. Everything is imported with
  new ids, so importing the same file twice does not clash.
- A file made by a newer version of Pylentra, or that is not a Pylentra
  export, is refused with a clear message. With a read-only library, the
  Import button in Settings is disabled with the reason and the menu item
  shows the same message; export still works.

## [0.5.0] - 2026-10-28

Nothing saved changes format: going back to 0.4.x loses nothing.

### Added

- Split screen: a tab can be divided into up to 4 panes, side by side or one
  above the other, and a pane can be split again. Use Ctrl+Shift+D (side by
  side) and Ctrl+Shift+E (one above the other), or the two buttons in a pane's
  status bar ("Split right" and "Split down"; they turn off at 4 panes). A
  Quick connect picker chooses the new pane's server: a saved connection or
  `user@host`; Esc cancels.
- Each pane has its own session, status bar, forwards, snippets, prompts and
  reconnection. A prompt in a pane without focus is shown in that pane and
  does not take the keyboard; click it (or move the focus there) to answer.
- Alt+Left, Right, Up and Down move the focus between panes, and a click
  focuses one too. With more than one pane, the focused one has an accent
  border.
- Dividers between panes: drag them with the mouse (each pane keeps at least
  160x120 px), or press Tab from a control above the panes (the Quick connect
  field, say) to reach the dividers first and use the arrow keys (5% per
  step); Enter or a double-click splits evenly. Dragging leaves the keyboard
  in the terminal.
- Closing: the tab's x asks once for all its live sessions.

### Changed

- Ctrl+Shift+W closes the focused pane instead of the whole tab; closing the
  last pane closes the tab. The usual confirmation for a live session still
  applies.
- In a tab with more than one pane, Alt+Left, Right, Up and Down no longer
  reach the shell (they change pane). With a single pane they still do, and
  Alt+B and Alt+F word moves always do.
- The split layout is not remembered when the app restarts.

## [0.4.1] - 2026-10-27

### Fixed

- Typed text, pastes and snippets reach the server in the order they were
  sent. Before, two writes sent together (a snippet with "Run immediately"
  sends its text, then Enter) could arrive swapped.
- Text sent to the terminal travels as raw bytes, no longer as a JSON list of
  numbers, so big pastes are lighter.

## [0.4.0] - 2026-10-27

Going back to 0.3.x: `connections.toml` is now at format version 3, so 0.3.x
opens it read-only. If the library only has rules 0.3.x knows, it shows it; if
it has a SOCKS forward, it shows an empty library. Either way nothing is
written, and nothing is lost: going back to 0.4 shows everything again.
`snippets.toml` and `settings.toml` keep their format; 0.3.x pastes snippet
variables as plain text.

### Added

- Dynamic (SOCKS5) port forwarding, the third forward type, like `ssh -D`:
  add it with "+ SOCKS" in the connection form, or pick "SOCKS (dynamic)" as
  the type in the forward panel. It listens on `127.0.0.1:1080` by default,
  and the server resolves the destination. It speaks SOCKS5 without
  authentication and only CONNECT. The status bar shows a "SOCKS :port" pill
  while it runs. For example:
  `curl --socks5-hostname 127.0.0.1:1080 http://internal-service`.
- Importing from `~/.ssh/config` turns `DynamicForward` lines into SOCKS
  forwards (before, they were skipped with a note).
- Snippet variables: `{{name}}` in a snippet asks for the value when the
  snippet is sent, with one single-line field per variable. The last value is
  proposed again while the app stays open and is never written to disk. Write
  `{{{{` for a literal `{{`; any other text between `{{ }}` (for example Helm
  templates) is left as it is. A pill in the palette marks the snippets that
  ask for values.
- F11 toggles fullscreen. It is not remembered when the app reopens.

### Changed

- `connections.toml` moved to format version 3 (see above).
- Fields in `connections.toml`, `snippets.toml` and `settings.toml` that a
  future version adds are kept when Pylentra saves. This does not apply
  inside individual forward rules or the authentication method.

## [0.3.1] - 2026-10-25

### Fixed

- An unreadable `snippets.toml` (for example, no permission to read it, or a
  damaged file that cannot be moved aside) no longer stops Pylentra from
  starting. The app starts with no snippets, leaves the file untouched, and
  the startup banner says why.
- The snippet palette closes when you switch to another tab, and keeps a valid
  selection when the snippets change while it is open (Enter used to do
  nothing).
- Deleting a connection no longer shows an error when only reloading the
  snippets afterwards fails: the connection was deleted.
- Importing from `~/.ssh/config`: a jump host shared by several `ProxyJump`
  chains lists its "set by the chain of" notes in the same order whatever the
  order of the hosts in the file.

### Changed

- Documentation: after an update that changes the app icon, Windows may keep
  showing the old icon on a pinned taskbar shortcut until it refreshes its
  icon cache (restart, or `ie4uinit.exe -show`).

## [0.3.0] - 2026-10-25

Going back to 0.2.2: the library opens normally, but any change saved there
removes the notes of every connection. Snippets stay in `snippets.toml`, which
0.2.2 ignores.

### Added

- Snippets: saved commands, global or tied to one connection. Open the palette
  with Ctrl+Shift+P or the "Snippets" button in the status bar; a snippet is
  pasted into the terminal, and with "Run immediately" it also sends Enter.
  Before pasting several lines into a shell that does not support bracketed
  paste, Pylentra asks for confirmation. "Save selection as snippet" in the
  palette turns the selected terminal text into a snippet. Manage them in
  Settings → Snippets; they are stored in `snippets.toml`, next to
  `connections.toml`, and deleting a connection deletes its snippets.
- A note for each connection (a field in the connection form, under
  Appearance). A note icon in the sidebar shows it on hover.
- Importing from `~/.ssh/config` understands `ProxyJump a,b` with several
  hops and turns it into a chain of jump hosts. A chain that conflicts with
  another jump host is skipped, with a note.
- The window reopens maximized if it was maximized, otherwise with the size and
  position it had before.
- A new app icon.

### Changed

- Searching the sidebar, and the Quick connect suggestions, also matches notes
  and the group name.

## [0.2.2] - 2026-10-25

### Fixed

- Importing from `~/.ssh/config` now says when a jump host is removed because
  the jump hosts form a loop or a chain of more than 5 hops (the host then
  connects directly). Before, the jump was dropped silently.
- The password prompt of a quick connect tab names the user
  (`user@host:port`), like saved connections do.
- A hand-edited `connections.toml` or `settings.toml` with a non-text color,
  icon or theme (for example `color = 5`) no longer makes the whole file
  unreadable: that value is ignored.
- Keyboard focus: the forward panel takes focus when you open it and gives it
  back when you close it, and the Forward button reports whether it is open.
  A panel opened by a failing forward no longer takes focus, and opens only
  once per failure, so closing it sticks. On narrow windows, opening the
  sidebar moves focus to search and Escape returns it to the Expand button;
  widening the window closes the overlay.

## [0.2.1] - 2026-10-25

The first published 0.2 release: 0.2.0 was never released. Everything new in
0.2 (quick connect, import from `~/.ssh/config`, colors and icons, settings by
category, the new look) is listed under
[0.2.0](https://github.com/LuuckA21/pylentra/blob/main/CHANGELOG.md#020---2026-10-24).

### Fixed

- "Edit" in a connection's menu did nothing; it opens the connection form
  again.
- The settings button showed a sun-like icon that looked like a theme toggle;
  it now shows sliders.
- The "New connection" button no longer wraps onto two lines.

## [0.2.0] - 2026-10-24

### Added

- Quick connect: type `user@host` (or `user@host:port`, IPv6 included) in the
  Quick connect field and press Enter to open a session without saving
  anything, with suggestions from your library and a "Save connection" button on the tab. The
  new Auto authentication tries the SSH agent, then your default keys, then asks
  for a password.
- Import connections from `~/.ssh/config`, with a preview before anything is
  saved. Jump hosts, ports, identity files and local forwards are carried over;
  hosts you already have are skipped.
- Per-connection icon and color, and a color for each group, so servers are easy
  to tell apart in the sidebar.
- Settings by category: terminal themes (Dracula, Nord, Solarized), cursor,
  scrollback and copy on select; default user and port, connect timeout and
  keepalive; automatic reconnection when a session drops; a list of the known
  hosts Pylentra saved; confirmation before closing live sessions or the window;
  and a toggle for the update check, plus a "Check now" button.
- A welcome screen with your recent connections.
- The sidebar collapses on narrow windows.

### Changed

- A new look: rounded panels, layered surfaces and the Manrope font, in both
  the light and dark themes.
- The connection library file (`connections.toml`) moves to format version 2.
  Pylentra 0.1.x opens a 0.2 library read-only, so going back to 0.1 never
  overwrites it. If the library holds a connection with the new Automatic
  authentication (quick connect saves, imported hosts without `IdentityFile`),
  0.1.x cannot read it and shows an empty read-only library: nothing is lost,
  and 0.2 shows everything again.

### Security

- Updated the `crypto-bigint` crypto dependency (via `russh`) to 0.7.8 for
  [RUSTSEC-2026-0387](https://rustsec.org/advisories/RUSTSEC-2026-0387)
  (timing variability in operations meant to be constant-time).

## [0.1.1] - 2026-10-23

### Changed

- Documentation: `.deb` installs do update from the in-app banner (earlier
  docs said they could not); installing asks for the administrator password
  (`pkexec`, `zenity` or `kdialog`).
- Releases are built when a version bump lands on `main`. Every package's
  updater signature is checked against the app's public key before the
  update manifest (`latest.json`) is published, so a mis-signed build never
  reaches installed apps.

### Security

- Updated the `ctutils` crypto dependency (via `russh`) to 0.4.5 for
  [RUSTSEC-2026-0385](https://rustsec.org/advisories/RUSTSEC-2026-0385)
  (non-constant-time mask generation and `u128` comparisons).

## [0.1.0] - 2026-10-22

### Added

- SSH connection library with groups, search and per-connection settings.
- Terminal tabs (xterm.js) over SSH with password, private key (optional
  passphrase) and SSH agent authentication; saved secrets go to the OS
  keychain.
- Jump host chains (up to 5 hops), local and remote port forwards.
- Host key verification against Pylentra's own `known_hosts` and the read-only
  OpenSSH `~/.ssh/known_hosts`.
- English and Italian UI; light, dark and system themes.
- Signed auto-updates (check on startup, install and restart from a banner).
- Linux (AppImage, `.deb`) and Windows (NSIS installer) release builds with
  `SHA256SUMS.txt`.
