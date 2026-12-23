use crate::error::CoreError;
use crate::keep::merged;
use crate::model::{AuthMethod, Connection, ForwardRule, Group, MAX_JUMP_DEPTH, Settings, Warning};
use crate::secrets::{SecretKind, SecretStore};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use ts_rs::TS;
use uuid::Uuid;

/// Within 1.x only add optional fields or new `type` values, never raise the number: an
/// older version opens a higher one read-only.
pub const CONNECTIONS_VERSION: u32 = 4;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub struct Library {
    pub version: u32,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub connections: Vec<Connection>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: CONNECTIONS_VERSION,
            groups: vec![],
            connections: vec![],
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum LoadOutcome {
    Ok,
    CreatedEmpty,
    RecoveredFromCorrupt { backup: PathBuf },
    ReadOnlyNewerVersion { found: u32 },
}

/// Creates `<path>.<n>.<suffix>` exclusively (and any missing folders), so a file that
/// happens to have that name is never truncated. `mode` (masked by the umask) is ignored on
/// Windows.
pub(crate) fn create_temp(
    path: &Path,
    suffix: &str,
    mode: u32,
) -> Result<(PathBuf, fs::File), CoreError> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    // shortcut: a crash leaves its temp file behind (it may be someone else's, so it is never
    // deleted) and 100 taken names stop the write; upgrade if leftovers ever pile up.
    let mut n = 0u32;
    let (tmp, f) = loop {
        let mut tmp = OsString::from(path);
        tmp.push(format!(".{n}.{suffix}"));
        let tmp = PathBuf::from(tmp);
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, mode);
        #[cfg(not(unix))]
        let _ = mode;
        match o.open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(e.into()),
        }
    };
    Ok((tmp, f))
}

/// Writes a fresh `<path>.<n>.tmp`, syncs it and renames it over `path`, so
/// readers never see a half-written file. The temporary file is created new,
/// so a file that happens to have that name is never truncated. The file is private to the
/// owner (0600 on Unix). A symlink at `path` is replaced by the new file, not written through.
pub fn atomic_write(path: &Path, contents: &str) -> Result<(), CoreError> {
    let (tmp, mut f) = create_temp(path, "tmp", 0o600)?;
    let mut write = || -> std::io::Result<()> {
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// Moves an unreadable file to `<name>.corrupt-<unix_secs>` (never onto an
/// existing file) and returns the new path.
pub(crate) fn quarantine(path: &Path) -> Result<PathBuf, CoreError> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut backup = path.with_file_name(format!("{name}.corrupt-{secs}"));
    for n in 1.. {
        if !backup.exists() {
            break;
        }
        backup = path.with_file_name(format!("{name}.corrupt-{secs}-{n}"));
    }
    fs::rename(path, &backup)?;
    Ok(backup)
}

/// The file as `T` and as the raw table that a save keeps unknown data from.
fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<(T, toml::Table)> {
    let raw: toml::Table = toml::from_str(std::str::from_utf8(bytes).ok()?).ok()?;
    Some((raw.clone().try_into().ok()?, raw))
}

#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

/// Reads a file with a `version` key. Missing: the default. Unreadable: moved
/// aside, then the default. Newer than `current`: what can be read, with
/// `true` for read-only, so a format we do not know is never written.
/// The raw table is empty when the default comes back.
pub(crate) fn load_versioned<T: serde::de::DeserializeOwned + Default>(
    path: &Path,
    current: u32,
) -> Result<(T, LoadOutcome, bool, toml::Table), CoreError> {
    let default = |outcome, read_only| (T::default(), outcome, read_only, toml::Table::new());
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(default(LoadOutcome::CreatedEmpty, false));
        }
        Err(e) => return Err(e.into()),
    };
    let parsed = match parse::<VersionOnly>(&bytes) {
        Some((VersionOnly { version }, _)) if version > current => {
            let found = LoadOutcome::ReadOnlyNewerVersion { found: version };
            return Ok(match parse(&bytes) {
                Some((v, raw)) => (v, found, true, raw),
                None => default(found, true),
            });
        }
        Some(_) => parse(&bytes),
        None => None,
    };
    Ok(match parsed {
        Some((v, raw)) => (v, LoadOutcome::Ok, false, raw),
        None => {
            let backup = quarantine(path)?;
            default(LoadOutcome::RecoveredFromCorrupt { backup }, false)
        }
    })
}

pub struct ConnectionStore {
    path: PathBuf,
    library: Library,
    raw: toml::Table,
    read_only: bool,
}

impl ConnectionStore {
    pub fn load(path: PathBuf) -> Result<(Self, LoadOutcome), CoreError> {
        let (library, outcome, read_only, raw) = load_versioned(&path, CONNECTIONS_VERSION)?;
        Ok((
            Self {
                path,
                library,
                raw,
                read_only,
            },
            outcome,
        ))
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn get(&self, id: Uuid) -> Result<&Connection, CoreError> {
        self.library
            .connections
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| CoreError::NotFound {
                what: "connection".into(),
            })
    }

    fn writable(&self) -> Result<(), CoreError> {
        if self.read_only {
            return Err(CoreError::ReadOnly);
        }
        Ok(())
    }

    /// Saves `candidate` and only then makes it the live library.
    fn commit(&mut self, mut candidate: Library) -> Result<(), CoreError> {
        self.writable()?;
        candidate.version = CONNECTIONS_VERSION;
        let invalid = |e: toml::ser::Error| CoreError::invalid("library", e.to_string());
        let raw = merged(&candidate, &self.library, &self.raw).map_err(invalid)?;
        let text = toml::to_string_pretty(&raw).map_err(invalid)?;
        atomic_write(&self.path, &text)?;
        self.library = candidate;
        self.raw = raw;
        Ok(())
    }

    /// Every check `upsert_connection` makes, without writing anything.
    pub fn check_connection(&self, c: &Connection) -> Result<Vec<Warning>, CoreError> {
        self.candidate_with(c.clone()).map(|(_, warnings)| warnings)
    }

    pub fn upsert_connection(&mut self, c: Connection) -> Result<Vec<Warning>, CoreError> {
        let (candidate, warnings) = self.candidate_with(c)?;
        self.commit(candidate)?;
        Ok(warnings)
    }

    /// The library with `c` inserted or replaced, once it passes every check.
    fn candidate_with(&self, mut c: Connection) -> Result<(Library, Vec<Warning>), CoreError> {
        self.writable()?;
        if c.notes.as_deref().is_some_and(|n| n.trim().is_empty()) {
            c.notes = None;
        }
        // A saved connection keeps its unknown parts, but gains none.
        let unknown = |c: &Connection| c.forwards.iter().filter(|f| !f.is_known()).count();
        match self.library.connections.iter().find(|x| x.id == c.id) {
            Some(old) => {
                if (c.auth == AuthMethod::Unknown && old.auth != AuthMethod::Unknown)
                    || unknown(&c) > unknown(old)
                {
                    return Err(CoreError::NeedsNewer);
                }
            }
            None => strip_unknown(&mut c)?,
        }
        let warnings = c.validate()?;
        let mut candidate = self.library.clone();
        let id = c.id;
        match candidate.connections.iter_mut().find(|x| x.id == id) {
            Some(slot) => *slot = c,
            None => candidate.connections.push(c),
        }
        // Only chains through the edited connection can have changed; a broken
        // chain elsewhere (hand-edited file) must not block this edit.
        let mut affected = vec![id];
        let mut i = 0;
        while i < affected.len() {
            for d in dependents_in(&candidate.connections, affected[i]) {
                if !affected.contains(&d) {
                    affected.push(d);
                }
            }
            i += 1;
        }
        check_chains(&candidate.connections, &affected)?;
        Ok((candidate, warnings))
    }

    /// Adds `conns` to `group_id` with a single write; any invalid one cancels
    /// them all. Names are not deduplicated: the caller leaves out the ones it has.
    pub fn import(
        &mut self,
        mut conns: Vec<Connection>,
        group_id: Option<Uuid>,
    ) -> Result<usize, CoreError> {
        for c in &mut conns {
            c.group_id = group_id;
        }
        self.import_bundle(vec![], conns)
    }

    /// Adds `groups` and `conns` with a single write; anything invalid
    /// cancels all. Connections keep their own `group_id`, which must name
    /// a group already in the library or one of `groups`.
    pub fn import_bundle(
        &mut self,
        groups: Vec<Group>,
        conns: Vec<Connection>,
    ) -> Result<usize, CoreError> {
        self.writable()?;
        if groups.is_empty() && conns.is_empty() {
            return Ok(0);
        }
        let mut candidate = self.library.clone();
        let mut known: HashSet<Uuid> = candidate.groups.iter().map(|g| g.id).collect();
        for g in groups {
            g.validate()?;
            if !known.insert(g.id) {
                return Err(CoreError::invalid("id", "already exists"));
            }
            candidate.groups.push(g);
        }
        if conns
            .iter()
            .any(|c| c.group_id.is_some_and(|g| !known.contains(&g)))
        {
            return Err(CoreError::invalid("group_id", "unknown group"));
        }
        let n = append_connections(&mut candidate, conns)?;
        self.commit(candidate)?;
        Ok(n)
    }

    pub fn dependents(&self, id: Uuid) -> Vec<Uuid> {
        dependents_in(&self.library.connections, id)
    }

    /// The TOML change is authoritative: a secret that cannot be deleted
    /// (keychain locked or missing) is logged, not an error.
    pub fn delete_connection(
        &mut self,
        id: Uuid,
        secrets: &dyn SecretStore,
    ) -> Result<(), CoreError> {
        self.writable()?;
        self.get(id)?;
        let mut candidate = self.library.clone();
        candidate.connections.retain(|c| c.id != id);
        for c in &mut candidate.connections {
            if c.jump_via == Some(id) {
                c.jump_via = None;
            }
        }
        self.commit(candidate)?;
        for kind in [SecretKind::Password, SecretKind::Passphrase] {
            if let Err(e) = secrets.delete(id, kind) {
                log::warn!("could not delete {kind:?} of connection {id}: {e}");
            }
        }
        Ok(())
    }

    pub fn upsert_group(&mut self, g: Group) -> Result<(), CoreError> {
        self.writable()?;
        g.validate()?;
        let mut candidate = self.library.clone();
        match candidate.groups.iter_mut().find(|x| x.id == g.id) {
            Some(slot) => *slot = g,
            None => candidate.groups.push(g),
        }
        self.commit(candidate)
    }

    pub fn delete_group(&mut self, id: Uuid) -> Result<(), CoreError> {
        self.writable()?;
        let mut candidate = self.library.clone();
        let before = candidate.groups.len();
        candidate.groups.retain(|g| g.id != id);
        if candidate.groups.len() == before {
            return Err(CoreError::NotFound {
                what: "group".into(),
            });
        }
        for c in &mut candidate.connections {
            if c.group_id == Some(id) {
                c.group_id = None;
            }
        }
        self.commit(candidate)
    }

    /// `[first hop, ..., target]`, every hop with an auth this version can use.
    pub fn jump_chain(&self, id: Uuid) -> Result<Vec<Connection>, CoreError> {
        let chain = chain_in(&self.library.connections, id)?;
        if chain.iter().any(|c| c.auth == AuthMethod::Unknown) {
            return Err(CoreError::NeedsNewer);
        }
        Ok(chain)
    }
}

/// A new connection has no file table to take unknown data from: an unknown auth is
/// refused, unknown forwards are left behind.
pub(crate) fn strip_unknown(c: &mut Connection) -> Result<(), CoreError> {
    if c.auth == AuthMethod::Unknown {
        return Err(CoreError::NeedsNewer);
    }
    c.forwards.retain(ForwardRule::is_known);
    Ok(())
}

/// Validates `conns` and appends them to `candidate`; ids and jump hosts
/// may refer to each other, but not to anything missing or already taken.
fn append_connections(
    candidate: &mut Library,
    mut conns: Vec<Connection>,
) -> Result<usize, CoreError> {
    let mut seen: HashSet<Uuid> = candidate.connections.iter().map(|x| x.id).collect();
    for c in &mut conns {
        strip_unknown(c)?;
        c.validate()?;
        if !seen.insert(c.id) {
            return Err(CoreError::invalid("id", "already exists"));
        }
    }
    let ids: Vec<Uuid> = conns.iter().map(|c| c.id).collect();
    candidate.connections.extend(conns);
    check_chains(&candidate.connections, &ids)?;
    Ok(ids.len())
}

/// Each of `ids` jumps, if at all, through a known connection in a valid chain.
fn check_chains(conns: &[Connection], ids: &[Uuid]) -> Result<(), CoreError> {
    for &id in ids {
        if let Some(j) = conns.iter().find(|x| x.id == id).and_then(|x| x.jump_via)
            && !conns.iter().any(|x| x.id == j)
        {
            return Err(CoreError::invalid("jump_via", "unknown jump host"));
        }
        chain_in(conns, id)?;
    }
    Ok(())
}

fn dependents_in(conns: &[Connection], id: Uuid) -> Vec<Uuid> {
    conns
        .iter()
        .filter(|c| c.jump_via == Some(id))
        .map(|c| c.id)
        .collect()
}

fn chain_in(conns: &[Connection], id: Uuid) -> Result<Vec<Connection>, CoreError> {
    let find = |id: Uuid, what: &str| {
        conns
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| CoreError::NotFound { what: what.into() })
    };
    let mut chain = vec![find(id, "connection")?.clone()];
    while let Some(next) = chain.last().and_then(|c| c.jump_via) {
        if chain.iter().any(|c| c.id == next) {
            return Err(CoreError::JumpCycle);
        }
        chain.push(find(next, "jump host")?.clone());
        // Jump hosts plus the target.
        if chain.len() > MAX_JUMP_DEPTH + 1 {
            return Err(CoreError::JumpTooDeep);
        }
    }
    chain.reverse();
    Ok(chain)
}

pub struct SettingsStore {
    path: PathBuf,
    settings: Settings,
    raw: toml::Table,
}

impl SettingsStore {
    /// Settings are cosmetic, so loading never fails: anything unreadable
    /// falls back to the defaults.
    pub fn load(path: PathBuf) -> (Self, LoadOutcome) {
        let default = |outcome| (Settings::default(), toml::Table::new(), outcome);
        let (settings, raw, outcome) = match fs::read(&path) {
            Ok(bytes) => match parse::<Settings>(&bytes) {
                Some((s, raw)) => (s, raw, LoadOutcome::Ok),
                None => match quarantine(&path) {
                    Ok(backup) => default(LoadOutcome::RecoveredFromCorrupt { backup }),
                    Err(e) => {
                        log::warn!("cannot move corrupt settings aside: {e}");
                        default(LoadOutcome::CreatedEmpty)
                    }
                },
            },
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("cannot read settings: {e}");
                }
                default(LoadOutcome::CreatedEmpty)
            }
        };
        (
            Self {
                path,
                settings,
                raw,
            },
            outcome,
        )
    }

    pub fn get(&self) -> &Settings {
        &self.settings
    }

    pub fn save(&mut self, s: Settings) -> Result<(), CoreError> {
        s.validate()?;
        let invalid = |e: toml::ser::Error| CoreError::invalid("settings", e.to_string());
        let raw = merged(&s, &self.settings, &self.raw).map_err(invalid)?;
        let text = toml::to_string_pretty(&raw).map_err(invalid)?;
        atomic_write(&self.path, &text)?;
        self.settings = s;
        self.raw = raw;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMethod, ConnIcon, ForwardRule, TagColor, Theme};
    use crate::secrets::{MemorySecretStore, SecretKind};
    use tempfile::TempDir;

    #[test]
    fn create_temp_is_exclusive() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("sub").join("f");
        let (a, _fa) = create_temp(&path, "tmp", 0o666).unwrap();
        let (b, _fb) = create_temp(&path, "tmp", 0o666).unwrap();
        assert_ne!(a, b);
        std::fs::write(dir.path().join("sub/g.0.tmp"), "keep").unwrap();
        let (c, _fc) = create_temp(&dir.path().join("sub/g"), "tmp", 0o666).unwrap();
        assert!(c.ends_with("g.1.tmp"));
        let (d, _fd) = create_temp(&path, "pylentra-tmp", 0o666).unwrap();
        assert!(d.ends_with("f.0.pylentra-tmp"));
        assert_eq!(
            std::fs::read(dir.path().join("sub/g.0.tmp")).unwrap(),
            b"keep"
        );
    }

    fn conn(name: &str) -> Connection {
        Connection {
            id: Uuid::new_v4(),
            name: name.into(),
            group_id: None,
            host: "example.com".into(),
            port: 22,
            username: "luca".into(),
            auth: AuthMethod::Agent,
            jump_via: None,
            forwards: vec![],
            color: None,
            icon: None,
            notes: None,
        }
    }

    fn via(name: &str, jump: &Connection) -> Connection {
        Connection {
            jump_via: Some(jump.id),
            ..conn(name)
        }
    }

    fn store() -> (TempDir, ConnectionStore) {
        let dir = TempDir::new().unwrap();
        let (s, outcome) = ConnectionStore::load(dir.path().join("connections.toml")).unwrap();
        assert!(matches!(outcome, LoadOutcome::CreatedEmpty));
        (dir, s)
    }

    fn assert_invalid(r: Result<Vec<Warning>, CoreError>, want: &str) {
        match r {
            Err(CoreError::InvalidInput { field, .. }) => assert_eq!(field, want),
            other => panic!("expected InvalidInput({want}), got {other:?}"),
        }
    }

    #[test]
    fn missing_file_creates_empty() {
        let (_d, s) = store();
        assert_eq!(s.library().version, 4);
        assert!(s.library().groups.is_empty() && s.library().connections.is_empty());
    }

    #[test]
    fn save_then_reload_roundtrip() {
        let (d, mut s) = store();
        let g = Group {
            id: Uuid::new_v4(),
            name: "prod".into(),
            color: None,
        };
        s.upsert_group(g.clone()).unwrap();
        let mut a = conn("a");
        a.group_id = Some(g.id);
        s.upsert_connection(a).unwrap();
        s.upsert_connection(conn("b")).unwrap();
        let (again, outcome) = ConnectionStore::load(d.path().join("connections.toml")).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(again.library(), s.library());
        assert_eq!(again.library().connections.len(), 2);
    }

    #[test]
    fn notes_roundtrip() {
        let (d, mut s) = store();
        let mut a = conn("a");
        a.notes = Some("line one\nline two\n".into());
        s.upsert_connection(a.clone()).unwrap();
        assert_eq!(s.get(a.id).unwrap().notes, a.notes);
        let (again, _) = ConnectionStore::load(d.path().join("connections.toml")).unwrap();
        assert_eq!(again.get(a.id).unwrap().notes, a.notes);
    }

    #[test]
    fn blank_notes_saved_as_none() {
        let (d, mut s) = store();
        let mut a = conn("a");
        a.notes = Some("  \n".into());
        s.upsert_connection(a.clone()).unwrap();
        assert_eq!(s.get(a.id).unwrap().notes, None);
        let text = fs::read_to_string(d.path().join("connections.toml")).unwrap();
        assert!(!text.contains("notes"), "{text}");
    }

    #[test]
    fn file_without_notes_loads() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 2\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get(id).unwrap().notes, None);
    }

    #[test]
    fn non_text_notes_read_as_none() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 2\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nnotes = 5\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get(id).unwrap().notes, None);
    }

    fn table(path: &Path) -> toml::Table {
        toml::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn unknown_fields_survive_a_roundtrip() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let (id, other, gid) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        fs::write(
            &path,
            format!(
                "version = 2\nfuturo = \"x\"\n\n[futuro_tabella]\na = 1\n\n[[groups]]\nid = \"{gid}\"\nname = \"g\"\nfuturo_g = true\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Key\", path = \"k\", save_passphrase = false }}\ncolor = 5\nfuturo_c = [1, 2]\n\n[[connections]]\nid = \"{other}\"\nname = \"o\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let before = table(&path);
        let (mut s, outcome) = ConnectionStore::load(path.clone()).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get(id).unwrap().color, None);
        let mut o = s.get(other).unwrap().clone();
        o.name = "renamed".into();
        s.upsert_connection(o).unwrap();
        let after = table(&path);
        for key in ["futuro", "futuro_tabella"] {
            assert_eq!(after.get(key), before.get(key), "{key}");
        }
        assert_eq!(
            after["groups"][0].get("futuro_g"),
            before["groups"][0].get("futuro_g")
        );
        assert_eq!(
            after["connections"][0].get("futuro_c"),
            before["connections"][0].get("futuro_c")
        );
        assert!(before["connections"][0].get("futuro_c").is_some());
        assert_eq!(after["connections"][0]["color"].as_integer(), Some(5));
        assert_eq!(after["version"].as_integer(), Some(4));
        let (again, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(again.library(), s.library());
        assert_eq!(again.get(id).unwrap().color, None);
        assert_eq!(again.library().version, 4);
    }

    #[test]
    fn edited_forward_keeps_unknown_keys_when_one_is_added() {
        let (d, mut s, id) = loaded(
            "auth = { type = \"Agent\" }\nforwards = [{ type = \"Dynamic\", bind_host = \"::1\", bind_port = 1080, auto_start = false, label = \"db\" }]\n",
        );
        let mut c = s.get(id).unwrap().clone();
        c.forwards = vec![
            ForwardRule::Dynamic {
                bind_host: "::1".into(),
                bind_port: 1081,
                auto_start: true,
            },
            ForwardRule::Local {
                bind_host: "127.0.0.1".into(),
                bind_port: 8080,
                dest_host: "d".into(),
                dest_port: 80,
                auto_start: false,
            },
        ];
        s.upsert_connection(c).unwrap();
        let t = table(&d.path().join("connections.toml"));
        let rules = &t["connections"][0]["forwards"];
        assert_eq!(rules[0]["bind_port"].as_integer(), Some(1081));
        assert_eq!(rules[0]["label"].as_str(), Some("db"));
        assert!(rules[1].get("label").is_none());
    }

    fn with_future(path: &Path, id: Uuid, gid: Uuid) {
        fs::write(
            path,
            format!(
                "version = 3\n\n[[groups]]\nid = \"{gid}\"\nname = \"g\"\nfuturo_g = 1\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\nfuturo_c = 1\n"
            ),
        )
        .unwrap();
    }

    #[test]
    fn ui_save_keeps_unknown_fields() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let (id, gid) = (Uuid::new_v4(), Uuid::new_v4());
        with_future(&path, id, gid);
        let (mut s, _) = ConnectionStore::load(path.clone()).unwrap();
        let mut c = s.get(id).unwrap().clone();
        c.name = "renamed".into();
        s.upsert_connection(c).unwrap();
        let mut g = s.library().groups[0].clone();
        g.name = "renamed".into();
        s.upsert_group(g).unwrap();
        let t = table(&path);
        assert_eq!(t["connections"][0]["futuro_c"].as_integer(), Some(1));
        assert_eq!(t["groups"][0]["futuro_g"].as_integer(), Some(1));
    }

    #[test]
    fn unknown_theme_color_and_icon_survive_a_save() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("settings.toml");
        fs::write(
            &path,
            "theme = \"neon\"\nterminal_theme = \"x\"\ncursor_style = \"y\"\n",
        )
        .unwrap();
        let (mut s, outcome) = SettingsStore::load(path.clone());
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get().theme, Theme::System);
        let new = Settings {
            font_size: 16,
            ..s.get().clone()
        };
        s.save(new).unwrap();
        let t = table(&path);
        assert_eq!(t["theme"].as_str(), Some("neon"));
        assert_eq!(t["terminal_theme"].as_str(), Some("x"));
        assert_eq!(t["cursor_style"].as_str(), Some("y"));
        assert_eq!(t["font_size"].as_integer(), Some(16));
        // Choosing another theme replaces the unknown one.
        let new = Settings {
            theme: Theme::Dark,
            ..s.get().clone()
        };
        s.save(new).unwrap();
        assert_eq!(table(&path)["theme"].as_str(), Some("Dark"));

        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 3\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\ncolor = \"pink\"\nicon = \"rocket\"\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (mut s, _) = ConnectionStore::load(path.clone()).unwrap();
        for name in ["renamed", "again"] {
            let mut c = s.get(id).unwrap().clone();
            c.name = name.into();
            s.upsert_connection(c).unwrap();
            let t = table(&path);
            assert_eq!(t["connections"][0]["name"].as_str(), Some(name));
            assert_eq!(t["connections"][0]["color"].as_str(), Some("pink"));
            assert_eq!(t["connections"][0]["icon"].as_str(), Some("rocket"));
        }
    }

    #[test]
    fn failed_write_changes_nothing() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let (id, gid) = (Uuid::new_v4(), Uuid::new_v4());
        with_future(&path, id, gid);
        let (mut s, _) = ConnectionStore::load(path.clone()).unwrap();
        let before = s.library().clone();
        // A directory in the way makes the rename fail.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(
            s.delete_connection(id, &MemorySecretStore::default())
                .is_err()
        );
        assert_eq!(s.library(), &before);
        fs::remove_dir(&path).unwrap();
        s.upsert_connection(conn("x")).unwrap();
        assert_eq!(
            table(&path)["connections"][0]["futuro_c"].as_integer(),
            Some(1)
        );
    }

    #[test]
    fn delete_drops_unknown_fields() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let (id, gid) = (Uuid::new_v4(), Uuid::new_v4());
        with_future(&path, id, gid);
        let (mut s, _) = ConnectionStore::load(path.clone()).unwrap();
        s.delete_connection(id, &MemorySecretStore::default())
            .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("futuro_c"), "{text}");
    }

    #[test]
    fn unknown_field_in_forward_rule_loads() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 3\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\n\n[[connections.forwards]]\ntype = \"Local\"\nbind_host = \"127.0.0.1\"\nbind_port = 8080\ndest_host = \"d\"\ndest_port = 80\nauto_start = false\nfuturo = 1\n"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get(id).unwrap().forwards.len(), 1);
    }

    const UNKNOWN: &str =
        "auth = { type = \"Fido\", device = \"x\" }\nforwards = [{ type = \"Udp\", port = 53 }]\n";

    /// A store read from a file with one connection, `rest` added to it.
    fn loaded(rest: &str) -> (TempDir, ConnectionStore, Uuid) {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 4\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\n{rest}"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok), "{outcome:?}");
        (d, s, id)
    }

    #[test]
    fn unknown_auth_and_forward_survive() {
        let (d, mut s, id) = loaded(UNKNOWN);
        let path = d.path().join("connections.toml");
        let before = table(&path);
        let g = group("g");
        s.upsert_group(g.clone()).unwrap();
        let mut c = s.get(id).unwrap().clone();
        c.group_id = Some(g.id);
        s.upsert_connection(c).unwrap();
        let after = table(&path);
        for key in ["auth", "forwards"] {
            assert_eq!(after["connections"][0][key], before["connections"][0][key]);
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("Unknown"), "{text}");
    }

    #[test]
    fn unknown_auth_cannot_be_added() {
        let (_d, mut s, id) = loaded("auth = { type = \"Agent\" }\n");
        let new = Connection {
            auth: AuthMethod::Unknown,
            ..conn("a")
        };
        assert!(matches!(
            s.upsert_connection(new.clone()),
            Err(CoreError::NeedsNewer)
        ));
        assert!(matches!(
            s.import(vec![new], None),
            Err(CoreError::NeedsNewer)
        ));
        let mut saved = s.get(id).unwrap().clone();
        saved.auth = AuthMethod::Unknown;
        assert!(matches!(
            s.upsert_connection(saved),
            Err(CoreError::NeedsNewer)
        ));
        assert_eq!(s.library().connections.len(), 1);
    }

    #[test]
    fn a_saved_connection_gains_no_unknown_forward() {
        let (_d, mut s, id) = loaded(UNKNOWN);
        let mut c = s.get(id).unwrap().clone();
        c.forwards.push(ForwardRule::Unknown);
        assert!(matches!(s.upsert_connection(c), Err(CoreError::NeedsNewer)));
    }

    #[test]
    fn a_copy_leaves_unknown_forwards_behind() {
        let (_d, mut s) = store();
        let known = ForwardRule::Dynamic {
            bind_host: "127.0.0.1".into(),
            bind_port: 1080,
            auto_start: false,
        };
        let copy = Connection {
            forwards: vec![ForwardRule::Unknown, known.clone()],
            ..conn("a")
        };
        s.upsert_connection(copy.clone()).unwrap();
        assert_eq!(
            s.get(copy.id).unwrap().forwards,
            std::slice::from_ref(&known)
        );
        let imported = Connection {
            id: Uuid::new_v4(),
            ..copy
        };
        s.import(vec![imported.clone()], None).unwrap();
        assert_eq!(s.get(imported.id).unwrap().forwards, [known]);
    }

    #[test]
    fn jump_chain_refuses_unknown_auth() {
        let (_d, mut s, id) = loaded(UNKNOWN);
        assert!(matches!(s.jump_chain(id), Err(CoreError::NeedsNewer)));
        let target = Connection {
            jump_via: Some(id),
            ..conn("t")
        };
        s.upsert_connection(target.clone()).unwrap();
        assert!(matches!(
            s.jump_chain(target.id),
            Err(CoreError::NeedsNewer)
        ));
    }

    #[test]
    fn upsert_replaces_existing_id() {
        let (_d, mut s) = store();
        let mut a = conn("a");
        s.upsert_connection(a.clone()).unwrap();
        a.name = "renamed".into();
        s.upsert_connection(a.clone()).unwrap();
        assert_eq!(s.library().connections.len(), 1);
        assert_eq!(s.get(a.id).unwrap().name, "renamed");
    }

    #[test]
    fn get_unknown_is_not_found() {
        let (_d, s) = store();
        assert!(matches!(
            s.get(Uuid::new_v4()),
            Err(CoreError::NotFound { what }) if what == "connection"
        ));
    }

    #[test]
    fn atomic_write_leaves_no_tmp() {
        let (d, mut s) = store();
        s.upsert_connection(conn("a")).unwrap();
        assert!(d.path().join("connections.toml").exists());
        let leftovers: Vec<_> = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn atomic_write_never_touches_files_named_like_its_temp() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("export.toml");
        for taken in ["export.toml.tmp", "export.toml.0.tmp"] {
            fs::write(d.path().join(taken), "keep").unwrap();
        }
        atomic_write(&p, "x = 1").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "x = 1");
        for taken in ["export.toml.tmp", "export.toml.0.tmp"] {
            assert_eq!(fs::read_to_string(d.path().join(taken)).unwrap(), "keep");
        }
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_creates_private_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("connections.toml");
        atomic_write(&path, "x").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn atomic_write_creates_parent_dir() {
        let d = TempDir::new().unwrap();
        let p = d.path().join("nested/dir/f.toml");
        atomic_write(&p, "x = 1").unwrap();
        assert_eq!(fs::read_to_string(p).unwrap(), "x = 1");
    }

    #[test]
    fn corrupt_file_is_renamed_not_overwritten() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        fs::write(&path, "{{not toml").unwrap();
        let (s, outcome) = ConnectionStore::load(path.clone()).unwrap();
        let LoadOutcome::RecoveredFromCorrupt { backup } = outcome else {
            panic!("expected RecoveredFromCorrupt");
        };
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{{not toml");
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("connections.toml.corrupt-")
        );
        assert!(!path.exists());
        assert!(s.library().connections.is_empty());
    }

    #[test]
    fn corrupt_backup_never_clobbers_an_earlier_one() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let mut backups = Vec::new();
        for i in 0..2 {
            fs::write(&path, format!("{{{{bad {i}")).unwrap();
            let (_, outcome) = ConnectionStore::load(path.clone()).unwrap();
            let LoadOutcome::RecoveredFromCorrupt { backup } = outcome else {
                panic!("expected RecoveredFromCorrupt");
            };
            backups.push(backup);
        }
        assert_ne!(backups[0], backups[1]);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "{{bad 0");
    }

    fn newer_file(dir: &TempDir) -> (PathBuf, String) {
        let path = dir.path().join("connections.toml");
        let id = Uuid::new_v4();
        let text = format!(
            "version = 5\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\n"
        );
        fs::write(&path, &text).unwrap();
        (path, text)
    }

    #[test]
    fn v5_is_read_only() {
        let d = TempDir::new().unwrap();
        let (path, text) = newer_file(&d);
        let (mut s, outcome) = ConnectionStore::load(path.clone()).unwrap();
        assert!(matches!(
            outcome,
            LoadOutcome::ReadOnlyNewerVersion { found: 5 }
        ));
        assert_eq!(s.library().connections.len(), 1);
        let id = s.library().connections[0].id;
        assert!(matches!(
            s.upsert_connection(conn("x")),
            Err(CoreError::ReadOnly)
        ));
        assert!(matches!(
            s.delete_connection(id, &MemorySecretStore::default()),
            Err(CoreError::ReadOnly)
        ));
        assert!(matches!(
            s.upsert_group(Group {
                id: Uuid::new_v4(),
                name: "g".into(),
                color: None,
            }),
            Err(CoreError::ReadOnly)
        ));
        assert!(matches!(
            s.delete_group(Uuid::new_v4()),
            Err(CoreError::ReadOnly)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn colors_and_icons_round_trip() {
        let (d, mut s) = store();
        let g = Group {
            id: Uuid::new_v4(),
            name: "prod".into(),
            color: Some(TagColor::Teal),
        };
        s.upsert_group(g).unwrap();
        let mut a = conn("a");
        a.color = Some(TagColor::Red);
        a.icon = Some(ConnIcon::Database);
        s.upsert_connection(a).unwrap();
        let (again, outcome) = ConnectionStore::load(d.path().join("connections.toml")).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(again.library(), s.library());
        assert_eq!(again.library().groups[0].color, Some(TagColor::Teal));
        assert_eq!(again.library().connections[0].color, Some(TagColor::Red));
        assert_eq!(
            again.library().connections[0].icon,
            Some(ConnIcon::Database)
        );
    }

    #[test]
    fn unknown_color_and_icon_read_as_none() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let (id, gid) = (Uuid::new_v4(), Uuid::new_v4());
        fs::write(
            &path,
            format!(
                "version = 2\n\n[[groups]]\nid = \"{gid}\"\nname = \"g\"\ncolor = \"pink\"\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\ncolor = \"pink\"\nicon = \"rocket\"\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.library().groups[0].color, None);
        let c = s.get(id).unwrap();
        assert_eq!((c.color, c.icon), (None, None));
    }

    #[test]
    fn non_text_color_and_icon_read_as_none() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let (id, gid) = (Uuid::new_v4(), Uuid::new_v4());
        fs::write(
            &path,
            format!(
                "version = 2\n\n[[groups]]\nid = \"{gid}\"\nname = \"g\"\ncolor = 5\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\ncolor = {{ r = 1 }}\nicon = [\"x\"]\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.library().groups[0].color, None);
        let c = s.get(id).unwrap();
        assert_eq!((c.color, c.icon), (None, None));
    }

    #[test]
    fn empty_appearance_fields_not_written() {
        let (d, mut s) = store();
        s.upsert_connection(conn("a")).unwrap();
        let text = fs::read_to_string(d.path().join("connections.toml")).unwrap();
        assert!(!text.contains("color") && !text.contains("icon"), "{text}");
    }

    #[test]
    fn v1_file_loads_and_is_rewritten_as_v4() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 1\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (mut s, outcome) = ConnectionStore::load(path.clone()).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        s.upsert_connection(conn("x")).unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("version = 4")
        );
    }

    #[test]
    fn v3_loads_and_is_rewritten_as_v4() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 3\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (mut s, outcome) = ConnectionStore::load(path.clone()).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        s.upsert_connection(conn("x")).unwrap();
        assert_eq!(table(&path)["version"].as_integer(), Some(4));
        assert_eq!(s.get(id).unwrap().name, "n");
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("connections.toml");
        let id = Uuid::new_v4();
        fs::write(
            &path,
            format!(
                "version = 1\n\n[[connections]]\nid = \"{id}\"\nname = \"n\"\nhost = \"h\"\nusername = \"u\"\ncolor = 'red'\nauth = {{ type = \"Agent\" }}\n"
            ),
        )
        .unwrap();
        let (s, outcome) = ConnectionStore::load(path).unwrap();
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get(id).unwrap().name, "n");
    }

    #[test]
    fn delete_group_ungroups_connections() {
        let (_d, mut s) = store();
        let g = Group {
            id: Uuid::new_v4(),
            name: "g".into(),
            color: None,
        };
        s.upsert_group(g.clone()).unwrap();
        let mut a = conn("a");
        a.group_id = Some(g.id);
        s.upsert_connection(a.clone()).unwrap();
        s.delete_group(g.id).unwrap();
        assert!(s.library().groups.is_empty());
        assert_eq!(s.get(a.id).unwrap().group_id, None);
        assert!(matches!(
            s.delete_group(g.id),
            Err(CoreError::NotFound { .. })
        ));
    }

    #[test]
    fn delete_connection_clears_jump_refs_and_secrets() {
        let (d, mut s) = store();
        let a = conn("a");
        let b = via("b", &a);
        s.upsert_connection(a.clone()).unwrap();
        s.upsert_connection(b.clone()).unwrap();
        assert_eq!(s.dependents(a.id), vec![b.id]);
        let secrets = MemorySecretStore::default();
        for kind in [SecretKind::Password, SecretKind::Passphrase] {
            secrets.set(a.id, kind, &"s".to_string().into()).unwrap();
        }
        s.delete_connection(a.id, &secrets).unwrap();
        assert_eq!(s.get(b.id).unwrap().jump_via, None);
        assert!(s.get(a.id).is_err());
        for kind in [SecretKind::Password, SecretKind::Passphrase] {
            assert!(secrets.get(a.id, kind).unwrap().is_none());
        }
        let (again, _) = ConnectionStore::load(d.path().join("connections.toml")).unwrap();
        assert_eq!(again.library(), s.library());
    }

    #[test]
    fn delete_connection_survives_secret_store_failure() {
        let (_d, mut s) = store();
        let a = conn("a");
        s.upsert_connection(a.clone()).unwrap();
        s.delete_connection(a.id, &crate::secrets::FailingSecretStore)
            .unwrap();
        assert!(s.get(a.id).is_err());
        assert!(matches!(
            s.delete_connection(a.id, &MemorySecretStore::default()),
            Err(CoreError::NotFound { .. })
        ));
    }

    #[test]
    fn jump_chain_order() {
        let (_d, mut s) = store();
        let a = conn("a");
        let b = via("b", &a);
        let c = via("c", &b);
        for x in [&a, &b, &c] {
            s.upsert_connection(x.clone()).unwrap();
        }
        let ids: Vec<Uuid> = s.jump_chain(c.id).unwrap().iter().map(|x| x.id).collect();
        assert_eq!(ids, vec![a.id, b.id, c.id]);
        assert_eq!(s.jump_chain(a.id).unwrap().len(), 1);
    }

    #[test]
    fn jump_cycle_detected() {
        let (_d, mut s) = store();
        let mut a = conn("a");
        let b = via("b", &a);
        s.upsert_connection(a.clone()).unwrap();
        s.upsert_connection(b.clone()).unwrap();
        a.jump_via = Some(b.id);
        assert!(matches!(
            s.upsert_connection(a.clone()),
            Err(CoreError::JumpCycle)
        ));
        let mut selfish = conn("s");
        selfish.jump_via = Some(selfish.id);
        assert!(s.upsert_connection(selfish).is_err());
        // The rejected edit must not have been applied.
        assert_eq!(s.get(a.id).unwrap().jump_via, None);
        // jump_chain also reports cycles already present on disk.
        s.library.connections[0].jump_via = Some(b.id);
        assert!(matches!(s.jump_chain(b.id), Err(CoreError::JumpCycle)));
    }

    #[test]
    fn jump_depth_limit() {
        let (_d, mut s) = store();
        let mut prev = conn("0");
        s.upsert_connection(prev.clone()).unwrap();
        for i in 1..6 {
            prev = via(&i.to_string(), &prev);
            s.upsert_connection(prev.clone()).unwrap();
        }
        assert_eq!(s.jump_chain(prev.id).unwrap().len(), 6);
        let too_deep = via("6", &prev);
        assert!(matches!(
            s.upsert_connection(too_deep.clone()),
            Err(CoreError::JumpTooDeep)
        ));
        assert!(s.get(too_deep.id).is_err());
    }

    #[test]
    fn editing_a_jump_host_cannot_deepen_dependents_past_the_limit() {
        let (_d, mut s) = store();
        let root = conn("root");
        let mut h = conn("h");
        s.upsert_connection(root.clone()).unwrap();
        s.upsert_connection(h.clone()).unwrap();
        let mut prev = h.clone();
        for i in 0..5 {
            prev = via(&i.to_string(), &prev);
            s.upsert_connection(prev.clone()).unwrap();
        }
        h.jump_via = Some(root.id);
        assert!(matches!(
            s.upsert_connection(h),
            Err(CoreError::JumpTooDeep)
        ));
    }

    #[test]
    fn jump_via_missing_rejected() {
        let (_d, mut s) = store();
        let mut c = conn("c");
        c.jump_via = Some(Uuid::new_v4());
        assert_invalid(s.upsert_connection(c), "jump_via");
    }

    #[test]
    fn invalid_connection_is_not_saved() {
        let (d, mut s) = store();
        let mut c = conn("c");
        c.host = String::new();
        assert_invalid(s.upsert_connection(c), "host");
        assert!(!d.path().join("connections.toml").exists());
    }

    #[test]
    fn upsert_returns_validation_warnings() {
        let (_d, mut s) = store();
        let mut c = conn("c");
        let path = PathBuf::from("/nonexistent/key");
        c.auth = AuthMethod::Key {
            path: path.clone(),
            save_passphrase: false,
        };
        assert_eq!(
            s.upsert_connection(c).unwrap(),
            vec![Warning::KeyFileMissing { path }]
        );
    }

    #[test]
    fn settings_default_when_missing_or_corrupt() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("settings.toml");
        let (s, outcome) = SettingsStore::load(path.clone());
        assert!(matches!(outcome, LoadOutcome::CreatedEmpty));
        assert_eq!(s.get(), &Settings::default());

        fs::write(&path, "{{nope").unwrap();
        let (s, outcome) = SettingsStore::load(path.clone());
        let LoadOutcome::RecoveredFromCorrupt { backup } = outcome else {
            panic!("expected RecoveredFromCorrupt");
        };
        assert_eq!(fs::read_to_string(backup).unwrap(), "{{nope");
        assert_eq!(s.get(), &Settings::default());
    }

    #[test]
    fn save_rejects_invalid_settings() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("settings.toml");
        let (mut s, _) = SettingsStore::load(path.clone());
        s.save(Settings::default()).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        let bad = Settings {
            scrollback: 10,
            ..Settings::default()
        };
        assert!(matches!(
            s.save(bad),
            Err(CoreError::InvalidInput { field, .. }) if field == "scrollback"
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(s.get(), &Settings::default());
    }

    #[test]
    fn settings_save_keeps_unknown_fields() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("settings.toml");
        fs::write(&path, "futuro = \"x\"\nfont_size = 15\n").unwrap();
        let (mut s, outcome) = SettingsStore::load(path.clone());
        assert!(matches!(outcome, LoadOutcome::Ok));
        let new = Settings {
            font_size: 16,
            ..s.get().clone()
        };
        s.save(new).unwrap();
        let t = table(&path);
        assert_eq!(t["futuro"].as_str(), Some("x"));
        assert_eq!(t["font_size"].as_integer(), Some(16));
    }

    #[test]
    fn settings_non_text_theme_still_ignored() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("settings.toml");
        fs::write(&path, "terminal_theme = 5\nfuturo = 1\n").unwrap();
        let (mut s, outcome) = SettingsStore::load(path.clone());
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(s.get().terminal_theme, Settings::default().terminal_theme);
        s.save(s.get().clone()).unwrap();
        let t = table(&path);
        assert_eq!(t["terminal_theme"].as_integer(), Some(5));
        assert_eq!(t["futuro"].as_integer(), Some(1));
    }

    #[test]
    fn settings_save_then_reload() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("settings.toml");
        let (mut s, _) = SettingsStore::load(path.clone());
        let new = Settings {
            theme: Theme::Dark,
            font_size: 18,
            language: Some("it".into()),
            ..Settings::default()
        };
        s.save(new.clone()).unwrap();
        let (again, outcome) = SettingsStore::load(path);
        assert!(matches!(outcome, LoadOutcome::Ok));
        assert_eq!(again.get(), &new);
    }
    #[test]
    fn import_writes_once_with_jumps_between_new_connections() {
        let (d, mut s) = store();
        let bastion = conn("bastion");
        let web = via("web", &bastion);
        assert_eq!(s.import(vec![web, bastion], None).unwrap(), 2);
        let (again, _) = ConnectionStore::load(d.path().join("connections.toml")).unwrap();
        assert_eq!(again.library(), s.library());
        assert_eq!(again.library().connections.len(), 2);
    }

    #[test]
    fn import_with_one_invalid_connection_changes_nothing() {
        let (d, mut s) = store();
        s.upsert_connection(conn("old")).unwrap();
        let path = d.path().join("connections.toml");
        let before = fs::read_to_string(&path).unwrap();
        let mut bad = conn("bad");
        bad.host = String::new();
        let err = s.import(vec![conn("ok"), bad], None).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput { field, .. } if field == "host"));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(s.library().connections.len(), 1);
    }

    #[test]
    fn import_rejects_unknown_jump_and_taken_ids() {
        let (_d, mut s) = store();
        let saved = conn("saved");
        s.upsert_connection(saved.clone()).unwrap();
        let orphan = Connection {
            jump_via: Some(Uuid::new_v4()),
            ..conn("orphan")
        };
        assert!(matches!(
            s.import(vec![orphan], None),
            Err(CoreError::InvalidInput { field, .. }) if field == "jump_via"
        ));
        assert!(matches!(
            s.import(vec![saved], None),
            Err(CoreError::InvalidInput { field, .. }) if field == "id"
        ));
        assert_eq!(s.library().connections.len(), 1);
    }

    #[test]
    fn import_sets_the_group() {
        let (_d, mut s) = store();
        let g = Uuid::new_v4();
        let err = s.import(vec![conn("a")], Some(g)).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput { field, .. } if field == "group_id"));
        s.upsert_group(Group {
            id: g,
            name: "g".into(),
            color: None,
        })
        .unwrap();
        s.import(vec![conn("a"), conn("b")], Some(g)).unwrap();
        assert!(
            s.library()
                .connections
                .iter()
                .all(|c| c.group_id == Some(g))
        );
    }

    #[test]
    fn import_empty_writes_nothing() {
        let (d, mut s) = store();
        assert_eq!(s.import(vec![], None).unwrap(), 0);
        assert!(!d.path().join("connections.toml").exists());
    }

    #[test]
    fn import_into_read_only_library_fails() {
        let d = TempDir::new().unwrap();
        let (path, _) = newer_file(&d);
        let (mut s, _) = ConnectionStore::load(path).unwrap();
        assert!(matches!(
            s.import(vec![conn("a")], None),
            Err(CoreError::ReadOnly)
        ));
    }
    #[test]
    fn import_rejects_duplicate_ids_in_one_batch() {
        let (d, mut s) = store();
        s.upsert_connection(conn("old")).unwrap();
        let path = d.path().join("connections.toml");
        let before = fs::read_to_string(&path).unwrap();
        let a = conn("a");
        let err = s.import(vec![a.clone(), a], None).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput { field, reason }
            if field == "id" && reason == "already exists"));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn import_empty_into_read_only_library_fails() {
        let d = TempDir::new().unwrap();
        let (path, _) = newer_file(&d);
        let (mut s, _) = ConnectionStore::load(path).unwrap();
        assert!(matches!(s.import(vec![], None), Err(CoreError::ReadOnly)));
    }

    fn group(name: &str) -> Group {
        Group {
            id: Uuid::new_v4(),
            name: name.into(),
            color: None,
        }
    }

    fn in_group(name: &str, g: &Group) -> Connection {
        Connection {
            group_id: Some(g.id),
            ..conn(name)
        }
    }

    #[test]
    fn import_bundle_writes_groups_and_connections_once() {
        let (d, mut s) = store();
        let g = group("prod");
        let bastion = conn("bastion");
        let web = Connection {
            jump_via: Some(bastion.id),
            ..in_group("web", &g)
        };
        assert_eq!(
            s.import_bundle(vec![g.clone()], vec![web, bastion])
                .unwrap(),
            2
        );
        assert_eq!(s.library().groups.len(), 1);
        assert_eq!(s.library().connections.len(), 2);
        let (again, _) = ConnectionStore::load(d.path().join("connections.toml")).unwrap();
        assert_eq!(again.library(), s.library());
    }

    #[test]
    fn import_bundle_accepts_a_group_already_in_the_library() {
        let (_d, mut s) = store();
        let g = group("prod");
        s.upsert_group(g.clone()).unwrap();
        assert_eq!(s.import_bundle(vec![], vec![in_group("a", &g)]).unwrap(), 1);
    }

    #[test]
    fn import_bundle_with_invalid_input_changes_nothing() {
        let (d, mut s) = store();
        s.upsert_connection(conn("old")).unwrap();
        let path = d.path().join("connections.toml");
        let g = group("new");
        let mut bad = in_group("bad", &g);
        bad.host = String::new();
        let orphan = Connection {
            jump_via: Some(Uuid::new_v4()),
            ..in_group("orphan", &g)
        };
        let a = conn("a");
        let b = a.clone();
        let (mut c, mut e) = (conn("c"), conn("d"));
        c.jump_via = Some(e.id);
        e.jump_via = Some(c.id);
        let lost = Connection {
            group_id: Some(Uuid::new_v4()),
            ..conn("lost")
        };
        let taken = group("taken");
        s.upsert_group(taken.clone()).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        let cases: Vec<(Vec<Group>, Vec<Connection>, &str)> = vec![
            (vec![g.clone()], vec![bad], "host"),
            (vec![g.clone()], vec![orphan], "jump_via"),
            (vec![g.clone()], vec![a, b], "id"),
            (vec![g.clone()], vec![lost], "group_id"),
            (vec![taken], vec![], "id"),
            (vec![group("  ")], vec![], "name"),
        ];
        for (groups, conns, field) in cases {
            let err = s.import_bundle(groups, conns).unwrap_err();
            assert!(
                matches!(&err, CoreError::InvalidInput { field: f, .. } if f == field),
                "{field}: {err:?}"
            );
        }
        assert!(matches!(
            s.import_bundle(vec![], vec![c, e]),
            Err(CoreError::JumpCycle)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(s.library().connections.len(), 1);
        assert_eq!(s.library().groups.len(), 1);
    }

    #[test]
    fn import_bundle_rejects_repeated_group_ids() {
        let (_d, mut s) = store();
        let g = group("a");
        let err = s.import_bundle(vec![g.clone(), g], vec![]).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput { field, .. } if field == "id"));
        assert!(s.library().groups.is_empty());
    }

    #[test]
    fn import_bundle_empty_writes_nothing() {
        let (d, mut s) = store();
        assert_eq!(s.import_bundle(vec![], vec![]).unwrap(), 0);
        assert!(!d.path().join("connections.toml").exists());
    }

    #[test]
    fn import_bundle_into_read_only_library_fails() {
        let d = TempDir::new().unwrap();
        let (path, text) = newer_file(&d);
        let (mut s, _) = ConnectionStore::load(path.clone()).unwrap();
        assert!(matches!(
            s.import_bundle(vec![group("g")], vec![conn("a")]),
            Err(CoreError::ReadOnly)
        ));
        assert!(matches!(
            s.import_bundle(vec![], vec![]),
            Err(CoreError::ReadOnly)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}
