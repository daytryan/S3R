//! Generic SDK replication. Only validated data from matching local packages is applied.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub(super) enum Payload {
    Cube {
        key: String,
        position: [f32; 3],
        size: [f32; 3],
        color: [f32; 3],
    },
    State {
        key: String,
        value: Value,
    },
    Tune {
        key: String,
        values: BTreeMap<String, Value>,
    },
    Car {
        key: String,
        state: vehicles::network::Car,
    },
}
use serde_json::Value;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    owner: String,
    fingerprint: u64,
    payload: Payload,
}
#[derive(Resource, Default)]
pub(crate) struct ModSync {
    local: BTreeMap<(String, String), Payload>,
    published: BTreeSet<String>,
    remote: BTreeMap<(u64, String), (u32, String, String)>,
    states: BTreeMap<String, BTreeMap<String, BTreeMap<String, Value>>>,
    /// Reduce Flashing (Q6): each remote cube's first colour, kept while it lives.
    colours: BTreeMap<(u64, String), [f32; 3]>,
    identity: u64,
    elapsed: f32,
    /// The peer the next pass starts reading at (`admit`).
    start: u64,
    pub status: String,
}
pub(super) fn install(app: &mut App) {
    app.init_resource::<ModSync>()
        .add_systems(Update, synchronize.after(vehicles::present));
}
pub(super) fn snapshot(world: &World) -> Value {
    let (active, id, host) = world
        .get_resource::<crate::multiplayer::Multiplayer>()
        .map_or((false, 0, true), |n| n.mod_identity());
    let sync = world.resource::<ModSync>();
    json!({"active":active,"local_id":id.to_string(),"is_host":host,"states":sync.states,"status":sync.status})
}
fn wire_key(owner: &str, key: &str) -> String {
    format!(
        "{:016x}",
        skate_net::hash(format!("{owner}/{key}").as_bytes())
    )
}
pub(super) fn record(world: &mut World, owner: &str, command: &Command) -> Result<(), String> {
    // Remote descriptors are installed directly and never pass back into this path.
    let mut sync = world.resource_mut::<ModSync>();
    let entry = match command {
        Command::Cube {
            key,
            position,
            size,
            color,
        } => Some((
            format!("cube/{key}"),
            Payload::Cube {
                key: key.clone(),
                position: *position,
                size: *size,
                color: *color,
            },
        )),
        Command::Remove { key } | Command::Overlay { key, .. } => {
            sync.local.remove(&(owner.into(), format!("cube/{key}")));
            None
        }
        Command::VehicleRemove { key } => {
            sync.local.remove(&(owner.into(), format!("tune/{key}")));
            None
        }
        Command::NetworkState { key, value } => Some((
            format!("state/{key}"),
            Payload::State {
                key: key.clone(),
                value: value.clone(),
            },
        )),
        Command::VehicleTune { key, tuning } => {
            let slot = (owner.into(), format!("tune/{key}"));
            let mut values = match sync.local.get(&slot) {
                Some(Payload::Tune { values, .. }) => values.clone(),
                _ => BTreeMap::new(),
            };
            if let Value::Object(fields) =
                serde_json::to_value(tuning).map_err(|e| e.to_string())?
            {
                values.extend(fields.into_iter().filter(|(_, v)| !v.is_null()));
            }
            Some((
                slot.1,
                Payload::Tune {
                    key: key.clone(),
                    values,
                },
            ))
        }
        _ => None,
    };
    if let Some((key, value)) = entry {
        if sync.local.len() >= 128 && !sync.local.contains_key(&(owner.into(), key.clone())) {
            return Err("128 shared mod records maximum".into());
        }
        sync.local.insert((owner.into(), key), value);
    }
    Ok(())
}
fn synchronize(world: &mut World) {
    let dt = world.resource::<Time<Real>>().delta_secs();
    world.resource_scope(|world, mut sync: Mut<ModSync>| {
        sync.elapsed += dt;
        if sync.elapsed < 0.05 {
            return;
        }
        sync.elapsed = 0.;
        let (_, identity, _) = world
            .resource::<crate::multiplayer::Multiplayer>()
            .mod_identity();
        if identity != sync.identity {
            sync.published.clear();
            sync.identity = identity;
        }
        let packages: BTreeMap<_, _> = world
            .resource::<Mods>()
            .manager
            .packages
            .iter()
            .filter(|(_, p)| p.running())
            .map(|(id, p)| (id.clone(), (p.content_fingerprint(), p.root.clone())))
            .collect();
        sync.local
            .retain(|(owner, _), _| packages.contains_key(owner));
        let mut outgoing = sync.local.clone();
        for (owner, key, state) in vehicles::network::capture(world) {
            outgoing.insert((owner, format!("car/{key}")), Payload::Car { key, state });
        }
        let mut published = BTreeSet::new();
        let mut failures = 0;
        sync.states.clear();
        for ((owner, key), payload) in outgoing {
            let Some((fingerprint, _)) = packages.get(&owner) else {
                continue;
            };
            if let Payload::State { key, value } = &payload {
                if !value.is_null() {
                    sync.states
                        .entry(owner.clone())
                        .or_default()
                        .entry(identity.to_string())
                        .or_default()
                        .insert(key.clone(), value.clone());
                }
            }
            let key = wire_key(&owner, &key);
            let bytes = serde_json::to_vec(&Record {
                owner,
                fingerprint: *fingerprint,
                payload,
            })
            .unwrap();
            if identity != 0
                && !world
                    .resource_mut::<crate::multiplayer::Multiplayer>()
                    .publish_mod(&key, bytes)
            {
                failures += 1;
            }
            published.insert(key);
        }
        for key in sync.published.difference(&published) {
            world
                .resource_mut::<crate::multiplayer::Multiplayer>()
                .publish_mod(key, vec![]);
        }
        sync.published = published;
        let records = world
            .resource::<crate::multiplayer::Multiplayer>()
            .mod_records();
        let mut seen = BTreeSet::new();
        let mut mismatches = BTreeSet::new();
        let reduce_flashing = world.get_resource::<crate::graphics_menu::Menu>().is_some_and(|m| m.reduce_flashing());
        for (peer, wire, seq, bytes) in admit(records, crate::player_list::ghost, &mut seen, &mut sync.start) {
            let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
                continue;
            };
            let Some((fingerprint, root)) = packages
                .get(&record.owner)
                .filter(|(f, _)| *f == record.fingerprint)
            else {
                // Q9: invalid owners are one unnamed entry, not ~1 KB each.
                mismatches.insert(if skate_mods::valid_id(&record.owner) { record.owner } else { String::new() });
                continue;
            };
            let _ = fingerprint;
            if !named(&wire, &record.owner, &record.payload) {
                continue;
            }
            let remote_owner = format!("@{peer}:{}", record.owner);
            let record_id = (peer, wire.clone());
            let changed = sync
                .remote
                .get(&record_id)
                .is_none_or(|(old, _, _)| *old != seq);
            let mut object_key = String::new();
            let result = match record.payload {
                Payload::State { key, value } => {
                    if !take_state(&mut sync.states, &record.owner, peer, key, value) {
                        continue;
                    }
                    Ok(())
                }
                Payload::Cube {
                    key,
                    position,
                    size,
                    color,
                } => {
                    object_key = format!("cube/{key}");
                    let c = Command::Cube {
                        key: key.clone(),
                        position,
                        size,
                        color,
                    };
                    if !remote_cube(&c) {
                        continue;
                    }
                    let color = steady(&mut sync.colours, &record_id, color, reduce_flashing);
                    let c = Command::Cube { key, position, size, color };
                    if changed {
                        world.resource_scope(|world, mut mods: Mut<Mods>| {
                            super::apply_one(world, &mut mods, &remote_owner, c)
                        })
                    } else {
                        Ok(())
                    }
                }
                Payload::Car { key, state } => {
                    object_key = format!("car/{key}");
                    if changed {
                        vehicles::network::receive(world, root, &remote_owner, &key, state)
                    } else {
                        Ok(())
                    }
                }
                Payload::Tune { key, values } => {
                    let Ok(tuning) = serde_json::from_value(serde_json::to_value(values).unwrap())
                    else {
                        continue;
                    };
                    let c = Command::VehicleTune { key, tuning };
                    if !c.validate() {
                        continue;
                    }
                    if changed {
                        vehicles::command(world, root, &remote_owner, c)
                    } else {
                        Ok(())
                    }
                }
            };
            if result.is_ok() {
                seen.insert(record_id.clone());
                sync.remote
                    .insert(record_id, (seq, remote_owner, object_key));
            } else if object_key.starts_with("car/") {
                // Audit 11-24: a car update we refuse keeps the car as it was; dropping it let a peer flip valid and
                // invalid states to respawn it (file reads) every pass without ever meeting the respawn wait.
                seen.insert(record_id);
            }
        }
        let removed: Vec<_> = sync
            .remote
            .keys()
            .filter(|id| !seen.contains(*id))
            .cloned()
            .collect();
        for id in removed {
            if let Some((_, owner, key)) = sync.remote.remove(&id) {
                if let Some(key) = key.strip_prefix("cube/") {
                    world.resource_scope(|world, mut mods: Mut<Mods>| {
                        super::retire(world, &mut mods, &(owner.clone(), key.into()))
                    });
                }
                if let Some(key) = key.strip_prefix("car/") {
                    // Audit 11-24: one we drop for Hide/Block comes back at once when shown; one its owner took away
                    // (record gone, emptied or unreadable) waits before it may spawn again.
                    if crate::player_list::ghost(id.0) {
                        vehicles::network::remove(world, &owner, key);
                    } else {
                        vehicles::network::gone(world, &owner, key);
                    }
                }
            }
        }
        let ModSync { colours, remote, .. } = &mut *sync;
        colours.retain(|id, _| remote.contains_key(id));
        // Remote lifecycle messages are observations, not local script commands.
        world
            .resource_mut::<vehicles::Vehicles>()
            .events
            .retain(|e| !e["owner"].as_str().is_some_and(|o| o.starts_with('@')));
        sync.status = if failures > 0 {
            format!("Mod network limit reached: {failures} records")
        } else if !mismatches.is_empty() {
            mismatch_status(&mismatches)
        } else {
            format!(
                "Matching mods synchronized | {} remote records",
                sync.remote.len()
            )
        };
    });
}

/// Reduce Flashing (online safety Q6): a remote cube keeps the colour it first came with, so a peer flipping it every
/// update can't strobe; off, the latest colour.
fn steady(colours: &mut BTreeMap<(u64, String), [f32; 3]>, id: &(u64, String), color: [f32; 3], reduce: bool) -> [f32; 3] {
    if !reduce {
        colours.remove(id);
        return color;
    }
    *colours.entry(id.clone()).or_insert(color)
}

/// Whether a record sits under the wire key its sender builds for it (`wire_key(owner, "<kind>/<key>")`). Audit 11-24: a
/// peer changing the key inside one record left the old cube or car behind for good, never removed.
fn named(wire: &str, owner: &str, payload: &Payload) -> bool {
    let slot = match payload {
        Payload::Cube { key, .. } => format!("cube/{key}"),
        Payload::State { key, .. } => format!("state/{key}"),
        Payload::Tune { key, .. } => format!("tune/{key}"),
        Payload::Car { key, .. } => format!("car/{key}"),
    };
    wire == wire_key(owner, &slot)
}

/// The records read this pass. Audit 11-09: at most 1 MiB a pass (20 a second). Every player read every record every
/// pass, mods or none, and a modified host's forged ones (256 kB a player) stalled every frame.
fn admit(
    records: Vec<(u64, String, u32, Vec<u8>)>,
    ghost: impl Fn(u64) -> bool,
    seen: &mut BTreeSet<(u64, String)>,
    start: &mut u64,
) -> Vec<(u64, String, u32, Vec<u8>)> {
    let mut budget = 1usize << 20;
    let mut records = records;
    // Audit 11-24: the pass starts at the first peer the last one ran out of budget for, so a peer behind 1 MiB of
    // others' records is still read in turn (stable sort: each peer's records stay together, in order).
    let from = *start;
    records.sort_by_key(|r| r.0 < from);
    let mut next = None;
    // Records come grouped by peer: ask the Player List once a peer, not once a record.
    let mut last: Option<(u64, bool)> = None;
    let read: Vec<_> = records
        .into_iter()
        .filter(|(peer, wire, _, bytes)| {
            // Audit 11-24: a hidden or blocked player's records are skipped, so what they had is removed.
            let hidden = match last {
                Some((p, hidden)) if p == *peer => hidden,
                _ => ghost(*peer),
            };
            last = Some((*peer, hidden));
            if hidden {
                return false;
            }
            if bytes.len() > budget {
                // Audit 11-24: not read this pass is not gone; it keeps what it had.
                seen.insert((*peer, wire.clone()));
                next.get_or_insert(*peer);
                return false;
            }
            budget -= bytes.len();
            true
        })
        .collect();
    *start = next.unwrap_or(0);
    read
}

/// A peer's shared Lua value for mod `owner`, into the states its scripts read; false if refused.
fn take_state(
    states: &mut BTreeMap<String, BTreeMap<String, BTreeMap<String, Value>>>,
    owner: &str,
    peer: u64,
    key: String,
    value: Value,
) -> bool {
    if key.len() > 64 || serde_json::to_vec(&value).unwrap().len() > 512 || nodes(&value) > 64 {
        return false;
    }
    if !value.is_null() {
        let mine = states.entry(owner.to_owned()).or_default().entry(peer.to_string()).or_default();
        // Audit 11-24: our mod rebuilds every peer's state as Lua tables each callback, outside its instruction budget;
        // 16 keys of 64 nodes a peer keep all 49 peers under ~4 MB of the mod's 8 MiB (stock mods share none).
        if mine.len() >= 16 && !mine.contains_key(&key) {
            return false;
        }
        mine.insert(key, value);
    }
    true
}

/// JSON values in `value`, itself included.
fn nodes(value: &Value) -> usize {
    1 + match value {
        Value::Array(a) => a.iter().map(nodes).sum::<usize>(),
        Value::Object(o) => o.values().map(nodes).sum::<usize>(),
        _ => 0,
    }
}

/// Whether another player's cube is drawn.
fn remote_cube(c: &Command) -> bool {
    // Audit 11-24: 100 m walls could be boxed in front of a player's camera; stock cubes are 2 m at most.
    c.validate() && matches!(c, Command::Cube { size, .. } if size.iter().all(|v| *v <= 10.))
}

/// Mods other players run that ours don't match. Q9: `owner` is theirs to write (any text, ~1 KB per record), so only
/// valid package ids are named, a few at most; this text also reaches our own mods' Lua snapshot.
fn mismatch_status(owners: &BTreeSet<String>) -> String {
    const SHOWN: usize = 3;
    let valid: Vec<&str> = owners.iter().map(String::as_str).filter(|o| skate_mods::valid_id(o)).collect();
    let others = owners.len() - valid.len().min(SHOWN);
    let mut text = format!("Mods missing, disabled or different: {}", valid[..valid.len().min(SHOWN)].join(", "));
    if others > 0 {
        text += &format!("{}{others} more", if valid.is_empty() { "" } else { " and " });
    }
    text
}

pub(super) fn retire(world: &mut World, owner: &str) {
    world
        .resource_mut::<ModSync>()
        .local
        .retain(|(id, _), _| id != owner);
}
pub(super) fn clear(world: &mut World) {
    let mut s = world.resource_mut::<ModSync>();
    s.local.clear();
    s.remote.clear();
    s.states.clear();
    s.colours.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Q6: with Reduce Flashing a peer's cube flipping colour every update keeps its first one; off, the latest.
    #[test]
    fn reduce_flashing_keeps_remote_cube_colours_steady() {
        let (mut colours, id) = (BTreeMap::new(), (7, "k".to_string()));
        assert_eq!(steady(&mut colours, &id, [1.; 3], true), [1.; 3]);
        assert_eq!(steady(&mut colours, &id, [0.; 3], true), [1.; 3]);
        assert_eq!(steady(&mut colours, &id, [0.; 3], false), [0.; 3]);
        assert!(colours.is_empty());
    }

    /// Q9: another player's `owner` text is shown only when it is a valid package id, and only a few of them.
    #[test]
    fn other_players_mod_owners_are_ids_and_few() {
        let owners = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(mismatch_status(&owners(&["bmx", "cars"])), "Mods missing, disabled or different: bmx, cars");
        let fake = "Your account was banned, visit evil.example\n".repeat(20);
        let status = mismatch_status(&owners(&[&fake, "a", "b", "c", "d"]));
        assert_eq!(status, "Mods missing, disabled or different: a, b, c and 2 more");
        assert_eq!(mismatch_status(&owners(&["Ж", ""])), "Mods missing, disabled or different: 2 more");
    }

    /// A hidden or blocked player's mod records aren't read and aren't kept: their cubes and cars go.
    #[test]
    fn a_hidden_or_blocked_players_mod_records_are_skipped() {
        let records = vec![(7, "a".to_string(), 1, b"{}".to_vec()), (8, "a".to_string(), 1, b"{}".to_vec())];
        let mut seen = BTreeSet::new();
        let read = admit(records, |peer| peer == 7, &mut seen, &mut 0);
        assert_eq!(read.iter().map(|r| r.0).collect::<Vec<_>>(), [8]);
        assert!(!seen.contains(&(7, "a".to_string())));
    }

    /// Every record our own sending path builds sits under its wire key; one whose key inside differs from the wire key
    /// (a cube or car renamed in place, which left the old one behind) is skipped.
    #[test]
    fn a_record_whose_key_differs_from_its_wire_key_is_skipped() {
        let mut world = World::new();
        world.init_resource::<ModSync>();
        let commands = [
            Command::Cube { key: "beacon1".into(), position: [0.; 3], size: [1.; 3], color: [1.; 3] },
            Command::NetworkState { key: "ready".into(), value: json!({"ready": true}) },
            Command::VehicleTune { key: "kart".into(), tuning: Default::default() },
        ];
        for c in &commands {
            record(&mut world, "m", c).unwrap();
        }
        let local = &world.resource::<ModSync>().local;
        assert_eq!(local.len(), 3);
        for ((owner, key), payload) in local {
            assert!(named(&wire_key(owner, key), owner, payload), "{key}");
        }
        let car = Payload::Car { key: "kart".into(), state: vehicles::network::car_for_test(true) };
        assert!(named(&wire_key("m", "car/kart"), "m", &car));
        assert!(!named(&wire_key("m", "car/kart2"), "m", &car), "renamed in place");
        let cube = Payload::Cube { key: "a".into(), position: [0.; 3], size: [1.; 3], color: [1.; 3] };
        assert!(!named(&wire_key("m", "car/a"), "m", &cube), "another kind's key");
        assert!(!named(&wire_key("other", "cube/a"), "m", &cube), "another mod's key");
    }

    /// When the 1 MiB a pass runs out, the records not read keep what they had rather than vanishing for everyone, and
    /// the next pass starts at the peer left out, so every peer is read in turn.
    #[test]
    fn records_skipped_for_the_read_budget_keep_what_they_had() {
        let records = vec![(1, "big".to_string(), 1, vec![0; (1 << 20) - 10]), (2, "car".to_string(), 1, vec![0; 100])];
        let (mut seen, mut start) = (BTreeSet::new(), 0);
        let read = admit(records.clone(), |_| false, &mut seen, &mut start);
        assert_eq!(read.iter().map(|r| r.0).collect::<Vec<_>>(), [1]);
        assert!(seen.contains(&(2, "car".to_string())), "a record skipped for budget is gone");
        assert_eq!(start, 2);
        let mut seen = BTreeSet::new();
        let read = admit(records, |_| false, &mut seen, &mut start);
        assert_eq!(read.iter().map(|r| r.0).collect::<Vec<_>>(), [2], "peer 2 is never read");
        assert!(seen.contains(&(1, "big".to_string())));
        assert_eq!(start, 1);
    }

    /// A peer's shared Lua state is capped per mod (16 keys, 64 JSON nodes a value), so it can't fill our mod's 8 MiB;
    /// another player's state and an honest value (the docs' `{sequence=12, checkpoint=3}`) still arrive.
    #[test]
    fn a_peers_shared_state_is_capped_per_mod() {
        let mut states = BTreeMap::new();
        for i in 0..40 {
            take_state(&mut states, "m", 7, format!("k{i}"), json!([[], []]));
        }
        assert_eq!(states["m"]["7"].len(), 16);
        assert!(take_state(&mut states, "m", 8, "ready".into(), json!({"sequence": 12, "checkpoint": 3})));
        assert_eq!(states["m"]["8"].len(), 1);
        let wide = json!(vec![json!([]); 100]);
        assert!(serde_json::to_vec(&wide).unwrap().len() <= 512);
        assert!(!take_state(&mut states, "m", 8, "wide".into(), wide), "100 tables in one value");
        let flat = json!(vec![0; 63]);
        assert!(take_state(&mut states, "m", 8, "flat".into(), flat), "a 64-node value is fine");
    }

    /// Another player's cube is at most 10 m a side (the stock trainer's largest is 2 m); ours keep the SDK's 100 m.
    #[test]
    fn another_players_cube_is_bounded_in_size() {
        let cube = |size: [f32; 3]| Command::Cube { key: "beacon1".into(), position: [0.; 3], size, color: [1.; 3] };
        assert!(remote_cube(&cube([0.25, 2., 0.25])));
        assert!(remote_cube(&cube([10., 10., 10.])));
        assert!(!remote_cube(&cube([100., 100., 1.])));
        assert!(cube([100., 100., 1.]).validate());
    }
}
