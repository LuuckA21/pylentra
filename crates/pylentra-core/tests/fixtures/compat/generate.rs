//! Writes one released version's files. `generate.sh` compiles this against that version.

use pylentra_core::known_hosts::KnownHosts;
use pylentra_core::model::{Connection, ForwardRule, Group, Settings};
use pylentra_core::store::{ConnectionStore, SettingsStore};
use std::path::PathBuf;

/// A public key made for these fixtures; its private half was never stored.
const HOST_KEY: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIFUqv4wxh8kpzQ2uQQ/NW/Ugz/yNftxB/K++6GQktohM";

const GROUPS: [&str; 2] = [
    r#"id = "00000000-0000-4000-8000-000000000101"
name = "Lab"
color = "red""#,
    r#"id = "00000000-0000-4000-8000-000000000102"
name = "Office"
color = "teal""#,
];

/// Jump hosts come before the connections that use them.
const CONNECTIONS: [&str; 8] = [
    r#"id = "00000000-0000-4000-8000-000000000001"
name = "password"
group_id = "00000000-0000-4000-8000-000000000101"
host = "one.example.com"
port = 22
username = "alice"
auth = { type = "Password", save = true }
color = "red"
icon = "server"
notes = "first hop"
forwards = [
    { type = "Local", bind_host = "127.0.0.1", bind_port = 8080, dest_host = "db.example.com", dest_port = 5432, auto_start = true },
    { type = "Remote", bind_port = 9000, dest_host = "localhost", dest_port = 3000, auto_start = false },
    { type = "Dynamic", bind_host = "127.0.0.1", bind_port = 1080, auto_start = true },
]"#,
    r#"id = "00000000-0000-4000-8000-000000000002"
name = "key"
group_id = "00000000-0000-4000-8000-000000000101"
host = "two.example.com"
port = 2222
username = "bob"
auth = { type = "Key", path = "~/.ssh/id_ed25519", save_passphrase = true }
jump_via = "00000000-0000-4000-8000-000000000001"
color = "orange"
icon = "database"
notes = "line one\nline \"two\" \u00e8""#,
    r#"id = "00000000-0000-4000-8000-000000000003"
name = "agent"
group_id = "00000000-0000-4000-8000-000000000102"
host = "three.example.com"
username = "carol"
auth = { type = "Agent" }
jump_via = "00000000-0000-4000-8000-000000000002"
color = "amber"
icon = "web"
notes = "end of the chain""#,
    r#"id = "00000000-0000-4000-8000-000000000004"
name = "auto"
group_id = "00000000-0000-4000-8000-000000000102"
host = "four.example.com"
username = "dave"
auth = { type = "Auto" }
color = "green"
icon = "nas""#,
    r#"id = "00000000-0000-4000-8000-000000000005"
name = "five"
host = "five.example.com"
username = "erin"
auth = { type = "Password", save = false }
color = "teal"
icon = "raspberry""#,
    r#"id = "00000000-0000-4000-8000-000000000006"
name = "six"
host = "192.0.2.6"
username = "erin"
auth = { type = "Agent" }
color = "blue"
icon = "cloud""#,
    r#"id = "00000000-0000-4000-8000-000000000007"
name = "seven"
host = "2001:db8::7"
username = "erin"
auth = { type = "Agent" }
color = "violet"
icon = "container""#,
    r#"id = "00000000-0000-4000-8000-000000000008"
name = "eight"
host = "eight.example.com"
username = "erin"
auth = { type = "Agent" }
color = "gray"
icon = "terminal""#,
];

const SETTINGS: &str = r#"theme = "Dark"
font_family = "Fira Code"
font_size = 18
language = "it"
terminal_theme = "nord"
cursor_style = "bar"
cursor_blink = false
scrollback = 5000
copy_on_select = true
default_user = "alice"
default_port = 2222
connect_timeout_secs = 45
keepalive_secs = 60
auto_reconnect = true
confirm_close_active = false
check_updates = false
sftp_show_hidden = true
sftp_panel_width = 0.25"#;

#[cfg(has_snippets)]
const SNIPPETS: [&str; 2] = [
    r#"id = "00000000-0000-4000-8000-000000000201"
name = "uptime"
text = "uptime\ndf -h"
run = true"#,
    r#"id = "00000000-0000-4000-8000-000000000202"
name = "logs"
text = "journalctl -f"
run = true
connection_id = "00000000-0000-4000-8000-000000000001""#,
];

fn table(text: &str) -> toml::Table {
    toml::from_str(text).unwrap()
}

/// `None` if this version refuses the auth type; forwards it refuses are left out.
fn connection(text: &str) -> Option<Connection> {
    let mut t = table(text);
    if let Some(toml::Value::Array(forwards)) = t.get_mut("forwards") {
        forwards.retain(|f| f.clone().try_into::<ForwardRule>().is_ok());
    }
    toml::Value::Table(t)
        .try_into()
        .map_err(|e| eprintln!("skipped: {e}"))
        .ok()
}

fn main() {
    let out = PathBuf::from(std::env::args_os().nth(1).expect("output folder"));

    let (mut store, _) = ConnectionStore::load(out.join("connections.toml")).unwrap();
    for g in GROUPS {
        #[allow(unused_mut)]
        let mut g: Group = toml::from_str(g).unwrap();
        #[cfg(has_extra)]
        g.extra.clear();
        store.upsert_group(g).unwrap();
    }
    for c in CONNECTIONS {
        #[allow(unused_mut)]
        if let Some(mut c) = connection(c) {
            #[cfg(has_extra)]
            c.extra.clear();
            store.upsert_connection(c).unwrap();
        }
    }

    #[allow(unused_mut)]
    let mut settings: Settings = toml::from_str(SETTINGS).unwrap();
    // A key newer than this version would otherwise be written back as unknown data.
    #[cfg(has_extra)]
    settings.extra.clear();
    let (mut settings_store, _) = SettingsStore::load(out.join("settings.toml"));
    settings_store.save(settings).unwrap();

    #[cfg(has_snippets)]
    let snippets = {
        use pylentra_core::snippets::SnippetStore;
        let (mut s, _) = SnippetStore::load(out.join("snippets.toml")).unwrap();
        for text in SNIPPETS {
            s.upsert(toml::from_str(text).unwrap()).unwrap();
        }
        s.list().to_vec()
    };

    #[cfg(has_export)]
    {
        let text =
            pylentra_core::export::export(store.library(), &snippets, "2026-01-01T00:00:00Z")
                .unwrap();
        // Since 0.11.0 it also counts what it left out.
        #[cfg(export_counts)]
        let text = text.0;
        std::fs::write(out.join("export.toml"), text).unwrap();
    }

    let key = russh::keys::parse_public_key_base64(HOST_KEY).unwrap();
    let hosts = KnownHosts::new(out.join("known_hosts"), None);
    hosts.learn("one.example.com", 22, &key).unwrap();
    hosts.learn("two.example.com", 2222, &key).unwrap();
}
