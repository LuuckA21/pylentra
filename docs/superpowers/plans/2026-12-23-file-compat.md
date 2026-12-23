# Saved-file compatibility (0.11.0) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** From 0.11 on, any version opens older files without loss, and an older version keeps, unchanged, whatever it does not understand in a newer file.

**Architecture:** Each store (`connections.toml`, `snippets.toml`, `settings.toml`) keeps the raw TOML it loaded. A save runs a three-way merge of raw file, live data and new data, so values the user did not change are written back as they were. Unknown auth and forward types deserialize to a unit `Unknown` variant. The merge replaces the `extra` tables.

**Tech Stack:** Rust (serde, toml 1.1, ts-rs), Tauri 2, Svelte 5 + vitest.

**Spec:** `docs/superpowers/specs/2026-11-17-file-compat-design.md`. Its section "Changes found while planning" wins over the earlier sections.

## Global Constraints

- `CONNECTIONS_VERSION = 4`, `SNIPPETS_VERSION = 2`, `EXPORT_VERSION = 2`. Connections v1–v3, snippets v1 and exports v1 still load. A higher number opens read-only (exports: refused), as today.
- Data the app does not understand is never dropped by a save. No path writes `type = "Unknown"` to disk.
- An unknown forward never starts and never enters the library through an import.
- No new dependency. The only manifest change is the `preserve_order` feature of `toml` in `pylentra-core`.
- Error code `config.needs_newer`. en: `"This connection requires a newer version of Pylentra."` it: `"Questa connessione richiede una versione più recente di Pylentra."`
- Label `compat.needsNewer`. en: `"Requires a newer version of Pylentra"` it: `"Richiede una versione più recente di Pylentra"`
- Never log paths, names or hosts.
- Version `0.11.0`.
- Checks before each commit, with `CARGO_INCREMENTAL=0`: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `git diff --exit-code ui/src/lib/bindings` (commit regenerated bindings); `cargo deny check` when a manifest changes; `pnpm --dir ui lint`, `check`, `test` when UI files change.

## Review Focus

1. **Two unknown forwards on one connection:** the forwards panel lists both; equal row keys must not crash the `{#each}`. Task 4.
2. **Switching auth type** (Key with an unknown sub-field → Password): the Key's leftovers must not end up on the Password entry. Task 1.
3. **Moving a connection with unknown auth to a group:** its saved password and passphrase stay in the keychain. Task 2.
4. **A jump host with unknown auth:** opening the target fails with `config.needs_newer` before any network traffic. Task 2.
5. **Two connections with the same id in a hand-edited file:** a save keeps each one's own unknown data. Task 1.

---

### Task 1: Three-way merge in the stores, `extra` removed

**Files:**
- Create: `crates/pylentra-core/src/keep.rs`; add `mod keep;` to `lib.rs`
- Modify: `crates/pylentra-core/Cargo.toml` (`toml = { version = "1", features = ["preserve_order"] }`)
- Modify: `store.rs`, `snippets.rs`, `model.rs`, `export.rs`, `ssh_config.rs`; every `extra:` literal in `crates/` and `src-tauri/`

**Interfaces:**
- Produces:
  - `pub(crate) fn keep_unknown(ours: Value, base: &Value, raw: &Value) -> Value`
  - `pub(crate) fn merged<T: Serialize>(new: &T, live: &T, raw: &toml::Table) -> Result<toml::Table, toml::ser::Error>`: serializes both and calls `keep_unknown`
  - `load_versioned` also returns the raw `toml::Table` (empty when it returns the default)
- Removes: `extra` from `Library`, `Connection`, `Group`, `Snippet`, `SnippetFile`, `SnippetStore`, `Settings`; `lenient_extra`; `without_extra`.

- [ ] **Step 1: Write the failing tests** in `keep.rs`. A test helper takes `raw` text, a closure editing the parsed value, and returns the merged table. Cases:
  - `untouched_value_is_raw`: base equals ours, raw has an extra key and `color = "pink"` that base lacks: both kept.
  - `changed_value_wins`: `name` changed: new name, unknown keys still there.
  - `cleared_value_goes`: `notes` in base and raw, absent in ours: absent.
  - `new_color_replaces_unknown`: raw `color = "pink"`, base none, ours `"red"`: `"red"`.
  - `other_type_takes_nothing`: raw `{type="Key", path="k", hint=1}`, ours `{type="Password", save=true}`: no `hint`.
  - `items_follow_their_id`: two connections swapped and one renamed: each keeps its own unknown key. A removed one is gone; an added one gets nothing.
  - `repeated_ids_keep_their_own`: two items with the same id and different unknown keys.
  - `forwards_match_by_value_then_place`: first of two forwards edited: its unknown key stays; one removed: the other keeps its own.
  - `dates_and_nan_survive`.
- [ ] **Step 2:** `cargo test -p pylentra-core keep` fails to compile.
- [ ] **Step 3: Implement `keep_unknown`.** `base` is the live data re-serialized, so its arrays line up with `raw` index by index:

```rust
if &ours == base { return raw.clone(); }
match (ours, base, raw) {
    // Same `type` (or none): merge key by key, then add raw keys that neither side has.
    (Table(o), Table(b), Table(r)) if o.get("type") == b.get("type") => ..,
    // With an `id`: first unused item with that id. Without: first unused equal item,
    // else the same place when the lengths match.
    (Array(o), Array(b), Array(r)) if b.len() == r.len() => ..,
    (o, _, _) => o,
}
```

- [ ] **Step 4: Use it in the stores.** Each store holds `raw: toml::Table`. `commit`/`save` compute `merged(&candidate, &live, &self.raw)`, write it, then replace both live data and `raw`. `parse` goes text → `toml::Table` → `T`, so one read gives both.
- [ ] **Step 5: `Settings.theme`** gets `#[serde(deserialize_with = "lenient_or_default")]`; `Theme` derives `Default` with `System`.
- [ ] **Step 6: Port the `extra` tests** to assert on the saved file. Add `unknown_theme_color_and_icon_survive_a_save`: load `theme = "neon"`, `terminal_theme = "x"`, `cursor_style = "y"`, change `font_size`, reload the text: all three unchanged. Same for a connection's `color = "pink"` and `icon = "rocket"` after a rename. Tests that asserted those values were dropped are updated; list them in the report.
- [ ] **Step 7:** Run all checks. Commit `store: keep whatever a file holds that this version does not know`.

### Task 2: Unknown auth and forward types

**Files:**
- Modify: `model.rs`, `store.rs`, `error.rs`, `ssh/auth.rs`, `ssh/forward.rs`, `src-tauri/src/commands.rs:79`, `ui/src/lib/i18n/{codes,en,it}.ts`

**Interfaces:**
- Produces: `#[serde(other)] Unknown` as last variant of `AuthMethod` and `ForwardRule` (TS `{ type: "Unknown" }`); `ForwardRule::is_known(&self) -> bool`; `CoreError::NeedsNewer` with code `config.needs_newer` and no params.

- [ ] **Step 1: Write the failing tests**
  - `store.rs` `unknown_auth_and_forward_survive`: a v4 file with `auth = { type = "Fido", device = "x" }` and a forward `{ type = "Udp", port = 53 }`. Load is `LoadOutcome::Ok`. After moving the connection to a group, the file still holds both tables verbatim and no `"Unknown"`.
  - `unknown_auth_cannot_be_added`: `upsert_connection` with a new id and `Unknown` auth is `Err(NeedsNewer)`; so is setting `Unknown` on a saved connection with known auth.
  - `a_copy_leaves_unknown_forwards_behind`: a new id with one known and one `Unknown` forward saves only the known one.
  - `jump_chain_refuses_unknown_auth`: as target and as jump host: `Err(NeedsNewer)`.
  - `forward.rs`: `auto_start(&ForwardRule::Unknown)` is false; `start` on it reports a failed `Forward` event.
  - `commands.rs`: moving a connection with unknown auth to a group keeps both saved secrets.
- [ ] **Step 2:** Run them; they fail to compile.
- [ ] **Step 3: Implement.**
  - `candidate_with`: a new id refuses `Unknown` auth and drops `Unknown` forwards. A saved id accepts `Unknown` only where the stored one is `Unknown`, and no more unknown forwards than stored.
  - `append_connections`: same as a new id.
  - `ConnectionStore::jump_chain` returns `NeedsNewer` if any hop has `Unknown` auth. `authenticate` returns it too.
  - `validate` accepts an `Unknown` forward; `summary` is not called on one; `set_auto_start` ignores it.
  - `keeps` returns `(true, true)` for `Unknown`.
- [ ] **Step 4:** Run all checks. The UI must type-check: add the narrowest handling needed; the real UI is Task 4. Commit `model: an unknown auth or forward type no longer empties the library`.

### Task 3: Format numbers and exports

**Files:** Modify `store.rs`, `snippets.rs`, `export.rs`, `src-tauri/src/commands.rs` (export command); bindings.

**Interfaces:**
- Produces: `ImportRow.needs_newer: bool`, `ImportRow.forwards_left_out: u32`, `ExportDone.left_out: u32` (connections plus forwards).

- [ ] **Step 1: Write the failing tests**
  - `v3_loads_and_is_rewritten_as_v4`, `snippets_v1_is_rewritten_as_v2`; the read-only tests move to versions 5 and 3.
  - `export_leaves_unknown_parts_out`: one connection with unknown auth, one with a known and an unknown forward. The text parses as version 2, holds one connection with one forward, has no `Unknown` and no `Fido`, and `left_out == 2`. Snippets of the left-out connection are not written.
  - `newer_export_is_previewed_not_imported`: a v2 text with a `Fido` connection and a `Udp` forward: the row has `needs_newer`, the other row `forwards_left_out == 1`. `plan` with the first selected is `Err(NeedsNewer)`; with the second, the plan has no `Unknown`.
  - `export_v1_still_imports`.
- [ ] **Step 2:** Run them; they fail.
- [ ] **Step 3: Implement**, raising the three constants. Above `CONNECTIONS_VERSION` add the rule for future changes: within 1.x only add optional fields or new `type` values, never raise the number.
- [ ] **Step 4:** Run all checks. Commit `Formats: connections v4, snippets v2, export v2`.

### Task 4: UI

**Files:** Modify `Sidebar.svelte`, `ConnectionForm.svelte`, `ForwardPanel.svelte`, `LibraryImportDialog.svelte`, the export toast, `en.ts`, `it.ts`; tests beside them.

**Interfaces:** Consumes the `Unknown` types, the new `ImportRow`/`ExportDone` fields and `compat.needsNewer`.

- [ ] **Step 1: Write the failing tests**
  - Sidebar: a connection with `Unknown` auth shows the label, also in its accessible name. Double click and Enter do not open it. In its menu Edit and Duplicate are `disabled`; Move and Delete work.
  - Form: such a connection is not offered as a jump host. Editing a connection with an unknown forward shows the label in place of its fields, with no remove button, and saving sends `{ type: "Unknown" }` back in the same position.
  - Forwards panel: two unknown forwards render two rows with the label and no start button.
  - Import: a `needs_newer` row is unticked, disabled and labelled; `forwards_left_out: 1` shows a note tied to the checkbox by `aria-describedby`, like the other notes.
  - Export: `left_out: 2` adds the note to the success toast.
- [ ] **Step 2:** `pnpm --dir ui test` fails.
- [ ] **Step 3: Implement**, reusing `Pill`. New strings:
  - `library.forwardsLeftOut`: en `"{n} port forwards need a newer version and are left out"`, it `"{n} port forward richiedono una versione più recente e vengono esclusi"`
  - `library.exportLeftOut`: en `"{n} items that need a newer version were left out."`, it `"{n} elementi che richiedono una versione più recente sono stati esclusi."`
- [ ] **Step 4:** Run all checks. Commit `ui: mark what needs a newer version`.

### Task 5: Files written by every released version

**Files:**
- Create: `crates/pylentra-core/tests/fixtures/compat/generate.sh`, `generate.rs`, `README.md`, and one folder per tag
- Create: `crates/pylentra-core/tests/compat_files.rs`

**Interfaces:** Consumes the public stores, `export::parse` and `KnownHosts`.

- [ ] **Step 1: Write the generator.**
  - `generate.sh <tag>...` runs `git archive <tag>` into a temp folder, copies `generate.rs` into that crate's `examples/`, runs `cargo run --locked --example generate -- <out>`, and copies the result to `compat/<tag>/`. It never touches the checkout except for that folder.
  - `generate.rs` builds every item from TOML text through that version's own types and saves it with its own stores. An auth or forward type the version refuses is skipped. Snippets (from v0.3.0) and export (from v0.6.0) sit behind `--cfg` flags set by the script; confirm the first tag of each from its `lib.rs`.
  - Fixed ids and values: two groups; one connection per auth type; one jump chain; one forward per type; every color, icon and note the version stores; a global and a bound snippet with `run`; non-default settings; a `known_hosts` with a port-22 and a port-2222 entry for a fixed key. No real host names.
- [ ] **Step 2: Generate all 17 tags**, two at a time (about 90 seconds each), then delete the build folders. If a tag does not build, write its files by hand from its code and say so in `README.md`.
- [ ] **Step 3: Write the test** `every_released_version_opens_without_loss`. For each folder, on a temp copy:
  - every store loads with `LoadOutcome::Ok`;
  - every value present in the original file equals the loaded one (compare the raw TOML with the re-serialized data: each key of the original is present and equal);
  - after one edit and a reload, the same holds except for the edited value and `version`, which is now 4 or 2;
  - the export parses; each `known_hosts` entry checks as `Known`.
  - The number of folders is 17, so a missing one fails.
- [ ] **Step 4: Add `a_newer_file_keeps_everything`** with a hand-written `compat/future/` set: unknown auth, forward, color, icon, themes, and an unknown key at every level including inside a known auth and forward. After one edit per file, everything but the edited value is unchanged.
- [ ] **Step 5:** Break the merge on purpose (return `ours`): the second test must fail. Revert. Run all checks. Commit `tests: files written by every released version`.

### Task 6: Guarantee, docs, 0.11.0

**Files:** `README.md`, `CHANGELOG.md`, `docs/release-checklist.md`, root `Cargo.toml`, `Cargo.lock`

- [ ] **Step 1: README**, a short "Saved files" section before "Known limitations":
  - every version opens the files of older ones without losing anything;
  - from 0.11 on, an older version can edit files from a newer one: it keeps what it does not know and marks what it cannot use;
  - 0.10 and older open them read-only, may show an empty library if a file holds something newer, and may reset settings; the files are not changed, except settings, which are kept aside;
  - a future 2.0 file opens read-only.
- [ ] **Step 2: CHANGELOG** `## [0.11.0] - <date>`, merging the existing `[Unreleased]` section. The intro says going back to 0.10 becomes read-only.
- [ ] **Step 3: Release checklist**: open a library saved by 0.10; go back to 0.10 and see it read-only; add `auth = { type = "Fido" }` by hand and see the label.
- [ ] **Step 4:** Set the version, run all checks, commit `Release 0.11.0: saved files stay compatible` with `Closes #33.`
