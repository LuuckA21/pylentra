use crate::error::CoreError;
use crate::keep::merged;
use crate::store::{LoadOutcome, atomic_write, load_versioned};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use ts_rs::TS;
use uuid::Uuid;

pub const SNIPPETS_VERSION: u32 = 2;
const MAX_NAME_CHARS: usize = 80;
const MAX_TEXT_BYTES: usize = 65_536;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
#[ts(export)]
pub struct Snippet {
    pub id: Uuid,
    pub name: String,
    pub text: String,
    #[serde(default)]
    pub run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection_id: Option<Uuid>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SnippetFile {
    pub version: u32,
    #[serde(default)]
    pub snippets: Vec<Snippet>,
}

impl Default for SnippetFile {
    fn default() -> Self {
        Self {
            version: SNIPPETS_VERSION,
            snippets: vec![],
        }
    }
}

impl Snippet {
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.name.trim().is_empty() {
            return Err(CoreError::invalid("name", "must not be empty"));
        }
        if self.name.chars().count() > MAX_NAME_CHARS {
            return Err(CoreError::invalid("name", "too long"));
        }
        if self.text.trim().is_empty() {
            return Err(CoreError::invalid("text", "must not be empty"));
        }
        if self.text.len() > MAX_TEXT_BYTES {
            return Err(CoreError::invalid("text", "too long"));
        }
        Ok(())
    }
}

pub struct SnippetStore {
    path: PathBuf,
    file: SnippetFile,
    raw: toml::Table,
    read_only: bool,
    /// The file could not be read: the list is empty, not the file's.
    unavailable: bool,
}

impl SnippetStore {
    pub fn load(path: PathBuf) -> Result<(Self, LoadOutcome), CoreError> {
        let (file, outcome, read_only, raw) = load_versioned(&path, SNIPPETS_VERSION)?;
        Ok((
            Self {
                path,
                file,
                raw,
                read_only,
                unavailable: false,
            },
            outcome,
        ))
    }

    /// An empty, read-only store for a file that could not be read, so the
    /// app still starts and never overwrites it.
    pub fn unavailable(path: PathBuf) -> Self {
        Self {
            path,
            file: SnippetFile::default(),
            raw: toml::Table::new(),
            read_only: true,
            unavailable: true,
        }
    }

    pub fn is_unavailable(&self) -> bool {
        self.unavailable
    }

    pub fn list(&self) -> &[Snippet] {
        &self.file.snippets
    }

    fn writable(&self) -> Result<(), CoreError> {
        if self.read_only {
            return Err(CoreError::ReadOnly);
        }
        Ok(())
    }

    /// Saves `candidate` and only then makes it the live list.
    fn commit(&mut self, candidate: Vec<Snippet>) -> Result<(), CoreError> {
        self.writable()?;
        let file = SnippetFile {
            version: SNIPPETS_VERSION,
            snippets: candidate,
        };
        let invalid = |e: toml::ser::Error| CoreError::invalid("snippets", e.to_string());
        let raw = merged(&file, &self.file, &self.raw).map_err(invalid)?;
        let text = toml::to_string_pretty(&raw).map_err(invalid)?;
        atomic_write(&self.path, &text)?;
        self.file = file;
        self.raw = raw;
        Ok(())
    }

    pub fn upsert(&mut self, s: Snippet) -> Result<(), CoreError> {
        self.writable()?;
        s.validate()?;
        let mut candidate = self.file.snippets.clone();
        match candidate.iter_mut().find(|x| x.id == s.id) {
            Some(slot) => *slot = s,
            None => candidate.push(s),
        }
        self.commit(candidate)
    }

    /// Adds `snippets` with a single write; any invalid one cancels them all.
    pub fn import(&mut self, snippets: Vec<Snippet>) -> Result<usize, CoreError> {
        self.writable()?;
        if snippets.is_empty() {
            return Ok(0);
        }
        let n = snippets.len();
        let mut candidate = self.file.snippets.clone();
        let mut seen: HashSet<Uuid> = candidate.iter().map(|x| x.id).collect();
        for s in snippets {
            s.validate()?;
            if !seen.insert(s.id) {
                return Err(CoreError::invalid("id", "already exists"));
            }
            candidate.push(s);
        }
        self.commit(candidate)?;
        Ok(n)
    }

    pub fn delete(&mut self, id: Uuid) -> Result<(), CoreError> {
        self.writable()?;
        let mut candidate = self.file.snippets.clone();
        candidate.retain(|s| s.id != id);
        if candidate.len() == self.file.snippets.len() {
            return Err(CoreError::NotFound {
                what: "snippet".into(),
            });
        }
        self.commit(candidate)
    }

    /// Drops the snippets tied to a deleted connection; writes only if any.
    pub fn remove_for_connection(&mut self, id: Uuid) -> Result<usize, CoreError> {
        self.writable()?;
        let mut candidate = self.file.snippets.clone();
        candidate.retain(|s| s.connection_id != Some(id));
        let removed = self.file.snippets.len() - candidate.len();
        if removed > 0 {
            self.commit(candidate)?;
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::LoadOutcome;
    use std::fs;
    use tempfile::TempDir;

    fn snip(name: &str, text: &str) -> Snippet {
        Snippet {
            id: Uuid::new_v4(),
            name: name.into(),
            text: text.into(),
            run: false,
            connection_id: None,
        }
    }

    fn store() -> (TempDir, SnippetStore) {
        let dir = TempDir::new().unwrap();
        let (s, outcome) = SnippetStore::load(dir.path().join("snippets.toml")).unwrap();
        assert_eq!(outcome, LoadOutcome::CreatedEmpty);
        (dir, s)
    }

    fn reload(d: &TempDir) -> SnippetStore {
        let (s, outcome) = SnippetStore::load(d.path().join("snippets.toml")).unwrap();
        assert_eq!(outcome, LoadOutcome::Ok);
        s
    }

    fn assert_invalid(r: Result<(), CoreError>, want: &str) {
        match r {
            Err(CoreError::InvalidInput { field, .. }) => assert_eq!(field, want),
            other => panic!("expected InvalidInput({want}), got {other:?}"),
        }
    }

    fn table(d: &TempDir) -> toml::Table {
        toml::from_str(&fs::read_to_string(d.path().join("snippets.toml")).unwrap()).unwrap()
    }

    fn with_future(d: &TempDir, id: Uuid) -> SnippetStore {
        fs::write(
            d.path().join("snippets.toml"),
            format!(
                "version = 1\nfuturo = \"x\"\n\n[[snippets]]\nid = \"{id}\"\nname = \"n\"\ntext = \"ls\"\nfuturo_s = 1\n"
            ),
        )
        .unwrap();
        reload(d)
    }

    #[test]
    fn unknown_fields_survive_a_roundtrip() {
        let d = TempDir::new().unwrap();
        let mut s = with_future(&d, Uuid::new_v4());
        s.upsert(snip("b", "pwd")).unwrap();
        let t = table(&d);
        assert_eq!(t["futuro"].as_str(), Some("x"));
        assert_eq!(t["snippets"][0]["futuro_s"].as_integer(), Some(1));
        assert_eq!(reload(&d).list(), s.list());
    }

    #[test]
    fn ui_save_keeps_unknown_fields() {
        let d = TempDir::new().unwrap();
        let id = Uuid::new_v4();
        let mut s = with_future(&d, id);
        let sn = Snippet {
            name: "renamed".into(),
            ..s.list()[0].clone()
        };
        s.upsert(sn).unwrap();
        let t = table(&d);
        assert_eq!(t["snippets"][0]["name"].as_str(), Some("renamed"));
        assert_eq!(t["snippets"][0]["futuro_s"].as_integer(), Some(1));
        assert_eq!(t["futuro"].as_str(), Some("x"));
    }

    #[test]
    fn repeated_id_keeps_its_own_unknown_fields() {
        let d = TempDir::new().unwrap();
        let (id, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let item = |conn: Uuid, n: u8| {
            format!(
                "[[snippets]]\nid = \"{id}\"\nname = \"n\"\ntext = \"ls\"\nconnection_id = \"{conn}\"\nfuturo_s = {n}\n"
            )
        };
        fs::write(
            d.path().join("snippets.toml"),
            format!("version = 1\n{}{}", item(a, 1), item(b, 2)),
        )
        .unwrap();
        reload(&d).remove_for_connection(a).unwrap();
        assert_eq!(table(&d)["snippets"][0]["futuro_s"].as_integer(), Some(2));
    }

    #[test]
    fn missing_file_is_empty() {
        let (_d, s) = store();
        assert!(s.list().is_empty());
    }

    #[test]
    fn upsert_then_reload_roundtrip() {
        let (d, mut s) = store();
        let mut a = snip("a", "ls");
        a.connection_id = Some(Uuid::new_v4());
        a.run = true;
        s.upsert(a).unwrap();
        s.upsert(snip("b", "pwd")).unwrap();
        assert_eq!(reload(&d).list(), s.list());
        assert_eq!(s.list().len(), 2);
    }

    #[test]
    fn multiline_text_survives() {
        let (d, mut s) = store();
        s.upsert(snip("m", "cd /srv\n  ls -la\n\"q\" \\ fine"))
            .unwrap();
        assert_eq!(
            reload(&d).list()[0].text,
            "cd /srv\n  ls -la\n\"q\" \\ fine"
        );
    }

    #[test]
    fn upsert_replaces_same_id() {
        let (_d, mut s) = store();
        let mut a = snip("a", "ls");
        s.upsert(a.clone()).unwrap();
        a.name = "renamed".into();
        s.upsert(a).unwrap();
        assert_eq!(s.list().len(), 1);
        assert_eq!(s.list()[0].name, "renamed");
    }

    #[test]
    fn validate_rejects() {
        assert_invalid(snip("  ", "ls").validate(), "name");
        assert_invalid(snip(&"é".repeat(81), "ls").validate(), "name");
        snip(&"é".repeat(80), "ls").validate().unwrap();
        assert_invalid(snip("n", "\n ").validate(), "text");
        assert_invalid(snip("n", &"x".repeat(65_537)).validate(), "text");
        snip("n", &"x".repeat(65_536)).validate().unwrap();
    }

    #[test]
    fn invalid_snippet_is_not_saved() {
        let (d, mut s) = store();
        assert_invalid(s.upsert(snip("", "ls")), "name");
        assert!(s.list().is_empty());
        assert!(!d.path().join("snippets.toml").exists());
    }

    #[test]
    fn corrupt_file_quarantined() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("snippets.toml");
        fs::write(&path, "not = [valid").unwrap();
        let (s, outcome) = SnippetStore::load(path).unwrap();
        let LoadOutcome::RecoveredFromCorrupt { backup } = outcome else {
            panic!("expected RecoveredFromCorrupt");
        };
        assert!(backup.exists());
        assert!(s.list().is_empty());
    }

    #[test]
    fn snippets_v1_is_rewritten_as_v2() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("snippets.toml");
        let id = Uuid::new_v4();
        let text =
            format!("version = 1\n\n[[snippets]]\nid = \"{id}\"\nname = \"n\"\ntext = \"ls\"\n");
        fs::write(&path, text).unwrap();
        let (mut s, outcome) = SnippetStore::load(path.clone()).unwrap();
        assert_eq!(outcome, LoadOutcome::Ok);
        s.upsert(snip("x", "y")).unwrap();
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .starts_with("version = 2")
        );
        assert_eq!(s.list().len(), 2);
    }

    #[test]
    fn newer_version_read_only() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("snippets.toml");
        let id = Uuid::new_v4();
        let text =
            format!("version = 3\n\n[[snippets]]\nid = \"{id}\"\nname = \"n\"\ntext = \"ls\"\n");
        fs::write(&path, &text).unwrap();
        let (mut s, outcome) = SnippetStore::load(path.clone()).unwrap();
        assert_eq!(outcome, LoadOutcome::ReadOnlyNewerVersion { found: 3 });
        assert_eq!(s.list().len(), 1);
        assert!(matches!(s.upsert(snip("x", "y")), Err(CoreError::ReadOnly)));
        assert!(matches!(s.delete(id), Err(CoreError::ReadOnly)));
        assert!(matches!(
            s.remove_for_connection(id),
            Err(CoreError::ReadOnly)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn remove_for_connection_only_that_connection() {
        let (d, mut s) = store();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut sa = snip("a", "1");
        sa.connection_id = Some(a);
        let mut sb = snip("b", "2");
        sb.connection_id = Some(b);
        let global = snip("g", "3");
        for x in [&sa, &sb, &global] {
            s.upsert(x.clone()).unwrap();
        }
        assert_eq!(s.remove_for_connection(a).unwrap(), 1);
        assert_eq!(s.list(), [sb.clone(), global.clone()]);
        assert_eq!(reload(&d).list(), [sb, global]);
    }

    #[test]
    fn remove_for_connection_without_matches_writes_nothing() {
        let (d, mut s) = store();
        assert_eq!(s.remove_for_connection(Uuid::new_v4()).unwrap(), 0);
        assert!(!d.path().join("snippets.toml").exists());
    }

    #[test]
    fn delete_unknown_is_not_found() {
        let (_d, mut s) = store();
        assert!(matches!(
            s.delete(Uuid::new_v4()),
            Err(CoreError::NotFound { what }) if what == "snippet"
        ));
    }

    #[test]
    fn delete_removes_and_persists() {
        let (d, mut s) = store();
        let a = snip("a", "1");
        s.upsert(a.clone()).unwrap();
        s.upsert(snip("b", "2")).unwrap();
        s.delete(a.id).unwrap();
        assert_eq!(reload(&d).list().len(), 1);
    }

    #[test]
    fn import_adds_and_writes_once() {
        let (d, mut s) = store();
        let old = snip("old", "1");
        s.upsert(old.clone()).unwrap();
        let (a, b) = (snip("a", "2"), snip("b", "3"));
        assert_eq!(s.import(vec![a.clone(), b.clone()]).unwrap(), 2);
        assert_eq!(s.list(), [old.clone(), a.clone(), b.clone()]);
        assert_eq!(reload(&d).list(), [old, a, b]);
    }

    #[test]
    fn import_with_one_invalid_snippet_changes_nothing() {
        let (d, mut s) = store();
        s.upsert(snip("old", "1")).unwrap();
        let path = d.path().join("snippets.toml");
        let before = fs::read_to_string(&path).unwrap();
        let r = s.import(vec![snip("ok", "1"), snip("", "2")]);
        assert_invalid(r.map(|_| ()), "name");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(s.list().len(), 1);
    }

    #[test]
    fn import_rejects_taken_and_repeated_ids() {
        let (d, mut s) = store();
        let a = snip("a", "1");
        s.upsert(a.clone()).unwrap();
        let before = fs::read_to_string(d.path().join("snippets.toml")).unwrap();
        assert_invalid(s.import(vec![a]).map(|_| ()), "id");
        let b = snip("b", "2");
        assert_invalid(s.import(vec![b.clone(), b]).map(|_| ()), "id");
        assert_eq!(
            fs::read_to_string(d.path().join("snippets.toml")).unwrap(),
            before
        );
    }

    #[test]
    fn import_empty_writes_nothing() {
        let (d, mut s) = store();
        assert_eq!(s.import(vec![]).unwrap(), 0);
        assert!(!d.path().join("snippets.toml").exists());
    }

    #[test]
    fn import_into_unavailable_or_read_only_store_fails() {
        let d = TempDir::new().unwrap();
        let path = d.path().join("snippets.toml");
        let mut s = SnippetStore::unavailable(path.clone());
        assert!(matches!(
            s.import(vec![snip("a", "1")]),
            Err(CoreError::ReadOnly)
        ));
        assert!(matches!(s.import(vec![]), Err(CoreError::ReadOnly)));
        assert!(!path.exists());
    }
}
