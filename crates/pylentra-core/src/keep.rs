//! Saving must not drop what this version does not understand in a file. Each store keeps
//! the raw table it loaded and merges it three ways with the live and the new data.

use serde::Serialize;
use std::cmp::Reverse;
use toml::{Table, Value};

/// What to write when `live` becomes `new` and `live` was read from `raw`.
///
/// Invariant: the live data always equals the parsed `raw`, so re-serializing it gives a
/// base whose arrays line up with `raw` index by index.
pub(crate) fn merged<T: Serialize>(
    new: &T,
    live: &T,
    raw: &Table,
) -> Result<Table, toml::ser::Error> {
    let ours = Table::try_from(new)?;
    // No file yet: everything is written, a `version` equal to the default's included.
    if raw.is_empty() {
        return Ok(ours);
    }
    let base = Table::try_from(live)?;
    Ok(if ours == base {
        raw.clone()
    } else {
        keep_table(ours, &base, raw)
    })
}

/// `ours`, with `raw` wherever it did not change from `base` and with what only `raw` has.
pub(crate) fn keep_unknown(ours: Value, base: &Value, raw: &Value) -> Value {
    if &ours == base {
        return raw.clone();
    }
    match (ours, base, raw) {
        // Another `type` is another thing: it takes nothing from the old one.
        (Value::Table(o), Value::Table(b), Value::Table(r)) if o.get("type") == b.get("type") => {
            Value::Table(keep_table(o, b, r))
        }
        (Value::Array(o), Value::Array(b), Value::Array(r)) if b.len() == r.len() => {
            Value::Array(keep_items(o, b, r))
        }
        (o, _, _) => o,
    }
}

fn keep_table(ours: Table, base: &Table, raw: &Table) -> Table {
    let mut out: Table = ours
        .into_iter()
        .map(|(k, v)| {
            let v = match (base.get(&k), raw.get(&k)) {
                (Some(b), Some(r)) => keep_unknown(v, b, r),
                _ => v,
            };
            (k, v)
        })
        .collect();
    for (k, v) in raw {
        if !base.contains_key(k) && !out.contains_key(k) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// Which base item the new one at a place comes from.
type Pick<'a> = dyn Fn(usize, &Value, &[bool]) -> Option<usize> + 'a;

// shortcut: without an `id`, a new rule may take a removed one's unknown keys, and an edited
// one may lose its own or get another's when one is also added or removed in the same save;
// only an identity in the file would fix it.

fn keep_items(ours: Vec<Value>, base: &[Value], raw: &[Value]) -> Vec<Value> {
    // The form only appends, so with no fewer items the old places mostly line up.
    let not_shorter = ours.len() >= base.len();
    let mut used = vec![false; base.len()];
    let mut from: Vec<Option<usize>> = vec![None; ours.len()];
    // Each pass covers every item before the next, so a weaker match never takes a stronger one.
    let mut pass = |pick: &Pick| {
        for (place, (o, from)) in ours.iter().zip(&mut from).enumerate() {
            if from.is_none()
                && let Some(i) = pick(place, o, &used)
            {
                *from = Some(i);
                used[i] = true;
            }
        }
    };
    pass(&|_, o, used| (0..base.len()).find(|&i| !used[i] && base[i] == *o));
    pass(&|_, o, used| {
        let id = o.get("id")?;
        (0..base.len()).find(|&i| !used[i] && base[i].get("id") == Some(id))
    });
    pass(&|_, o, used| closest(o, base, used));
    pass(&|place, o, used| {
        (o.get("id").is_none() && not_shorter && used.get(place) == Some(&false)).then_some(place)
    });
    ours.into_iter()
        .zip(from)
        .map(|(o, from)| match from {
            Some(i) => keep_unknown(o, &base[i], &raw[i]),
            None => o,
        })
        .collect()
}

/// For an item without `id`: the unused one of its `type` sharing the most fields, the
/// earliest on a tie, if they are more than half.
fn closest(o: &Value, base: &[Value], used: &[bool]) -> Option<usize> {
    let o = o.as_table().filter(|o| !o.contains_key("id"))?;
    let fields = || o.iter().filter(|(k, _)| *k != "type");
    (0..base.len())
        .filter(|&i| !used[i] && base[i].get("type") == o.get("type"))
        .map(|i| {
            let same = fields().filter(|(k, v)| base[i].get(k.as_str()) == Some(*v));
            (same.count(), i)
        })
        .filter(|&(same, _)| same * 2 > fields().count())
        .max_by_key(|&(same, i)| (same, Reverse(i)))
        .map(|(_, i)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMethod, ForwardRule, TagColor};
    use crate::store::Library;
    use uuid::Uuid;

    /// Loads `raw`, applies `edit` to what this version reads and returns the saved table.
    fn save(raw: &str, edit: impl FnOnce(&mut Library)) -> Table {
        let raw: Table = raw.parse().unwrap();
        let live: Library = raw.clone().try_into().unwrap();
        let mut new = live.clone();
        edit(&mut new);
        merged(&new, &live, &raw).unwrap()
    }

    fn conn(id: u128, name: &str, rest: &str) -> String {
        format!(
            "[[connections]]\nid = \"{}\"\nname = \"{name}\"\nhost = \"h\"\nusername = \"u\"\n{rest}\n",
            Uuid::from_u128(id)
        )
    }

    fn file(conns: &[String]) -> String {
        format!("version = 3\n{}", conns.concat())
    }

    const AGENT: &str = "auth = { type = \"Agent\" }\n";

    #[test]
    fn untouched_value_is_raw() {
        let rest = format!("color = \"pink\"\nfuture = 1\n{AGENT}");
        let raw = file(&[conn(1, "a", &rest)]);
        assert_eq!(save(&raw, |_| {}), raw.parse::<Table>().unwrap());
    }

    #[test]
    fn changed_value_wins() {
        let rest = format!("future = 1\n{AGENT}");
        let out = save(&file(&[conn(1, "a", &rest)]), |l| {
            l.connections[0].name = "b".into();
        });
        let c = &out["connections"][0];
        assert_eq!(c["name"].as_str(), Some("b"));
        assert_eq!(c["future"].as_integer(), Some(1));
    }

    #[test]
    fn cleared_value_goes() {
        let rest = format!("notes = \"n\"\n{AGENT}");
        let out = save(&file(&[conn(1, "a", &rest)]), |l| {
            l.connections[0].notes = None;
        });
        assert!(out["connections"][0].get("notes").is_none());
    }

    #[test]
    fn new_color_replaces_unknown() {
        let rest = format!("color = \"pink\"\n{AGENT}");
        let out = save(&file(&[conn(1, "a", &rest)]), |l| {
            l.connections[0].color = Some(TagColor::Red);
        });
        assert_eq!(out["connections"][0]["color"].as_str(), Some("red"));
    }

    #[test]
    fn other_type_takes_nothing() {
        let rest = "auth = { type = \"Key\", path = \"k\", save_passphrase = false, hint = 1 }";
        let out = save(&file(&[conn(1, "a", rest)]), |l| {
            l.connections[0].auth = AuthMethod::Password { save: true };
        });
        let auth: Table = "type = \"Password\"\nsave = true".parse().unwrap();
        assert_eq!(out["connections"][0]["auth"], Value::Table(auth));
    }

    fn future(t: &Table, i: usize) -> Option<i64> {
        t["connections"][i].get("future")?.as_integer()
    }

    #[test]
    fn items_follow_their_id() {
        let raw = file(&[
            conn(1, "a", &format!("future = 1\n{AGENT}")),
            conn(2, "b", &format!("future = 2\n{AGENT}")),
            conn(3, "c", &format!("future = 3\n{AGENT}")),
        ]);
        let out = save(&raw, |l| {
            l.connections.remove(2);
            l.connections.swap(0, 1);
            l.connections[0].name = "renamed".into();
            let mut added = l.connections[0].clone();
            added.id = Uuid::from_u128(4);
            l.connections.push(added);
        });
        assert_eq!(out["connections"].as_array().unwrap().len(), 3);
        assert_eq!(
            [future(&out, 0), future(&out, 1), future(&out, 2)],
            [Some(2), Some(1), None]
        );
    }

    #[test]
    fn repeated_ids_keep_their_own() {
        let raw = file(&[
            conn(1, "a", &format!("future = 1\n{AGENT}")),
            conn(1, "b", &format!("future = 2\n{AGENT}")),
        ]);
        let out = save(&raw, |l| l.connections[0].name = "renamed".into());
        assert_eq!([future(&out, 0), future(&out, 1)], [Some(1), Some(2)]);
    }

    fn forwards() -> String {
        let rule = |port, hint| {
            format!(
                "[[connections.forwards]]\ntype = \"Dynamic\"\nbind_host = \"::1\"\nbind_port = {port}\nauto_start = false\nhint = {hint}\n"
            )
        };
        file(&[conn(
            1,
            "a",
            &(AGENT.to_string() + &rule(1, 1) + &rule(2, 2)),
        )])
    }

    fn port(rule: &mut ForwardRule, port: u16) {
        let ForwardRule::Dynamic { bind_port, .. } = rule else {
            panic!("not Dynamic");
        };
        *bind_port = port;
    }

    fn hints(t: &Table) -> Vec<Option<i64>> {
        let rules = t["connections"][0]["forwards"].as_array().unwrap();
        rules
            .iter()
            .map(|r| r.get("hint").and_then(Value::as_integer))
            .collect()
    }

    #[test]
    fn forwards_match_by_value_then_place() {
        let edited = save(&forwards(), |l| port(&mut l.connections[0].forwards[0], 9));
        assert_eq!(hints(&edited), [Some(1), Some(2)]);
        let removed = save(&forwards(), |l| {
            l.connections[0].forwards.remove(0);
        });
        assert_eq!(hints(&removed), [Some(2)]);
        // The new first rule must not take the place of the one that moved down.
        let moved = save(&distinct(2), |l| {
            let rules = &mut l.connections[0].forwards;
            rules[1] = rules[0].clone();
            rules[0] = new_rule();
        });
        assert_eq!(hints(&moved), [None, Some(1)]);
    }

    /// Forwards unlike each other: rule `n` has host `::n`, port `n` and `hint = n`.
    fn distinct(count: u16) -> String {
        let rules: String = (1..=count)
            .map(|n| {
                format!(
                    "[[connections.forwards]]\ntype = \"Dynamic\"\nbind_host = \"::{n}\"\nbind_port = {n}\nauto_start = false\nhint = {n}\n"
                )
            })
            .collect();
        file(&[conn(1, "a", &(AGENT.to_string() + &rules))])
    }

    fn new_rule() -> ForwardRule {
        ForwardRule::Dynamic {
            bind_host: "::9".into(),
            bind_port: 9,
            auto_start: false,
        }
    }

    fn forwards_after(count: u16, edit: impl FnOnce(&mut Vec<ForwardRule>)) -> Vec<Option<i64>> {
        hints(&save(&distinct(count), |l| {
            edit(&mut l.connections[0].forwards);
        }))
    }

    #[test]
    fn edited_forward_survives_an_addition() {
        let got = forwards_after(2, |f| {
            port(&mut f[0], 7);
            f.push(new_rule());
        });
        assert_eq!(got, [Some(1), Some(2), None]);
    }

    #[test]
    fn mostly_edited_forward_survives_an_addition() {
        let got = forwards_after(1, |f| {
            let ForwardRule::Dynamic {
                bind_port,
                auto_start,
                ..
            } = &mut f[0]
            else {
                panic!("not Dynamic");
            };
            (*bind_port, *auto_start) = (7, true);
            f.push(ForwardRule::Local {
                bind_host: "127.0.0.1".into(),
                bind_port: 8080,
                dest_host: "d".into(),
                dest_port: 80,
                auto_start: false,
            });
        });
        assert_eq!(got, [Some(1), None]);
    }

    #[test]
    fn edited_forward_survives_a_removal_after_it() {
        let got = forwards_after(2, |f| {
            port(&mut f[0], 7);
            f.remove(1);
        });
        assert_eq!(got, [Some(1)]);
    }

    #[test]
    fn edited_forward_survives_a_removal_before_it() {
        let got = forwards_after(2, |f| {
            f.remove(0);
            port(&mut f[0], 7);
        });
        assert_eq!(got, [Some(2)]);
    }

    #[test]
    fn edited_forward_keeps_its_own_after_removal_and_addition() {
        let got = forwards_after(2, |f| {
            f.remove(0);
            port(&mut f[0], 7);
            f.push(new_rule());
        });
        assert_eq!(got, [Some(2), None]);
    }

    #[test]
    fn forward_with_every_field_changed_stays_in_its_place() {
        let got = forwards_after(1, |f| {
            f[0] = new_rule();
            let ForwardRule::Dynamic { auto_start, .. } = &mut f[0] else {
                panic!("not Dynamic");
            };
            *auto_start = true;
        });
        assert_eq!(got, [Some(1)]);
    }

    #[test]
    fn changed_key_path_keeps_the_rest_of_the_key() {
        let rest = "auth = { type = \"Key\", path = \"k\", save_passphrase = false, hint = 1 }";
        let out = save(&file(&[conn(1, "a", rest)]), |l| {
            l.connections[0].auth = AuthMethod::Key {
                path: "other".into(),
                save_passphrase: false,
            };
        });
        let auth = &out["connections"][0]["auth"];
        assert_eq!(auth["path"].as_str(), Some("other"));
        assert_eq!(auth["hint"].as_integer(), Some(1));
    }

    #[test]
    fn dates_and_nan_survive() {
        let rest = format!("seen = 2026-01-02T03:04:05Z\nratio = nan\n{AGENT}");
        let out = save(&file(&[conn(1, "a", &rest)]), |l| {
            l.connections[0].name = "b".into();
        });
        let c = &out["connections"][0];
        assert_eq!(c["seen"].to_string(), "2026-01-02T03:04:05Z");
        assert!(c["ratio"].as_float().unwrap().is_nan());
        let text = toml::to_string_pretty(&out).unwrap();
        assert!(text.contains("2026-01-02T03:04:05Z") && text.contains("ratio = nan"));
    }

    #[test]
    fn missing_keys_are_written() {
        let new = Library::default();
        let out = merged(&new, &new, &Table::new()).unwrap();
        assert_eq!(out["version"].as_integer(), Some(i64::from(new.version)));
    }
}
