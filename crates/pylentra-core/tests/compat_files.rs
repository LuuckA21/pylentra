//! The compatibility promise, on files each released version really wrote
//! (`fixtures/compat/README.md`), and on files from a version that does not exist yet.

use pylentra_core::export;
use pylentra_core::known_hosts::{HostKeyStatus, KnownHosts};
use pylentra_core::model::ForwardRule;
use pylentra_core::snippets::SnippetStore;
use pylentra_core::store::{ConnectionStore, LoadOutcome, SettingsStore};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use toml::{Table, Value};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/compat")
}

fn copy_of(dir: &Path) -> TempDir {
    let tmp = TempDir::new().unwrap();
    for f in fs::read_dir(dir).unwrap() {
        let f = f.unwrap();
        fs::copy(f.path(), tmp.path().join(f.file_name())).unwrap();
    }
    tmp
}

fn read(path: &Path) -> Table {
    fs::read_to_string(path).unwrap().parse().unwrap()
}

/// Every value of `file` is in `loaded`, which may say more (defaults).
fn covers(file: &Value, loaded: &Value) -> bool {
    match (file, loaded) {
        (Value::Table(f), Value::Table(l)) => f
            .iter()
            .all(|(k, v)| l.get(k).is_some_and(|l| covers(v, l))),
        (Value::Array(f), Value::Array(l)) => {
            f.len() == l.len() && f.iter().zip(l).all(|(f, l)| covers(f, l))
        }
        (f, l) => f == l,
    }
}

#[track_caller]
fn assert_covers(file: &Table, loaded: Table, what: &Path) {
    assert!(
        covers(&file.clone().into(), &loaded.clone().into()),
        "{}\nfile: {file:#?}\nloaded: {loaded:#?}",
        what.display()
    );
}

/// The files of one folder, as raw tables; `snippets` is missing before 0.3.0.
struct Files {
    connections: Table,
    snippets: Option<Table>,
    settings: Table,
}

impl Files {
    fn read(dir: &Path) -> Self {
        let snippets = dir.join("snippets.toml");
        Self {
            connections: read(&dir.join("connections.toml")),
            snippets: snippets.exists().then(|| read(&snippets)),
            settings: read(&dir.join("settings.toml")),
        }
    }
}

struct Stores {
    connections: ConnectionStore,
    snippets: Option<SnippetStore>,
    settings: SettingsStore,
}

fn load(dir: &Path) -> Stores {
    let (connections, outcome) = ConnectionStore::load(dir.join("connections.toml")).unwrap();
    assert_eq!(outcome, LoadOutcome::Ok, "{}", dir.display());
    let snippets = dir.join("snippets.toml");
    let snippets = snippets.exists().then(|| {
        let (store, outcome) = SnippetStore::load(snippets).unwrap();
        assert_eq!(outcome, LoadOutcome::Ok, "{}", dir.display());
        store
    });
    let (settings, outcome) = SettingsStore::load(dir.join("settings.toml"));
    assert_eq!(outcome, LoadOutcome::Ok, "{}", dir.display());
    Stores {
        connections,
        snippets,
        settings,
    }
}

/// One edit per store, mirrored in `expected`.
fn edit(dir: &Path, expected: &mut Files) {
    let mut stores = load(dir);

    let mut c = stores.connections.library().connections[0].clone();
    c.name = "edited".into();
    // Changes a forward that may hold unknown keys, so they have to be merged, not copied.
    let ForwardRule::Local { auto_start, .. } = &mut c.forwards[0] else {
        panic!("the first forward is Local");
    };
    *auto_start = false;
    stores.connections.upsert_connection(c).unwrap();
    expected.connections["connections"][0]["name"] = "edited".into();
    expected.connections["connections"][0]["forwards"][0]["auto_start"] = false.into();
    expected.connections["version"] = 4.into();

    if let (Some(store), Some(file)) = (&mut stores.snippets, &mut expected.snippets) {
        let mut s = store.list()[0].clone();
        s.name = "edited".into();
        store.upsert(s).unwrap();
        file["snippets"][0]["name"] = "edited".into();
        file["version"] = 2.into();
    }

    let mut s = stores.settings.get().clone();
    s.font_size = 20;
    stores.settings.save(s).unwrap();
    expected.settings["font_size"] = 20.into();
}

/// Everything in `expected` is what the app reads from `dir`.
fn assert_loads_as(dir: &Path, expected: &Files) {
    let stores = load(dir);
    let library = Table::try_from(stores.connections.library()).unwrap();
    assert_covers(&expected.connections, library, dir);
    if let (Some(store), Some(file)) = (&stores.snippets, &expected.snippets) {
        let list = Value::try_from(store.list()).unwrap();
        // The store does not expose the file's version.
        assert_covers(
            &only(file, "snippets"),
            Table::from_iter([("snippets".into(), list)]),
            dir,
        );
    }
    let settings = Table::try_from(stores.settings.get()).unwrap();
    assert_covers(&expected.settings, settings, dir);
}

fn only(table: &Table, key: &str) -> Table {
    Table::from_iter([(key.to_owned(), table[key].clone())])
}

fn assert_known_hosts(path: PathBuf) {
    let text = fs::read_to_string(&path).unwrap();
    let hosts = KnownHosts::new(path, None);
    let mut ports = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let mut fields = line.split_whitespace();
        let name = fields.next().unwrap();
        let (host, port) = match name.strip_prefix('[') {
            Some(rest) => {
                let (host, port) = rest.split_once("]:").unwrap();
                (host, port.parse().unwrap())
            }
            None => (name, 22),
        };
        let key = russh::keys::parse_public_key_base64(fields.nth(1).unwrap()).unwrap();
        assert_eq!(hosts.check(host, port, &key).unwrap(), HostKeyStatus::Known);
        ports.push(port);
    }
    assert_eq!(ports, [22, 2222]);
}

#[test]
fn every_released_version_opens_without_loss() {
    let dirs: Vec<PathBuf> = fs::read_dir(fixtures())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir() && !p.ends_with("future"))
        .collect();
    assert_eq!(dirs.len(), 17, "one folder per released tag");
    let (mut with_snippets, mut with_export) = (0, 0);
    for dir in dirs {
        let tmp = copy_of(&dir);
        let mut expected = Files::read(tmp.path());
        with_snippets += usize::from(expected.snippets.is_some());
        assert_loads_as(tmp.path(), &expected);
        edit(tmp.path(), &mut expected);
        assert_loads_as(tmp.path(), &expected);
        // The saved files themselves, too.
        let saved = Files::read(tmp.path());
        assert_covers(&expected.connections, saved.connections, &dir);
        assert_covers(&expected.settings, saved.settings, &dir);
        if let Some(file) = &expected.snippets {
            assert_covers(file, saved.snippets.unwrap(), &dir);
        }

        let export = tmp.path().join("export.toml");
        if export.exists() {
            with_export += 1;
            let parsed = export::parse(&fs::read_to_string(&export).unwrap()).unwrap();
            assert_covers(&read(&export), Table::try_from(parsed).unwrap(), &dir);
        }
        assert_known_hosts(tmp.path().join("known_hosts"));
    }
    // Snippets since 0.3.0, export since 0.6.0.
    assert_eq!((with_snippets, with_export), (12, 7));
}

#[test]
fn a_newer_file_keeps_everything() {
    let tmp = copy_of(&fixtures().join("future"));
    let mut expected = Files::read(tmp.path());
    edit(tmp.path(), &mut expected);
    let saved = Files::read(tmp.path());
    assert_eq!(saved.connections, expected.connections);
    assert_eq!(saved.snippets, expected.snippets);
    assert_eq!(saved.settings, expected.settings);
}

/// Every name a release has written. A renamed one would silently reset the setting.
#[test]
fn every_released_settings_name_still_loads() {
    let released: [(&str, &[&str]); 3] = [
        ("theme", &["System", "Light", "Dark"]),
        (
            "terminal_theme",
            &[
                "app",
                "dracula",
                "nord",
                "solarized_dark",
                "solarized_light",
            ],
        ),
        ("cursor_style", &["block", "bar", "underline"]),
    ];
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("settings.toml");
    for (key, names) in released {
        for name in names {
            fs::write(&path, format!("{key} = \"{name}\"\n")).unwrap();
            let (store, outcome) = SettingsStore::load(path.clone());
            assert_eq!(outcome, LoadOutcome::Ok);
            // A default that was renamed reads back under its new name.
            let loaded = Table::try_from(store.get()).unwrap();
            assert_eq!(loaded[key].as_str(), Some(*name), "{key}");
        }
    }
}
