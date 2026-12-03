//! Appearance identities reference prepared retail assets; only imported GLBs travel online.
use super::{
    Multiplayer,
    appearance_transfer::Exchange,
};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::OnceLock,
};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Look {
    Stock,
    Outfit(Value),
    Native(String),
    Imported(String),
}
#[derive(Component)]
pub(crate) struct RemoteCharacter(pub u64);

/// Party Play's waiting skaters: drawn by the remote renderer's spawn / bind (their looks loaded up front, hidden) but
/// local only, never on the network, the roster or the Player List; party_play owns them. Keyed by [`puppet_id`].
#[derive(Resource, Default)]
pub(crate) struct LocalPuppets(pub BTreeMap<u64, Puppet>);
pub(crate) struct Puppet {
    pub look: Look,
    /// Where it stands (TurnBasedWaitingLocation's slot, in world space); None: hidden (the pad's player).
    pub at: Option<Transform>,
}
/// A puppet's root (in place of [`RemoteCharacter`]).
#[derive(Component)]
pub(crate) struct PuppetCharacter;
/// Party Play player `p`'s puppet id: from the top of the id space, away from network actor ids.
pub(crate) fn puppet_id(p: usize) -> u64 {
    u64::MAX - p as u64
}
#[derive(Resource, Default)]
pub(super) struct Appearances {
    exchange: Exchange,
    connection: Option<(u64, u64)>,
    local: String,
    pub looks: BTreeMap<u64, ([u8; 32], Look)>,
    seen: BTreeMap<u64, [u8; 32]>,
    cached: BTreeMap<[u8; 32], Look>,
    costs: BTreeMap<[u8; 32], Cost>,
    /// The received import being checked off the main thread: (peer, hash, result).
    job: Option<(u64, [u8; 32], std::thread::JoinHandle<Result<Cost, String>>)>,
    /// When each player's next model may be checked (audit I4, 11-07).
    pace: BTreeMap<u64, Pace>,
    pub status: String,
    pub progress: String,
}
pub(super) fn cleanup(mut exit: MessageReader<AppExit>) {
    // Generated process-private directory, never the personal import library.
    if exit.read().next().is_some() {
        let _ = std::fs::remove_dir_all(cache_directory());
        drop(LOCK.lock().unwrap_or_else(|e| e.into_inner()).take());
        let _ = std::fs::remove_file(lock_path(cache_directory()));
    }
}
pub(crate) fn cache_directory() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| std::env::temp_dir().join(format!("skate-online-{:016x}", super::unique())))
}
pub(super) fn sync(
    mut state: ResMut<Appearances>,
    mut net: ResMut<Multiplayer>,
    models: Res<crate::custom_models::CustomModels>,
    parts: Res<crate::customiser_parts::Parts>,
    mut creator: Option<ResMut<crate::graphic_creator::Creator>>,
    mut team: Option<ResMut<crate::team_select::TeamUi>>,
    cas: Option<Res<crate::customiser::Customiser>>,
    mut cas_closed: Local<Option<std::time::Instant>>,
    // perf 10-18: our last published look (key, bytes, digest); outlives `*state = ..` so a new session
    // neither re-reads and re-validates an import (up to 64 MiB) nor re-hashes it.
    mut own: Local<Option<(String, std::sync::Arc<Vec<u8>>, [u8; 32])>>,
) {
    let Some(lobby) = net.lobby.as_mut() else {
        if state.connection.is_some() {
            let _ = std::fs::remove_dir_all(cache_directory());
            *state = default();
        }
        return;
    };
    let connection = (lobby.session, lobby.local);
    if state.connection != Some(connection) {
        // Audit 11-07: a move or a new session went straight on, keeping the last one's downloaded models on disk.
        if state.connection.is_some() {
            let _ = std::fs::remove_dir_all(cache_directory());
        }
        *state = Appearances {
            connection: Some(connection),
            ..default()
        };
    }
    let signature = models
        .active
        .as_ref()
        .map(|id| format!("model:{id}"))
        .unwrap_or_else(|| format!("outfit:{}", parts.applied));
    // Read only when the look changed (online_selection looks on disk for the model's online copy).
    let selection = if state.local != signature { models.online_selection() } else { None };
    // Only the committed look is sent: not the Graphic Creator's edit steps (each a new design of up to
    // 25 KB for every peer to rebuild), nor the step the skater has not caught up with after it closes.
    // Nor a teammate's look while Edit Skaters has one in the CAS (decision L2: only the boss is published).
    // Nor Edit Skater's browsing (user 10-16, online CAS): the preview is worn at every step, the tattoo pages strip a
    // garment. Its look goes out once, when it closes, after a second for the skater to put the saved outfit on.
    // ponytail: a fixed settle; a Parts "ready" flag if a slow part load ever publishes a half-built look.
    let editing = cas.is_some_and(|c| c.open);
    if editing {
        *cas_closed = Some(std::time::Instant::now());
    }
    let settling = cas_closed.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1));
    let held = creator.as_mut().is_some_and(|c| c.holds_publish(&parts.applied))
        | team.as_mut().is_some_and(|t| t.holds_publish(&parts.applied))
        | editing
        | settling
        // Nor a model being put on (Custom Models, user 11-04: a browsed one going back off); the worn one goes once on.
        | models.busy()
        // Nor an older import while its online copy is being made (review I2, 11-05).
        | models.online_copy_pending();
    let mut key = String::new();
    if state.local != signature && !held {
        // An import is the same file only at the same length and modification time.
        let stamp = selection
            .as_ref()
            .filter(|(native, _)| native.is_none())
            .and_then(|(_, path)| std::fs::metadata(path).ok())
            .map(|m| (m.len(), m.modified().ok()));
        key = format!("{signature}|{stamp:?}");
        if skate_net::knob!("SKATE_NET_LOOK_CACHE", 1) != 0 {
            if let Some((_, bytes, hash)) = (*own).as_ref().filter(|(k, ..)| *k == key) {
                info!("ONLINE_CHARACTER_PUBLISH bytes={} selection={signature} cached", bytes.len());
                state.exchange.publish_shared(bytes.clone(), *hash);
                state.status.clear();
                state.local = signature.clone();
            }
        }
    }
    if state.local != signature && !held {
        let payload = (|| -> Result<Vec<u8>, String> {
            if let Some((native, path)) = selection {
                if let Some(key) = native {
                    return serde_json::to_vec(&Look::Native(key)).map_err(|e| e.to_string());
                }
                if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() as usize > MAX_UNPACKED {
                    return Err("This model is too big to use online.".into());
                }
                let glb = std::fs::read(path).map_err(|e| e.to_string())?;
                validate_glb(&glb)?;
                // Custom models (user 11-04): sent compressed (the library's online.glb when it has one).
                pack_model(&glb)
            } else {
                if parts.applied["selections"]
                    .as_object()
                    .is_some_and(|s| !s.is_empty())
                {
                    outfit_bytes(&parts.applied)
                } else {
                    serde_json::to_vec(&Look::Stock).map_err(|e| e.to_string())
                }
            }
        })();
        match payload {
            Ok(bytes) => {
                info!(
                    "ONLINE_CHARACTER_PUBLISH bytes={} selection={signature}",
                    bytes.len()
                );
                let hash = skate_net::blob::digest(&bytes);
                let bytes = std::sync::Arc::new(bytes);
                state.exchange.publish_shared(bytes.clone(), hash);
                *own = Some((key, bytes, hash));
                state.status.clear();
            }
            Err(e) => {
                state.status = e;
                state
                    .exchange
                    .publish(serde_json::to_vec(&Look::Stock).unwrap());
            }
        }
        state.local = signature;
    }
    let now = net.started.elapsed().as_millis() as u64;
    let lobby = net.lobby.as_mut().unwrap();
    // Custom models (user 11-04): Settings > Custom Models and the Player List's Hide Model stop a model's download
    // (the blob layer turns it down) and let go of one already here; Show Model asks for it again.
    let others: Vec<u64> = lobby.actors.keys().copied().filter(|a| *a != lobby.local).collect();
    for actor in others {
        let declined = !crate::player_list::models(actor);
        if declined != lobby.blobs.declined(actor) {
            lobby.blobs.decline(actor, declined);
            if declined && matches!(state.looks.get(&actor), Some((_, Look::Imported(_)))) {
                release(&mut state, actor);
            }
        }
    }
    state.exchange.tick(lobby, now);
    state.progress = state.exchange.progress();
    let gone: Vec<u64> = state.looks.keys().copied().filter(|id| !lobby.actors.contains_key(id)).collect();
    for id in gone {
        release(&mut state, id);
    }
    state.seen.retain(|id, _| lobby.actors.contains_key(id));
    state.pace.retain(|id, _| lobby.actors.contains_key(id));
    // A received import is checked and written on a worker, one at a time (an 8 MiB JSON parse and a 64 MiB
    // write were a frame stall per peer, and 49 parallel parses a few GiB).
    if let Some((id, hash, job)) = state.job.take() {
        match job.is_finished() {
            false => state.job = Some((id, hash, job)),
            true => {
                let result = job.join().unwrap_or_else(|_| Err("Character check failed".into()));
                finished(&mut state.pace, id, result.is_ok());
                let result = result
                    .map(|cost| {
                        state.costs.insert(hash, cost);
                        Look::Imported(format!("online-characters://{}", cache_name(&hash)))
                    });
                accept(&mut state, id, hash, result);
                // Turned down while it was being checked: it goes again at once.
                if lobby.blobs.declined(id) {
                    release(&mut state, id);
                }
            }
        }
    }
    take_updates(&mut state, lobby, now);
}
/// The looks the exchange delivered and we haven't taken yet: each read, taken from the cache, or (a model) checked on
/// the worker.
fn take_updates(state: &mut Appearances, lobby: &mut skate_net::lobby::Session, now: u64) {
    let updates: Vec<_> = state
        .exchange
        .ready
        .iter()
        .filter(|(id, (key, _))| state.seen.get(id) != Some(&key.hash))
        .map(|(&id, (key, _))| (id, key.hash))
        .collect();
    for (id, hash) in updates {
        let payload = &state.exchange.ready[&id].1;
        // A model checked before and worn again: its reload is most of a check's cost (review 11-07, I6: alternating two
        // approved models made every player reload one every 2 s), so it waits for the pace too.
        let known_model = payload.is_empty() && matches!(state.cached.get(&hash), Some(Look::Imported(_)));
        // A model waits while another is checked, and its player's last check was under PACE_MS ago (audit I4).
        if waits_for_check(state.job.is_some(), payload)
            || ((known_model || waits_for_check(true, payload)) && !paced(&state.pace, id, now))
        {
            continue;
        }
        let mut bytes = std::mem::take(&mut state.exchange.ready.get_mut(&id).unwrap().1);
        state.seen.insert(id, hash);
        // An import waits as its first byte (appearance_transfer, online safety 10-26): its bytes, now its check starts.
        if bytes.len() == 1 && bytes[0] <= COMPRESSED {
            let data = lobby.blobs.ready(id).filter(|(blob, _)| blob.hash == hash).map(|(_, data)| data.to_vec());
            match data {
                Some(data) => {
                    bytes = data;
                    // Audit 11-07 (RAM): the check has its own copy; the blob layer keeps only the look's name.
                    lobby.blobs.spent(lobby.local, &hash);
                }
                None => {
                    // Gone before its check (Hide Model, Custom Models off, a new look): let go whole, so it counts when
                    // it comes again (review 11-07, I3: it stayed default all session).
                    state.seen.remove(&id);
                    state.exchange.ready.remove(&id);
                    continue;
                }
            }
        }
        let result = if bytes.is_empty() {
            if known_model {
                started(&mut state.pace, id, now);
                // Review 11-07 (m7): taken from the cache, so the blob layer lets its bytes go as after a check.
                lobby.blobs.spent(lobby.local, &hash);
            }
            state
                .cached
                .get(&hash)
                .cloned()
                .ok_or("Cached appearance missing".into())
        } else if bytes[0] <= COMPRESSED {
            // Room for the GLB as stored: a compressed payload's frame names it (and is refused past MAX_UNPACKED).
            let size = if bytes[0] == COMPRESSED { unpacked_size(&bytes) } else { Ok(bytes.len() - 1) };
            started(&mut state.pace, id, now);
            match size.and_then(|size| make_room(state, size as u64)) {
                Ok(()) => {
                    // ponytail: a job outliving its lobby may leave one file behind; the directory goes on exit.
                    let job = std::thread::spawn(move || receive_model(&bytes, &hash));
                    state.job = Some((id, hash, job));
                    continue;
                }
                Err(e) => Err(e),
            }
        } else {
            read_look(&bytes)
        };
        accept(state, id, hash, result);
    }
}
/// A received import waits while another is checked: one check at a time, raw or compressed, as its first-byte
/// placeholder or its bytes (review C1, 11-05).
fn waits_for_check(checking: bool, payload: &[u8]) -> bool {
    checking && payload.first().is_some_and(|f| *f <= COMPRESSED)
}
/// An imported model's payload, first byte: 0 raw GLB (older builds' shape, kept for tests), 1 zstd-compressed.
pub(crate) const COMPRESSED: u8 = 1;
/// Custom models (user 11-04): the most a model may weigh compressed to go online.
pub(crate) const MAX_ONLINE: usize = 8 * 1024 * 1024;
/// The most a model's GLB may be unpacked (and stored): an honest online copy is at most ~22 MiB (11-07, was 64).
const MAX_UNPACKED: usize = 32 * 1024 * 1024;
/// Online safety 11-07 (audit I4): a player's next model is checked PACE_MS after their last check started at the
/// earliest, doubled after each failure (to PACE_MAX_MS): one changing models every second made every receiver decode
/// and upload a model every 2 s.
const PACE_MS: u64 = 30_000;
const PACE_MAX_MS: u64 = 480_000;
#[derive(Clone, Copy, Debug)]
struct Pace {
    next: u64,
    wait: u64,
}
fn paced(pace: &BTreeMap<u64, Pace>, actor: u64, now: u64) -> bool {
    pace.get(&actor).is_none_or(|p| now >= p.next)
}
fn started(pace: &mut BTreeMap<u64, Pace>, actor: u64, now: u64) {
    let p = pace.entry(actor).or_insert(Pace { next: 0, wait: PACE_MS });
    p.next = now + p.wait;
}
fn finished(pace: &mut BTreeMap<u64, Pace>, actor: u64, ok: bool) {
    if let Some(p) = pace.get_mut(&actor) {
        p.wait = if ok { PACE_MS } else { (p.wait * 2).min(PACE_MAX_MS) };
    }
}
/// Our model as it goes online: [COMPRESSED] + zstd (its frame names the GLB's size), refused past MAX_ONLINE.
pub(crate) fn pack_model(glb: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = vec![COMPRESSED];
    out.extend(zstd::bulk::compress(glb, 10).map_err(|e| e.to_string())?);
    if out.len() > MAX_ONLINE {
        return Err("This model is too big to use online.".into());
    }
    Ok(out)
}
/// The GLB size a compressed payload's zstd frame names: refused when it names none or more than MAX_UNPACKED, so a
/// small payload can never be made to expand into gigabytes (online safety).
fn unpacked_size(payload: &[u8]) -> Result<usize, String> {
    if payload.first() != Some(&COMPRESSED) {
        return Err("Not a compressed model".into());
    }
    match zstd::zstd_safe::get_frame_content_size(&payload[1..]) {
        Ok(Some(n)) if n > 0 && n <= MAX_UNPACKED as u64 => Ok(n as usize),
        Ok(Some(_)) => Err("Model expands past the online limit".into()),
        _ => Err("Model payload names no size".into()),
    }
}
pub(crate) fn unpack_model(payload: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let size = unpacked_size(payload)?;
    let mut out = Vec::with_capacity(size);
    let mut decoder = zstd::stream::read::Decoder::new(&payload[1..]).map_err(|e| e.to_string())?;
    // Audit 11-07: its window too (zstd allows 128 MiB by default) - an honest one is never past the GLB's size.
    decoder.window_log_max(25).map_err(|e| e.to_string())?;
    decoder
        .take(size as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() != size {
        return Err("Model payload is not the size it names".into());
    }
    Ok(out)
}
/// A received import payload (raw or compressed), checked and stored: the worker job.
fn receive_model(payload: &[u8], hash: &[u8; 32]) -> Result<Cost, String> {
    match payload.first() {
        Some(&COMPRESSED) => check_and_store(&unpack_model(payload)?, hash),
        Some(&0) => check_and_store(&payload[1..], hash),
        _ => Err("Not a model".into()),
    }
}
/// `actor`'s look is let go (they left, or we turned their model down): an imported model's file goes once nobody
/// else here wears it (user 11-04: downloaded models don't build up).
fn release(state: &mut Appearances, actor: u64) {
    state.seen.remove(&actor);
    state.exchange.ready.remove(&actor);
    let Some((hash, look)) = state.looks.remove(&actor) else {
        return;
    };
    if !matches!(look, Look::Imported(_)) || in_use(state).contains(&hash) {
        return;
    }
    let _ = std::fs::remove_file(cache_directory().join(cache_name(&hash)));
    state.cached.remove(&hash);
    state.costs.remove(&hash);
    state.exchange.forget(&hash);
}
/// Start-up: `skate-online-*` folders a crashed run left in `temp` go; one a running copy holds (its lock) stays.
pub(crate) fn sweep_leftovers(temp: &Path) {
    let own = cache_directory();
    for entry in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let path = entry.path();
        if !entry.file_name().to_string_lossy().starts_with("skate-online-")
            || path == own
            || !entry.file_type().is_ok_and(|t| t.is_dir())
        {
            continue;
        }
        let lock = lock_path(&path);
        if lock.exists() && !unheld(&lock) {
            continue;
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            let _ = std::fs::remove_file(&lock);
        }
    }
}
/// No running copy holds this lock (each keeps its own open, unshared, for its run).
#[cfg(windows)]
fn unheld(lock: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).share_mode(0).open(lock).is_ok()
}
#[cfg(not(windows))]
fn unheld(_lock: &Path) -> bool {
    false
}
static LOCK: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);
/// Start-up: sweep what crashed runs left, then hold this run's lock beside its own cache folder.
pub(super) fn claim_cache() {
    sweep_leftovers(&std::env::temp_dir());
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        if let Ok(file) = std::fs::OpenOptions::new().create(true).write(true).share_mode(0).open(lock_path(cache_directory())) {
            *LOCK.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
        }
    }
}
fn lock_path(directory: &Path) -> PathBuf {
    directory.with_extension("lock")
}
fn cache_name(hash: &[u8; 32]) -> String {
    format!("{}.glb", blake3::Hash::from_bytes(*hash).to_hex())
}
/// Validates a received import, then stores it under its verified hash (never a peer-chosen name).
fn check_and_store(glb: &[u8], hash: &[u8; 32]) -> Result<Cost, String> {
    let cost = validate_glb(glb)?;
    std::fs::create_dir_all(cache_directory()).map_err(|e| e.to_string())?;
    let path = cache_directory().join(cache_name(hash));
    if !path.exists() {
        let pending = path.with_extension("tmp");
        std::fs::write(&pending, glb).map_err(|e| e.to_string())?;
        std::fs::rename(pending, path).map_err(|e| e.to_string())?;
    }
    Ok(cost)
}
/// The looks in use here, whose files stay: those worn now, and those a player waits on (their check queued; review
/// 11-07, m8: two players with one model, the first leaving, left the second "Cached appearance missing").
fn in_use(state: &Appearances) -> BTreeSet<[u8; 32]> {
    state.looks.values().map(|(h, _)| *h).chain(state.exchange.ready.values().map(|(i, _)| i.hash)).collect()
}
/// Keeps the cache within [`CACHE_BYTES`]: files no player wears now go first; past that the model is refused.
fn make_room(state: &mut Appearances, size: u64) -> Result<(), String> {
    make_room_in(cache_directory(), state, size)
}
/// [`make_room`] on `directory` (a test's own folder: making room deletes every unworn file there).
fn make_room_in(directory: &Path, state: &mut Appearances, size: u64) -> Result<(), String> {
    let files: Vec<_> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.len())))
        .collect();
    let mut used: u64 = files.iter().map(|f| f.1).sum();
    let worn: BTreeSet<String> = in_use(state).iter().map(cache_name).collect();
    for (path, len) in files {
        if used + size <= CACHE_BYTES {
            break;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if worn.contains(&name) || std::fs::remove_file(&path).is_err() {
            continue;
        }
        used -= len;
        if let Ok(hash) = blake3::Hash::from_hex(name.trim_end_matches(".glb")) {
            state.cached.remove(hash.as_bytes());
            state.costs.remove(hash.as_bytes());
            state.exchange.forget(hash.as_bytes());
        }
    }
    if used + size > CACHE_BYTES {
        return Err("Online character cache is full".into());
    }
    Ok(())
}
fn accept(state: &mut Appearances, id: u64, hash: [u8; 32], result: Result<Look, String>) {
    let mut look = match result {
        Ok(look) => look,
        Err(e) => return warn!("Remote appearance {id}: {}", one_line(&e)),
    };
    let identity = state.exchange.ready.get(&id).map(|(i, _)| i.clone());
    if let Some(identity) = identity.filter(|i| i.hash == hash) {
        state.exchange.remember(identity);
    }
    state.cached.insert(hash, look.clone());
    if matches!(look, Look::Imported(_)) {
        // Lobby budget: what other peers' imports already hold decoded (RAM and GPU).
        // ponytail: one over budget stays stock until it changes look; re-admit when space frees if asked for.
        let cost = state.costs.get(&hash).copied().unwrap_or_default();
        let used = state
            .looks
            .iter()
            .filter(|(peer, (_, l))| **peer != id && matches!(l, Look::Imported(_)))
            .filter_map(|(_, (h, _))| state.costs.get(h))
            .fold(cost, |a, c| Cost {
                pixels: a.pixels + c.pixels,
                elements: a.elements + c.elements,
            });
        if used.pixels > LOBBY_PIXELS || used.elements > LOBBY_ELEMENTS {
            warn!("Remote appearance {id}: the lobby's custom character memory is full; drawn stock");
            look = Look::Stock;
            // Audit 11-07 (M3): drawn stock, so its file goes too (it stays stock until its owner changes look), unless
            // another player draws it or waits on it (review 11-07, m8).
            if !state.looks.iter().any(|(peer, (h, l))| *peer != id && *h == hash && matches!(l, Look::Imported(_)))
                && !state.exchange.ready.iter().any(|(peer, (i, _))| *peer != id && i.hash == hash)
            {
                let _ = std::fs::remove_file(cache_directory().join(cache_name(&hash)));
                state.cached.remove(&hash);
                state.costs.remove(&hash);
                state.exchange.forget(&hash);
            }
        }
    }
    info!(
        "ONLINE_CHARACTER_READY peer={id} kind={} hash={}",
        if matches!(look, Look::Imported(_)) {
            "import"
        } else {
            "retail"
        },
        blake3::Hash::from_bytes(hash)
    );
    state.looks.insert(id, (hash, look));
    // Outfit/native looks no peer wears or is delivering go (a peer re-dressing all session grew this ~100 KB a
    // look); forgotten, so a return brings its bytes again. Imports leave with their cache file (make_room).
    let keep = in_use(state);
    let gone: Vec<_> = state.cached.iter().filter(|(h, l)| !keep.contains(*h) && !matches!(l, Look::Imported(_))).map(|(h, _)| *h).collect();
    for h in gone {
        state.cached.remove(&h);
        state.exchange.forget(&h);
    }
}
/// The most JSON a peer accepts for an outfit. A full profile (six sides of 64 layers) is about 25 KB.
pub(crate) const MAX_OUTFIT: usize = 32768;
/// An outfit as published. If its creator designs would push it past what peers accept it goes
/// without them (every peer would drop the whole outfit otherwise).
pub(super) fn outfit_bytes(applied: &Value) -> Result<Vec<u8>, String> {
    let encode = |profile: &Value| serde_json::to_vec(&Look::Outfit(profile.clone())).map_err(|e| e.to_string());
    let bytes = encode(applied)?;
    if bytes.len() <= MAX_OUTFIT {
        return Ok(bytes);
    }
    let mut plain = applied.clone();
    crate::custom_graphic::without_designs(&mut plain);
    let bytes = encode(&plain)?;
    if bytes.len() > MAX_OUTFIT {
        return Err("This outfit is too large to share online".into());
    }
    Ok(bytes)
}
/// Text another player chose (an error quoting their look or model), as it goes into a log line: escaped, since the
/// supervisor reads stderr line by line (audit 11-24, crash_report).
pub(super) fn one_line(text: &str) -> String {
    text.escape_debug().to_string()
}
/// A peer's look from its outfit or native bytes (not an import: those start with a zero byte).
pub(crate) fn read_look(bytes: &[u8]) -> Result<Look, String> {
    if bytes.len() > MAX_OUTFIT {
        return Err("Oversized outfit".into());
    }
    let look: Look = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    match &look {
        Look::Imported(_) => return Err("Peer supplied an asset path".into()),
        Look::Native(key) if key.len() > 96 => {
            return Err("Invalid native identity".into());
        }
        _ => (),
    }
    Ok(look)
}
/// Texture pixels one model may decode (32 MiB as RGBA8; 11-07, was 64M: the importer's online copy fits it).
const MAX_PIXELS: u64 = 8 * 1024 * 1024;
/// Accessor elements one model may decode, counted per use (at most 16 bytes each: 32 MiB; 11-07, was 16M).
const MAX_ELEMENTS: u64 = 2 * 1024 * 1024;
/// What peers' imported models may hold decoded at once, all players together: 256 MiB of RGBA8 textures and at
/// most 256 MiB of geometry on the GPU (11-07: halved, so a full lobby fits a 4 GB card beside the biggest map). Past
/// it a peer is drawn stock.
const LOBBY_PIXELS: u64 = 64 * 1024 * 1024;
const LOBBY_ELEMENTS: u64 = 16 * 1024 * 1024;
/// Disk the received-model cache may use (the blob layer's RAM is 96 MiB).
const CACHE_BYTES: u64 = 512 * 1024 * 1024;
/// A PNG header read's memory (its colour profile and text chunks): past it the profile isn't unpacked (audit I3).
const PNG_HEADER_BYTES: u64 = 8 * 1024 * 1024;
/// Whether a PNG has a colour profile (iCCP) chunk before its image data.
fn has_profile(png: &[u8]) -> bool {
    let mut at = 8;
    while let (Some(length), Some(kind)) = (png.get(at..at + 4), png.get(at + 4..at + 8)) {
        match kind {
            b"iCCP" => return true,
            b"IDAT" => return false,
            _ => at = at.saturating_add(12).saturating_add(u32::from_be_bytes(length.try_into().unwrap()) as usize),
        }
    }
    false
}
/// What a validated model costs once bevy_gltf decodes it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Cost {
    pub pixels: u64,
    pub elements: u64,
}
/// Online imports are self-contained data. Never let peer JSON load a URI or path.
/// Everything bevy_gltf would allocate per texture, primitive and channel is bounded here, before it sees the bytes.
pub(super) fn validate_glb(bytes: &[u8]) -> Result<Cost, String> {
    let bad = || "Invalid or unsupported online character GLB".to_owned();
    let word = |offset: usize| {
        bytes
            .get(offset..offset + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes)
    };
    if bytes.len() < 28
        || bytes.len() > MAX_UNPACKED
        || &bytes[..4] != b"glTF"
        || word(4) != Some(2)
        || word(8) != Some(bytes.len() as u32)
        || word(16) != Some(0x4e4f534a)
    {
        return Err(bad());
    }
    let length = word(12).ok_or_else(bad)? as usize;
    if length > 8 * 1024 * 1024 {
        return Err(bad());
    }
    let json: Value =
        serde_json::from_slice(bytes.get(20..20 + length).ok_or_else(bad)?).map_err(|_| bad())?;
    fn external(v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                m.contains_key("uri")
                    || m.iter().any(|(k, v)| {
                        k == "extensionsRequired" && v.as_array().is_some_and(|a| !a.is_empty())
                            || external(v)
                    })
            }
            Value::Array(a) => a.iter().any(external),
            _ => false,
        }
    }
    if external(&json) {
        return Err("Online GLBs must embed all buffers and textures and use standard glTF".into());
    }
    let binary = 20 + length;
    if word(binary + 4) != Some(0x004e4942)
        || word(binary).is_none_or(|n| binary + 8 + n as usize != bytes.len())
    {
        return Err(bad());
    }
    let bin = &bytes[binary + 8..];
    if json["buffers"].as_array().is_none_or(|a| a.len() != 1)
        || json["buffers"][0]["byteLength"]
            .as_u64()
            .is_none_or(|n| n > bin.len() as u64)
    {
        return Err(bad());
    }
    // Cameras and KHR_lights_punctual would spawn into the receiver's world (bevy_gltf loads them by default):
    // an active camera takes over their view, a light floods their map.
    if json["extensions"].get("KHR_lights_punctual").is_some() {
        return Err(bad());
    }
    // Online safety 11-07 (audit C1, C2, I5): the importer's shape - one scene, one mesh (drawn by one node, below), one
    // skin, no animations. bevy_gltf spawns a mesh's primitives once per node that draws it, in every scene: 4096
    // nodes drawing one 1024-primitive mesh were millions of entities from a few kilobytes.
    for (key, max) in [
        ("nodes", 4096),
        ("meshes", 1),
        ("skins", 1),
        ("images", 32),
        ("materials", 64),
        ("accessors", 8192),
        ("bufferViews", 8192),
        // bevy_gltf decodes per texture, not per image: 10k textures of one 8k image was 10k decodes.
        ("textures", 64),
        ("samplers", 64),
        ("scenes", 1),
        ("animations", 0),
        ("cameras", 0),
    ] {
        if json.get(key).is_some_and(|v| v.as_array().is_none_or(|a| a.len() > max)) {
            return Err(bad());
        }
    }
    let list = |key: &str| json[key].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let (views, accessors) = (list("bufferViews"), list("accessors"));
    // A present field that is not a non-negative integer is rejected, not defaulted.
    let num = |v: &Value, key: &str, default: u64| match v.get(key) {
        None => Some(default),
        Some(n) => n.as_u64(),
    };
    for v in views {
        let offset = num(v, "byteOffset", 0).ok_or_else(bad)?;
        let size = v["byteLength"].as_u64().ok_or_else(bad)?;
        if v["buffer"].as_u64() != Some(0) || offset.saturating_add(size) > bin.len() as u64 {
            return Err(bad());
        }
    }
    // Every accessor's data must lie inside its view: gltf's reader panics on a stride shorter than an element.
    // ponytail: sparse accessors are refused (tools/mixamo_to_skate never writes them); bound them if one is needed.
    let mut counts = Vec::with_capacity(accessors.len());
    for a in accessors {
        let count = a["count"].as_u64().filter(|n| (1..=2_000_000).contains(n)).ok_or_else(bad)?;
        let component = match a["componentType"].as_u64() {
            Some(5120 | 5121) => 1,
            Some(5122 | 5123) => 2,
            Some(5125 | 5126) => 4,
            _ => return Err(bad()),
        };
        let width = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4" | "MAT2") => 4,
            Some("MAT3") => 9,
            Some("MAT4") => 16,
            _ => return Err(bad()),
        };
        // A view-less accessor is all zeros (a POSITION without data makes compute_flat_normals panic).
        if a.get("sparse").is_some() {
            return Err(bad());
        }
        {
            let view = a["bufferView"].as_u64().and_then(|i| views.get(i as usize)).ok_or_else(bad)?;
            let element = component * width;
            let stride = num(view, "byteStride", 0).ok_or_else(bad)?;
            let stride = if stride == 0 { element } else { stride };
            let end = num(a, "byteOffset", 0)
                .ok_or_else(bad)?
                .saturating_add(stride.saturating_mul(count - 1))
                .saturating_add(element);
            if stride < element || end > view["byteLength"].as_u64().ok_or_else(bad)? {
                return Err(bad());
            }
        }
        counts.push(count);
    }
    let accessor = |v: &Value| -> Result<(usize, &Value), String> {
        let i = v.as_u64().filter(|&i| (i as usize) < accessors.len()).ok_or_else(bad)? as usize;
        Ok((i, &accessors[i]))
    };
    let is = |a: &Value, component: u64, kind: &str| a["componentType"].as_u64() == Some(component) && a["type"] == kind;
    // The largest index an index accessor holds, read once per accessor (bounds checked above).
    let mut largest: BTreeMap<usize, u64> = BTreeMap::new();
    let mut max_index = |i: usize, a: &Value| -> Option<u64> {
        if let Some(&m) = largest.get(&i) {
            return Some(m);
        }
        let size = match a["componentType"].as_u64()? {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            _ => return None,
        };
        let view = views.get(a["bufferView"].as_u64()? as usize)?;
        let start = (num(view, "byteOffset", 0)? + num(a, "byteOffset", 0)?) as usize;
        let stride = match num(view, "byteStride", 0)? as usize {
            0 => size,
            s => s,
        };
        let mut m = 0;
        for n in 0..counts[i] as usize {
            let b = bin.get(start + n * stride..start + n * stride + size)?;
            m = m.max(b.iter().rev().fold(0u64, |v, &x| v << 8 | x as u64));
        }
        largest.insert(i, m);
        Some(m)
    };
    // What the loader allocates: every primitive decodes its accessors on its own, so one 2M-vertex accessor
    // shared by 100k primitives was 100k copies. Counted per use, capped per model and per lobby (Cost).
    let mut elements = 0u64;
    let mut primitives = 0;
    for mesh in list("meshes") {
        // No morph weights or targets (the importer refuses blendshapes): an empty target crashed bevy's morph image.
        if mesh.get("weights").is_some() {
            return Err(bad());
        }
        for p in mesh["primitives"].as_array().into_iter().flatten() {
            primitives += 1;
            let attributes = p["attributes"].as_object().ok_or_else(bad)?;
            // Triangles only, with float3 positions: compute_flat_normals panics on anything else.
            let (_, position) = accessor(attributes.get("POSITION").ok_or_else(bad)?)?;
            if primitives > 64 || num(p, "mode", 4) != Some(4) || !is(position, 5126, "VEC3") || p.get("targets").is_some() {
                return Err(bad());
            }
            let vertices = position["count"].as_u64().ok_or_else(bad)?;
            // Attributes of unequal length index past the shorter one when the mesh is packed (render thread).
            let mut uses = 0;
            for v in attributes.values() {
                if accessor(v)?.1["count"].as_u64() != Some(vertices) {
                    return Err(bad());
                }
                uses += 1;
            }
            let mut drawn = vertices;
            if let Some(v) = p.get("indices") {
                let (i, a) = accessor(v)?;
                drawn = counts[i];
                elements += drawn;
                // Online safety 10-26: the budget before the scan, which reads every index. A model that reuses one big
                // view for 1024 primitives took seconds of CPU before the check after the loop refused it.
                if elements > MAX_ELEMENTS {
                    return Err("Online character geometry exceeds the memory limit".into());
                }
                if a["type"] != "SCALAR" || max_index(i, a).is_none_or(|m| m >= vertices) {
                    return Err(bad());
                }
            }
            let normal = attributes.get("NORMAL").map(accessor).transpose()?;
            if normal.is_none_or(|(_, n)| !is(n, 5126, "VEC3")) {
                // No usable normals: the loader duplicates every vertex per index and makes flat normals per
                // triangle; a count that is not whole triangles leaves the normals short.
                if drawn % 3 != 0 {
                    return Err(bad());
                }
                elements = elements.saturating_add(drawn * (uses + 1));
            } else {
                elements = elements.saturating_add(vertices * uses);
            }
        }
    }
    for skin in list("skins") {
        // The stock rig every import uses has 35 joints: 64 keeps a model's joint matrices to 64 x 64 a frame (audit I5).
        let joints = skin["joints"].as_array().filter(|j| !j.is_empty() && j.len() <= 64).ok_or_else(bad)?;
        if let Some(v) = skin.get("inverseBindMatrices") {
            let (i, a) = accessor(v)?;
            // One float matrix per joint (audit I5: skins sharing a 131k-matrix accessor were 1 GiB a model).
            if !is(a, 5126, "MAT4") || counts[i] != joints.len() as u64 {
                return Err(bad());
            }
            elements += counts[i];
        }
    }
    // One node draws the mesh, with the skin (the converter's Imported_Skater).
    let drawn_by: Vec<_> = json["nodes"].as_array().into_iter().flatten().filter(|n| n.get("mesh").is_some()).collect();
    if list("meshes").len() != 1
        || drawn_by.len() != 1
        || drawn_by[0]["mesh"].as_u64() != Some(0)
        || drawn_by[0]["skin"].as_u64() != Some(0)
    {
        return Err(bad());
    }
    for animation in list("animations") {
        let samplers = animation["samplers"].as_array().ok_or_else(bad)?;
        for c in animation["channels"].as_array().into_iter().flatten() {
            let s = c["sampler"].as_u64().and_then(|s| samplers.get(s as usize)).ok_or_else(bad)?;
            elements = elements
                .saturating_add(counts[accessor(&s["input"])?.0])
                .saturating_add(counts[accessor(&s["output"])?.0]);
        }
    }
    if elements > MAX_ELEMENTS {
        return Err("Online character geometry exceeds the memory limit".into());
    }
    let images = list("images");
    let mut sizes = Vec::with_capacity(images.len());
    let mut pixels = 0u64;
    for image in images {
        let i = image["bufferView"].as_u64().ok_or_else(bad)? as usize;
        let view = views.get(i).ok_or_else(bad)?;
        let offset = num(view, "byteOffset", 0).ok_or_else(bad)? as usize;
        let size = view["byteLength"].as_u64().ok_or_else(bad)? as usize;
        // Dimensions from the header only; nothing is decoded here.
        let data = &bin[offset..offset + size];
        let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .map_err(|_| bad())?;
        let format = reader.format();
        if !matches!(format, Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
            return Err(bad());
        }
        // Online safety 11-07 (audit I3): a PNG's colour profile is unpacked while its header is read - here within
        // PNG_HEADER_BYTES, by bevy with no limit at all - so one that didn't unpack within it is refused.
        let png = format == Some(image::ImageFormat::Png);
        if png {
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(PNG_HEADER_BYTES);
            reader.limits(limits);
        }
        // Online safety 10-26: and the colour depth bevy uploads it at. A 16-bit PNG becomes Rgba16Unorm, 8 bytes a
        // pixel, twice what MAX_PIXELS and LOBBY_PIXELS budget.
        let mut decoder = reader.into_decoder().map_err(|_| bad())?;
        if png && has_profile(data) && image::ImageDecoder::icc_profile(&mut decoder).ok().flatten().is_none() {
            return Err("Online character textures must not carry a large colour profile".into());
        }
        if image::ImageDecoder::color_type(&decoder).bytes_per_pixel() > 4 {
            return Err("Online character textures must be 8-bit PNG or JPEG".into());
        }
        let (w, h) = image::ImageDecoder::dimensions(&decoder);
        pixels = pixels.saturating_add(w as u64 * h as u64);
        if w == 0 || h == 0 || w > 8192 || h > 8192 || pixels > MAX_PIXELS {
            return Err("Online character textures exceed the memory limit".into());
        }
        sizes.push(w as u64 * h as u64);
    }
    // What is decoded: one image per texture.
    let mut decoded = 0u64;
    for t in list("textures") {
        let source = t["source"].as_u64().and_then(|s| sizes.get(s as usize)).ok_or_else(bad)?;
        decoded += source;
        if decoded > MAX_PIXELS {
            return Err("Online character textures exceed the memory limit".into());
        }
    }
    let nodes = json["nodes"].as_array().ok_or_else(bad)?;
    let mut parents = vec![false; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for c in node["children"].as_array().into_iter().flatten() {
            let c = c.as_u64().ok_or_else(bad)? as usize;
            if c >= nodes.len() || c == i || parents[c] {
                return Err(bad());
            }
            parents[c] = true;
        }
    }
    fn visit(i: usize, nodes: &[Value], seen: &mut [u8], depth: usize) -> bool {
        if depth > 128 || seen[i] == 1 {
            return false;
        }
        if seen[i] == 2 {
            return true;
        }
        seen[i] = 1;
        for c in nodes[i]["children"].as_array().into_iter().flatten() {
            if !visit(c.as_u64().unwrap() as usize, nodes, seen, depth + 1) {
                return false;
            }
        }
        seen[i] = 2;
        true
    }
    let mut seen = vec![0; nodes.len()];
    for i in 0..nodes.len() {
        if !visit(i, nodes, &mut seen, 0) {
            return Err(bad());
        }
    }
    if json["skins"].as_array().is_none_or(|s| s.is_empty()) {
        return Err("Online character has no skin".into());
    }
    // Each scene is instantiated from its roots: a root listed twice or that is someone's child is built twice,
    // and a skin whose joint is outside the scene panics the loader (node map index).
    let skins = list("skins");
    for scene in list("scenes") {
        let mut reached = vec![false; nodes.len()];
        let mut stack = vec![];
        for r in scene["nodes"].as_array().into_iter().flatten() {
            let r = r.as_u64().filter(|&r| (r as usize) < nodes.len()).ok_or_else(bad)? as usize;
            if parents[r] || reached[r] {
                return Err(bad());
            }
            reached[r] = true;
            stack.push(r);
        }
        while let Some(i) = stack.pop() {
            for c in nodes[i]["children"].as_array().into_iter().flatten() {
                let c = c.as_u64().unwrap() as usize;
                reached[c] = true;
                stack.push(c);
            }
        }
        for (i, node) in nodes.iter().enumerate() {
            let Some(s) = node.get("skin").filter(|_| reached[i]) else {
                continue;
            };
            let skin = s.as_u64().and_then(|s| skins.get(s as usize)).ok_or_else(bad)?;
            for j in skin["joints"].as_array().into_iter().flatten() {
                if !j.as_u64().is_some_and(|j| reached.get(j as usize) == Some(&true)) {
                    return Err(bad());
                }
            }
        }
    }
    Ok(Cost {
        pixels: decoded,
        elements,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    /// Review C1 (11-05): models go out compressed now, so a compressed one arriving while another is checked must wait
    /// too (else a second worker replaces the first, whose model never shows and whose check runs in parallel).
    #[test]
    fn a_compressed_import_waits_while_another_is_checked() {
        assert!(waits_for_check(true, &[COMPRESSED]), "a compressed model's placeholder waits");
        assert!(waits_for_check(true, &[COMPRESSED, 0x28, 0xb5]), "and its bytes");
        assert!(waits_for_check(true, &[0]), "a raw one too");
        assert!(!waits_for_check(false, &[COMPRESSED]), "nothing being checked: it starts");
        assert!(!waits_for_check(true, br#"{"Native":"x"}"#), "a look that is no model never waits");
        assert!(!waits_for_check(true, &[]), "nor a cached one");
    }
    /// Online audit 11-24 (S-T1): a look that fails to parse names what the peer sent, newlines and all, and the game's
    /// stderr is read line by line by its supervisor (crash_report): a peer could put lines of its own there.
    #[test]
    fn a_hostile_looks_error_is_logged_on_one_line() {
        let error = read_look(br#"{"x\nREPORT_RESTART\r\nREPORT_META panic=forged":1}"#).unwrap_err();
        assert!(error.contains('\n'), "serde quotes the unknown variant as sent: {error:?}");
        let logged = one_line(&error);
        assert!(!logged.contains(['\n', '\r']), "{logged:?}");
        assert!(logged.contains("REPORT_RESTART"), "still says what came: {logged:?}");
    }
    fn glb(json: Value) -> Vec<u8> {
        let mut j = serde_json::to_vec(&json).unwrap();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        let mut b = b"glTF".to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend((28u32 + j.len() as u32).to_le_bytes());
        b.extend((j.len() as u32).to_le_bytes());
        b.extend(0x4e4f534au32.to_le_bytes());
        b.extend(j);
        b.extend(0u32.to_le_bytes());
        b.extend(0x004e4942u32.to_le_bytes());
        b
    }
    #[test]
    fn online_appearance_glb_rejects_paths_cycles_and_bad_ranges() {
        let (base, bin) = triangle();
        assert!(validate_glb(&glb_with(&base, &bin)).is_ok());
        let mut external = base.clone();
        external["images"] = serde_json::json!([{"uri":"../../private/file.png"}]);
        assert!(validate_glb(&glb_with(&external, &bin)).is_err());
        let mut cyclic = base.clone();
        cyclic["nodes"] = serde_json::json!([{"mesh":0,"skin":0,"children":[1]},{"children":[0]}]);
        assert!(validate_glb(&glb_with(&cyclic, &bin)).is_err());
        let mut range = base.clone();
        range["bufferViews"][0]["byteLength"] = 99999.into();
        assert!(validate_glb(&glb_with(&range, &bin)).is_err());
        let mut bytes = glb_with(&base, &bin);
        bytes[8] = 0;
        assert!(validate_glb(&bytes).is_err());
    }
    fn glb_with(json: &Value, bin: &[u8]) -> Vec<u8> {
        let mut j = serde_json::to_vec(json).unwrap();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        let mut bin = bin.to_vec();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let mut b = b"glTF".to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend((28 + j.len() as u32 + bin.len() as u32).to_le_bytes());
        b.extend((j.len() as u32).to_le_bytes());
        b.extend(0x4e4f534au32.to_le_bytes());
        b.extend(j);
        b.extend((bin.len() as u32).to_le_bytes());
        b.extend(0x004e4942u32.to_le_bytes());
        b.extend(bin);
        b
    }
    /// A PNG of only its header (signature, IHDR, an empty IDAT): what the validator reads, never decodes.
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        png_header_of_depth(w, h, 8)
    }
    /// An RGBA PNG's header with `depth` bits a channel.
    fn png_header_of_depth(w: u32, h: u32, depth: u8) -> Vec<u8> {
        fn crc(data: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in data {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
                }
            }
            !c
        }
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend(w.to_be_bytes());
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([depth, 6, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(13u32.to_be_bytes());
        png.extend(&ihdr);
        png.extend(crc(&ihdr).to_be_bytes());
        png.extend(0u32.to_be_bytes());
        png.extend(b"IDAT");
        png.extend(crc(b"IDAT").to_be_bytes());
        png
    }
    /// One skinned triangle: positions, normals, u16 indices.
    fn triangle() -> (Value, Vec<u8>) {
        let mut bin = vec![];
        for f in [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1.] {
            bin.extend(f.to_le_bytes());
        }
        for i in [0u16, 1, 2] {
            bin.extend(i.to_le_bytes());
        }
        let json = serde_json::json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 36}, {"buffer": 0, "byteOffset": 72, "byteLength": 6}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2}]}],
            "nodes": [{"mesh": 0, "skin": 0, "children": [1]}, {"name": "root"}],
            "skins": [{"joints": [1]}],
            "scenes": [{"nodes": [0]}],
            "scene": 0,
        });
        (json, bin)
    }
    #[test]
    fn online_appearance_glb_bounds_what_the_loader_would_allocate_or_panic_on() {
        let (base, bin) = triangle();
        let check = |json: &Value, bin: &[u8]| validate_glb(&glb_with(json, bin));
        assert_eq!(check(&base, &bin), Ok(Cost { pixels: 0, elements: 9 }));
        let hostile = |edit: &dyn Fn(&mut Value)| {
            let mut json = base.clone();
            edit(&mut json);
            check(&json, &bin)
        };
        // Accessor past its view; stride shorter than an element (gltf's reader panics); sparse; empty; no data.
        assert!(hostile(&|j| j["accessors"][0]["count"] = 4.into()).is_err());
        assert!(hostile(&|j| j["bufferViews"][0]["byteStride"] = 4.into()).is_err());
        assert!(hostile(&|j| j["accessors"][0]["sparse"] = serde_json::json!({"count": 1})).is_err());
        assert!(hostile(&|j| j["accessors"][0]["count"] = 0.into()).is_err());
        assert!(hostile(&|j| {
            j["accessors"][1].as_object_mut().unwrap().remove("bufferView");
        })
        .is_err());
        // Attribute lengths that differ, non-float positions, non-triangles.
        assert!(hostile(&|j| j["accessors"][1]["count"] = 2.into()).is_err());
        assert!(hostile(&|j| j["accessors"][0]["componentType"] = 5123.into()).is_err());
        assert!(hostile(&|j| j["meshes"][0]["primitives"][0]["mode"] = 0.into()).is_err());
        // Morph weights past bevy's 64 (MeshMorphWeights::new(..).unwrap()).
        assert!(hostile(&|j| j["meshes"][0]["weights"] = serde_json::json!(vec![0.; 65])).is_err());
        // Cameras and lights would spawn into the receiver's world.
        assert!(hostile(&|j| {
            j["cameras"] = serde_json::json!([{"type": "perspective", "perspective": {"yfov": 1, "znear": 0.1}}]);
            j["nodes"][1]["camera"] = 0.into();
        })
        .is_err());
        assert!(hostile(&|j| j["extensions"] = serde_json::json!({"KHR_lights_punctual": {"lights": [{"type": "point"}]}})).is_err());
        // A joint outside the scene (loader node-map index panic); a root listed twice; too many scenes.
        assert!(hostile(&|j| {
            j["nodes"].as_array_mut().unwrap().push(serde_json::json!({"name": "loose"}));
            j["skins"][0]["joints"] = serde_json::json!([2]);
        })
        .is_err());
        assert!(hostile(&|j| j["scenes"][0]["nodes"] = serde_json::json!([0, 0])).is_err());
        assert!(hostile(&|j| j["scenes"] = serde_json::json!(vec![serde_json::json!({"nodes": [0]}); 5])).is_err());
        // Index past the vertices.
        let mut far = bin.clone();
        far[76] = 5;
        assert!(check(&base, &far).is_err());
        // Primitives sharing one accessor: each is decoded on its own.
        let primitive = base["meshes"][0]["primitives"][0].clone();
        assert!(hostile(&|j| j["meshes"][0]["primitives"] = serde_json::json!(vec![primitive.clone(); 1025])).is_err());
        let mut indices = bin.clone();
        indices.extend(vec![0u8; 999_999]);
        let mut big = base.clone();
        big["buffers"][0]["byteLength"] = indices.len().into();
        big["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"buffer": 0, "byteOffset": 78, "byteLength": 999_999}));
        big["accessors"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"bufferView": 3, "componentType": 5121, "count": 999_999, "type": "SCALAR"}));
        let mut shared = primitive.clone();
        shared["indices"] = 3.into();
        big["meshes"][0]["primitives"] = serde_json::json!(vec![shared.clone(); 2]);
        assert!(check(&big, &indices).is_ok());
        big["meshes"][0]["primitives"] = serde_json::json!(vec![shared; 3]);
        assert!(check(&big, &indices).is_err(), "3 x 1M decoded indices (11-07: 2M a model)");
        // Deep or huge node trees.
        let chain: Vec<_> = (0..200)
            .map(|i| if i < 199 { serde_json::json!({"children": [i + 1]}) } else { serde_json::json!({}) })
            .collect();
        assert!(hostile(&|j| j["nodes"] = Value::Array(chain.clone())).is_err());
        let wide = serde_json::json!({"asset": {"version": "2.0"}, "buffers": [{"byteLength": 0}], "nodes": vec![serde_json::json!({}); 1_000_000], "skins": [{"joints": [0]}]});
        assert!(validate_glb(&glb(wide)).is_err());
        // Any URI: files, the web, data URIs.
        for uri in ["file:///C:/Windows/win.ini", "../../secret.bin", "http://example.com/x.bin", "data:application/octet-stream;base64,AAAA"] {
            assert!(hostile(&|j| j["buffers"][0]["uri"] = uri.into()).is_err(), "{uri}");
        }
    }
    /// The triangle with one image (from `png`) and `textures` textures of it.
    fn textured(png: &[u8], textures: usize) -> Vec<u8> {
        let (mut json, mut bin) = triangle();
        bin.extend([0, 0]);
        json["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": png.len()}));
        bin.extend(png);
        json["buffers"][0]["byteLength"] = bin.len().into();
        json["images"] = serde_json::json!([{"bufferView": 3, "mimeType": "image/png"}]);
        json["textures"] = serde_json::json!(vec![serde_json::json!({"source": 0}); textures]);
        glb_with(&json, &bin)
    }
    #[test]
    fn online_appearance_glb_counts_pixels_per_texture_and_checks_png_headers_first() {
        let image = png_header(1024, 1024);
        assert_eq!(validate_glb(&textured(&image, 1)).map(|c| c.pixels), Ok(1 << 20));
        // bevy_gltf decodes once per texture: 65 textures of one 1024x1024 image is 65M pixels.
        assert!(validate_glb(&textured(&image, 65)).is_err());
        // A header claiming 65535x65535 is refused before anything is decoded.
        assert!(validate_glb(&textured(&png_header(65535, 65535), 1)).is_err());
        // Online safety 10-26: 16 bits a channel is 8 bytes a pixel on the GPU, past what the pixel caps budget.
        assert_eq!(
            validate_glb(&textured(&png_header_of_depth(1024, 1024, 16), 1)).err().as_deref(),
            Some("Online character textures must be 8-bit PNG or JPEG")
        );
    }
    /// Online safety 11-07 (audit C1, C2, I5): a received model has the importer's shape (one scene, one mesh drawn by
    /// one node, one skin) and no morph targets or animations: anything else could spawn millions of entities, or crash
    /// the loader, from a few kilobytes.
    #[test]
    fn a_received_model_has_the_importers_shape() {
        let (base, bin) = triangle();
        let check = |edit: &dyn Fn(&mut Value)| {
            let mut json = base.clone();
            edit(&mut json);
            validate_glb(&glb_with(&json, &bin))
        };
        assert!(check(&|_| ()).is_ok());
        assert!(check(&|j| j["nodes"][1]["mesh"] = 0.into()).is_err(), "a second node drawing the mesh");
        assert!(check(&|j| {
            let mesh = j["meshes"][0].clone();
            j["meshes"].as_array_mut().unwrap().push(mesh);
        })
        .is_err(), "two meshes");
        assert!(check(&|j| j["scenes"] = serde_json::json!([{"nodes": [0]}, {"nodes": [0]}])).is_err(), "two scenes");
        assert!(check(&|j| j["skins"].as_array_mut().unwrap().push(serde_json::json!({"joints": [1]}))).is_err(), "two skins");
        assert!(check(&|j| j["meshes"][0]["primitives"][0]["targets"] = serde_json::json!([{}])).is_err(), "an empty morph target");
        assert!(check(&|j| j["meshes"][0]["weights"] = serde_json::json!([0.5])).is_err(), "morph weights");
        assert!(check(&|j| j["animations"] = serde_json::json!([{"samplers": [], "channels": []}])).is_err(), "an animation");
        let primitive = base["meshes"][0]["primitives"][0].clone();
        assert!(check(&|j| j["meshes"][0]["primitives"] = serde_json::json!(vec![primitive.clone(); 64])).is_ok());
        assert!(check(&|j| j["meshes"][0]["primitives"] = serde_json::json!(vec![primitive.clone(); 65])).is_err());
        // Inverse bind matrices: one float MAT4 per joint.
        let mut with_matrix = bin.clone();
        with_matrix.extend([0, 0]);
        let at = with_matrix.len();
        for f in [1f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.] {
            with_matrix.extend(f.to_le_bytes());
        }
        let matrices = |count: u64, kind: &str, joints: Value| {
            let mut j = base.clone();
            j["buffers"][0]["byteLength"] = with_matrix.len().into();
            j["bufferViews"].as_array_mut().unwrap().push(serde_json::json!({"buffer": 0, "byteOffset": at, "byteLength": 64}));
            j["accessors"].as_array_mut().unwrap().push(serde_json::json!({"bufferView": 3, "componentType": 5126, "count": count, "type": kind}));
            j["skins"][0]["inverseBindMatrices"] = 3.into();
            j["skins"][0]["joints"] = joints;
            validate_glb(&glb_with(&j, &with_matrix))
        };
        assert!(matrices(1, "MAT4", serde_json::json!([1])).is_ok());
        assert!(matrices(4, "VEC4", serde_json::json!([1])).is_err(), "not matrices");
        assert!(matrices(1, "MAT4", serde_json::json!([1, 0])).is_err(), "one matrix for two joints");
    }
    /// Online safety 11-07 (audit I6, "the models be small"): one model holds at most 8M texture pixels (32 MiB) from 32
    /// images, so a full lobby fits a 4 GB card.
    #[test]
    fn one_model_holds_at_most_8m_texture_pixels_from_32_images() {
        let image = png_header(1024, 1024);
        assert!(validate_glb(&textured(&image, 8)).is_ok());
        assert!(validate_glb(&textured(&image, 9)).is_err());
        let (mut json, mut bin) = triangle();
        bin.extend([0, 0]);
        let tiny = png_header(1, 1);
        json["bufferViews"].as_array_mut().unwrap().push(serde_json::json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": tiny.len()}));
        bin.extend(&tiny);
        json["buffers"][0]["byteLength"] = bin.len().into();
        let images = |n: usize| {
            let mut j = json.clone();
            j["images"] = serde_json::json!(vec![serde_json::json!({"bufferView": 3, "mimeType": "image/png"}); n]);
            validate_glb(&glb_with(&j, &bin))
        };
        assert!(images(32).is_ok());
        assert!(images(33).is_err());
    }
    /// Online safety 11-07 (audit I3): a PNG's colour profile is unpacked while its header is read; one that unpacks
    /// past 16 MiB is refused there, not unpacked (128 of them stalled every player's model check for seconds).
    #[test]
    fn a_png_whose_colour_profile_unpacks_past_16_mib_is_refused() {
        let mut png = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
        image::ImageEncoder::set_icc_profile(&mut encoder, vec![0; 24 << 20]).unwrap();
        image::ImageEncoder::write_image(encoder, &[0, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8).unwrap();
        assert!(png.len() < 1 << 20, "a small file");
        assert!(validate_glb(&textured(&png, 1)).is_err());
        assert!(validate_glb(&textured(&png_header(1, 1), 1)).is_ok(), "a plain one passes");
        let mut profiled = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut profiled);
        image::ImageEncoder::set_icc_profile(&mut encoder, vec![7; 3000]).unwrap();
        image::ImageEncoder::write_image(encoder, &[0, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8).unwrap();
        assert!(validate_glb(&textured(&profiled, 1)).is_ok(), "an ordinary colour profile passes");
    }
    /// An honest online copy unpacks to at most 32 MiB (MAX_UNPACKED): one that size still validates, whatever the
    /// blob layer's own cap on what travels compressed.
    #[test]
    fn an_honest_model_up_to_32_mib_unpacked_validates() {
        let (mut json, mut bin) = triangle();
        bin.resize(9 << 20, 0);
        json["buffers"][0]["byteLength"] = bin.len().into();
        assert!(validate_glb(&glb_with(&json, &bin)).is_ok());
    }
    /// Online safety 11-07 (audit I4): a player's next model is checked 30 s after their last check started at the
    /// earliest; each failure doubles the wait (to 8 minutes), a success puts it back.
    #[test]
    fn a_player_who_keeps_changing_models_waits_between_checks() {
        let mut pace = BTreeMap::new();
        assert!(paced(&pace, 7, 0), "the first is checked at once");
        started(&mut pace, 7, 0);
        assert!(!paced(&pace, 7, 10_000) && paced(&pace, 8, 10_000), "another player isn't held up");
        assert!(paced(&pace, 7, 30_000));
        started(&mut pace, 7, 30_000);
        finished(&mut pace, 7, false);
        started(&mut pace, 7, 60_000);
        assert!(!paced(&pace, 7, 100_000) && paced(&pace, 7, 120_000), "a failure doubles the wait");
        for _ in 0..10 {
            finished(&mut pace, 7, false);
        }
        started(&mut pace, 7, 0);
        assert!(paced(&pace, 7, 480_000), "never past 8 minutes");
        finished(&mut pace, 7, true);
        started(&mut pace, 7, 500_000);
        assert!(paced(&pace, 7, 530_000), "a success puts the wait back");
    }
    /// Audit 11-07 (M3): a model drawn stock because the lobby's budget is full keeps no file; it stays stock until its
    /// owner changes look.
    #[test]
    fn a_model_drawn_stock_for_the_lobby_budget_leaves_no_file() {
        let mut state = Appearances::default();
        std::fs::create_dir_all(cache_directory()).unwrap();
        let (first, second) = ([0xc1; 32], [0xc2; 32]);
        let file = |h: &[u8; 32]| cache_directory().join(cache_name(h));
        let big = Cost { pixels: LOBBY_PIXELS / 2 + 1, elements: 0 };
        for (peer, h) in [(1, first), (2, second)] {
            std::fs::write(file(&h), b"model").unwrap();
            state.costs.insert(h, big);
            accept(&mut state, peer, h, Ok(Look::Imported("online-characters://x.glb".into())));
        }
        assert_eq!(state.looks[&2].1, Look::Stock);
        assert!(file(&first).exists(), "the drawn one stays");
        assert!(!file(&second).exists(), "the stock one's file goes");
        assert!(!state.cached.contains_key(&second));
        let _ = std::fs::remove_file(file(&first));
    }
    #[test]
    fn online_appearance_lobby_budget_draws_the_peer_past_it_stock() {
        let mut state = Appearances::default();
        let big = Cost {
            pixels: LOBBY_PIXELS / 2 + 1,
            elements: 0,
        };
        let model = || Ok(Look::Imported("online-characters://x.glb".into()));
        for (peer, hash) in [(1, [1; 32]), (2, [2; 32])] {
            state.costs.insert(hash, big);
            accept(&mut state, peer, hash, model());
        }
        assert!(matches!(state.looks[&1].1, Look::Imported(_)));
        assert_eq!(state.looks[&2].1, Look::Stock, "over the lobby budget");
        // Once the first peer goes stock, the second fits on its next delivery.
        accept(&mut state, 1, [3; 32], Ok(Look::Stock));
        accept(&mut state, 2, [2; 32], model());
        assert!(matches!(state.looks[&2].1, Look::Imported(_)));
    }
    #[test]
    fn online_appearance_outfits_a_peer_took_off_are_dropped() {
        let mut state = Appearances::default();
        state.cached.insert([0xee; 32], Look::Imported(String::new()));
        for i in 0..100u8 {
            accept(&mut state, 1, [i; 32], Ok(Look::Outfit(serde_json::json!({ "n": i }))));
        }
        accept(&mut state, 2, [0xfe; 32], Ok(Look::Native("x".into())));
        assert_eq!(state.cached.len(), 3, "peer 1's last outfit, peer 2's look and the import");
        assert!(state.cached.contains_key(&[99; 32]) && state.cached.contains_key(&[0xee; 32]));
    }
    #[test]
    fn online_appearance_cache_evicts_unworn_models_and_refuses_past_its_cap() {
        let mut state = Appearances::default();
        // Its own folder: making room deletes every unworn file, and the shared cache folder holds other tests' files
        // (one lost its half-written model to this test in a full suite run, 11-07).
        let directory = std::env::temp_dir().join(format!("skate-evict-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let (worn, old) = ([0xa1; 32], [0xa2; 32]);
        let file = |h: &[u8; 32]| directory.join(cache_name(h));
        std::fs::write(file(&worn), vec![0; 4096]).unwrap();
        std::fs::write(file(&old), vec![0; 4096]).unwrap();
        state.looks.insert(7, (worn, Look::Imported(String::new())));
        state.cached.insert(old, Look::Imported(String::new()));
        // Needs the old file's space: it goes, and its cached look with it.
        assert!(make_room_in(&directory, &mut state, CACHE_BYTES - 6000).is_ok());
        assert!(!file(&old).exists() && file(&worn).exists());
        assert!(!state.cached.contains_key(&old));
        // Past the cap with only worn models left: refused, nothing deleted.
        assert!(make_room_in(&directory, &mut state, CACHE_BYTES).is_err());
        assert!(file(&worn).exists());
        let _ = std::fs::remove_dir_all(&directory);
    }
    /// The biggest honest profile: every slot worn and tinted, every morph, tattoos, and a full
    /// design (64 layers of the longest text) on all six graphic locations, a stock logo over two (a top keeps one).
    fn full_profile() -> serde_json::Value {
        let slots = ["Accessory", "Arm", "Feet", "Glasses", "Hair", "Hat", "InnerTorso", "Jewellery", "Leg", "Organ", "OuterTorso", "Pants", "Rostral", "SkateBoard", "SkateTruck", "SkateWheel", "Sock", "WristItem",
            "Belt", "Chain", "Backpack", "Gloves", "AccessoryOther"];
        let id = |n: usize| format!("{:016x}", 0x801095192c838106u64.wrapping_mul(n as u64 + 1));
        let selections: serde_json::Map<String, Value> = slots.iter().enumerate().map(|(i, s)| (s.to_string(), serde_json::json!({"asset_id": id(i), "material_id": id(i + 99)}))).collect();
        let colours: serde_json::Map<String, Value> = slots.iter().map(|s| (s.to_string(), serde_json::json!([0.123456789, 0.987654321, 0.5]))).collect();
        let morphs: serde_json::Map<String, Value> = (0..22).map(|i| (format!("local_brows_height_{i:02}"), serde_json::json!(0.123456789))).collect();
        let design = crate::custom_graphic::Doc {
            layers: vec![crate::custom_graphic::Layer::new(crate::custom_graphic::Art::Text("W".repeat(crate::custom_graphic::MAX_TEXT)), [255; 4]); crate::custom_graphic::MAX_LAYERS],
            background: [255; 4],
        }
        .encode();
        let side = |logo: bool| if logo { serde_json::json!({"design": design, "logo": id(7), "x": 0.123, "y": -0.234, "size": 1.5, "angle": 45.0}) } else { serde_json::json!({"design": design}) };
        serde_json::json!({
            "gender": "female", "selections": selections, "colours": colours, "morphs": morphs, "hair_choice": selections["Hair"],
            "skin_tint": [0.123456789, 0.5, 0.5], "hair_tint": [0.123456789, 0.5, 0.5], "grip": {"rgb": [0.123456789, 0.5, 0.5], "solid": true},
            "truck": 0.7, "wheel": 0.7, "stance": 1, "style": 3, "posture": 3, "gestures": {"0": 36, "1": 35, "2": 34, "3": 33},
            "tattoos": {"Arm": {"id": id(1), "side": 3, "x": 0.123, "y": 0.123, "size": 1.234, "angle": 12.5}, "Leg": {"id": id(2), "side": 1, "x": 0.123, "y": 0.123, "size": 1.234, "angle": 12.5}},
            "graphics": {"front": side(true), "back": side(false), "left": side(false), "right": side(false), "deck": side(true), "hat": side(false)},
        })
    }
    #[test]
    fn a_full_profile_of_designs_goes_through_the_appearance_encode_within_the_limit() {
        let applied = full_profile();
        let bytes = outfit_bytes(&applied).unwrap();
        eprintln!("MESSAGE: full six-side profile = {} bytes of {MAX_OUTFIT} ({} bytes without designs)", bytes.len(), {
            let mut plain = applied.clone();
            crate::custom_graphic::without_designs(&mut plain);
            serde_json::to_vec(&Look::Outfit(plain)).unwrap().len()
        });
        assert!(bytes.len() <= MAX_OUTFIT, "{} bytes", bytes.len());
        // What a peer makes of it: read, then sanitized as Parts::resolve does.
        let Look::Outfit(mut seen) = read_look(&bytes).unwrap() else { panic!("an outfit") };
        crate::custom_graphic::sanitize(&mut seen, |id| id == format!("{:016x}", 0x801095192c838106u64.wrapping_mul(8)));
        assert_eq!(seen["graphics"], applied["graphics"], "all six designs and both logos arrive");
        // An outfit past the limit goes without its designs rather than be dropped by every peer.
        let mut huge = applied.clone();
        for n in 0..6 {
            huge["graphics"][format!("extra{n}")] = applied["graphics"]["back"].clone();
        }
        let sent = outfit_bytes(&huge).unwrap();
        assert!(sent.len() <= MAX_OUTFIT && !String::from_utf8(sent).unwrap().contains("\"design\""));
        assert!(read_look(&vec![b' '; MAX_OUTFIT + 1]).is_err());
        // And past the limit even without designs: not sent at all.
        huge["notes"] = serde_json::json!("x".repeat(MAX_OUTFIT));
        assert!(outfit_bytes(&huge).is_err());
    }
    /// Bytes zstd can't shrink (xorshift noise).
    fn noise(len: usize) -> Vec<u8> {
        let mut x = 0x9e3779b97f4a7c15u64;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }
    #[test]
    fn online_model_round_trips_through_pack_and_unpack() {
        let glb: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
        let packed = pack_model(&glb).unwrap();
        assert_eq!(packed[0], COMPRESSED);
        assert!(packed.len() < glb.len() / 4, "compressed: {}", packed.len());
        assert_eq!(unpack_model(&packed).unwrap(), glb);
    }
    /// Review focus 1: a small payload that would expand past MAX_UNPACKED (11-07: 32 MiB, was MAX_BLOB's 64) is
    /// refused from its header, and one with no size in its header is refused outright.
    #[test]
    fn online_model_unpack_refuses_output_past_max_unpacked() {
        let mut bomb = vec![COMPRESSED];
        bomb.extend(zstd::bulk::compress(&vec![0u8; MAX_UNPACKED + (1 << 20)], 3).unwrap());
        assert!(bomb.len() < 1 << 20, "a small payload");
        assert!(unpack_model(&bomb).is_err());
        let mut unsized_ = vec![COMPRESSED];
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3).unwrap();
        std::io::Write::write_all(&mut encoder, &[7; 1000]).unwrap();
        unsized_.extend(encoder.finish().unwrap());
        assert!(unpack_model(&unsized_).is_err());
        assert!(unpack_model(&[COMPRESSED, 1, 2, 3]).is_err(), "junk");
        assert!(unpack_model(&[0, 1, 2]).is_err(), "not compressed");
    }
    #[test]
    fn online_model_pack_refuses_past_8_mib() {
        let err = pack_model(&noise(MAX_ONLINE + 4096)).unwrap_err();
        assert_eq!(err, "This model is too big to use online.");
    }
    #[test]
    fn online_appearance_accepts_compressed_import() {
        let (json, bin) = triangle();
        let model = glb_with(&json, &bin);
        let payload = pack_model(&model).unwrap();
        let hash = skate_net::blob::digest(&payload);
        assert_eq!(receive_model(&payload, &hash), Ok(Cost { pixels: 0, elements: 9 }));
        let stored = cache_directory().join(cache_name(&hash));
        assert_eq!(std::fs::read(&stored).unwrap(), model, "the GLB itself is stored");
        let _ = std::fs::remove_file(stored);
    }
    #[test]
    fn hiding_a_model_deletes_its_downloaded_file() {
        let mut state = Appearances::default();
        std::fs::create_dir_all(cache_directory()).unwrap();
        let hash = [0xb1; 32];
        let file = cache_directory().join(cache_name(&hash));
        std::fs::write(&file, b"model").unwrap();
        state.looks.insert(5, (hash, Look::Imported(String::new())));
        state.cached.insert(hash, Look::Imported(String::new()));
        state.seen.insert(5, hash);
        release(&mut state, 5);
        assert!(!file.exists(), "deleted");
        assert!(!state.looks.contains_key(&5) && !state.seen.contains_key(&5) && !state.cached.contains_key(&hash));
    }
    #[test]
    fn a_model_two_players_wear_stays_until_both_leave() {
        let mut state = Appearances::default();
        std::fs::create_dir_all(cache_directory()).unwrap();
        let hash = [0xb2; 32];
        let file = cache_directory().join(cache_name(&hash));
        std::fs::write(&file, b"model").unwrap();
        for peer in [6, 7] {
            state.looks.insert(peer, (hash, Look::Imported(String::new())));
        }
        release(&mut state, 6);
        assert!(file.exists(), "player 7 still wears it");
        release(&mut state, 7);
        assert!(!file.exists(), "a leaving player's model file is deleted");
    }
    #[test]
    fn a_leaving_players_outfit_leaves_no_file_behind_and_others_stay() {
        let mut state = Appearances::default();
        state.looks.insert(8, ([0xb3; 32], Look::Outfit(serde_json::json!({}))));
        release(&mut state, 8);
        assert!(!state.looks.contains_key(&8));
    }
    #[cfg(windows)]
    #[test]
    fn sweep_deletes_unlocked_leftovers_and_keeps_a_live_folder() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = std::env::temp_dir().join(format!("skate-sweep-{}", std::process::id()));
        let (live, dead, unlocked) = (temp.join("skate-online-1"), temp.join("skate-online-2"), temp.join("skate-online-3"));
        for d in [&live, &dead, &unlocked] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("a.glb"), b"x").unwrap();
        }
        let held = std::fs::OpenOptions::new().create(true).write(true).share_mode(0).open(lock_path(&live)).unwrap();
        std::fs::write(lock_path(&dead), b"").unwrap();
        std::fs::create_dir_all(temp.join("other")).unwrap();
        sweep_leftovers(&temp);
        assert!(live.exists(), "a running copy's folder stays");
        assert!(!dead.exists() && !lock_path(&dead).exists(), "a crashed run's folder and lock go");
        assert!(!unlocked.exists(), "a folder with no lock goes");
        assert!(temp.join("other").exists(), "only skate-online folders");
        drop(held);
        let _ = std::fs::remove_dir_all(temp);
    }
    fn info(id: u64) -> skate_net::lobby::Info {
        skate_net::lobby::Info { id, map: 1, rig: 1, physics: 1, appearance: 1 }
    }
    /// Player 11's session, in memory (as appearance_transfer's delivery_tests), once it holds host 10's look whole.
    fn holding(look: &[u8]) -> skate_net::lobby::Session {
        use skate_net::lobby::Session;
        let mut sessions = vec![Session::new(44, info(10), None), Session::new(44, info(11), Some(1))];
        let mut exchanges = [Exchange::default(), Exchange::default()];
        exchanges[0].publish(look.to_vec());
        exchanges[1].publish(vec![4]);
        for step in 0..3000u64 {
            let now = step * 67;
            let mut wire = vec![];
            for i in 0..2 {
                exchanges[i].tick(&mut sessions[i], now);
                wire.extend(sessions[i].service(now).into_iter().map(|p| (i as u64 + 1, p)));
            }
            for (from, p) in wire {
                sessions[p.peer as usize - 1].receive(from, &p.data, now);
            }
            if sessions[1].blobs.ready(10).is_some_and(|(_, bytes)| bytes == look) {
                return sessions.pop().unwrap();
            }
        }
        panic!("the look never came");
    }
    /// Review 11-07 (I3): a model whose check was still waiting when its bytes went (Hide Model, Custom Models off, or a
    /// new look) is let go whole, so it is taken again when it comes back (it stayed default all session).
    #[test]
    fn a_model_gone_before_its_check_is_taken_again_when_it_comes_back() {
        let mut state = Appearances::default();
        let mut lobby = skate_net::lobby::Session::new(44, info(11), Some(1));
        let identity = skate_net::blob::Identity { hash: [0xd3; 32], size: 100 };
        state.exchange.ready.insert(10, (identity, vec![COMPRESSED]));
        take_updates(&mut state, &mut lobby, 0);
        assert!(!state.seen.contains_key(&10), "not marked taken");
        assert!(!state.exchange.ready.contains_key(&10), "so the next delivery of it counts");
    }
    /// Review 11-07 (I6, m7): a model checked before and worn again is paced like a new one (alternating two approved
    /// models made every player reload one every 2 s), and the blob layer lets its bytes go once it's taken.
    #[test]
    fn a_known_model_worn_again_waits_its_turn_and_frees_its_bytes() {
        let model: Vec<u8> = std::iter::once(COMPRESSED).chain((0..5000u32).map(|i| (i * 7) as u8)).collect();
        let mut lobby = holding(&model);
        let identity = lobby.blobs.ready(10).unwrap().0.clone();
        let hash = identity.hash;
        let mut state = Appearances::default();
        state.cached.insert(hash, Look::Imported("online-characters://x.glb".into()));
        state.exchange.remember(identity.clone());
        state.exchange.ready.insert(10, (identity, vec![]));
        started(&mut state.pace, 10, 1000);
        take_updates(&mut state, &mut lobby, 2000);
        assert!(!state.looks.contains_key(&10), "waits for its player's pace");
        take_updates(&mut state, &mut lobby, 1000 + PACE_MS);
        assert!(matches!(state.looks.get(&10), Some((_, Look::Imported(_)))), "then it shows");
        assert!(!paced(&state.pace, 10, 1001 + PACE_MS), "and counts as that player's check");
        assert_eq!(lobby.blobs.ready(10).map(|(_, bytes)| bytes.len()), Some(0), "its bytes are let go");
    }
    /// Review 11-07 (m8): a model a second player waits on (its check queued) keeps its file and cached look when the
    /// first wearer lets it go: leaving, drawn stock for the lobby budget, or making room in the cache.
    #[test]
    fn a_model_a_second_player_waits_on_stays_when_the_first_lets_it_go() {
        let mut state = Appearances::default();
        std::fs::create_dir_all(cache_directory()).unwrap();
        let file = |h: &[u8; 32]| cache_directory().join(cache_name(h));
        let (left, stock) = ([0xd4; 32], [0xd5; 32]);
        for (peer, waiting, h) in [(6, 7, left), (8, 9, stock)] {
            std::fs::write(file(&h), b"model").unwrap();
            state.exchange.ready.insert(waiting, (skate_net::blob::Identity { hash: h, size: 5 }, vec![COMPRESSED]));
            state.exchange.ready.insert(peer, (skate_net::blob::Identity { hash: h, size: 5 }, vec![]));
        }
        state.looks.insert(6, (left, Look::Imported(String::new())));
        state.cached.insert(left, Look::Imported(String::new()));
        release(&mut state, 6);
        assert!(file(&left).exists() && state.cached.contains_key(&left), "player 7 still waits on it");
        state.costs.insert(stock, Cost { pixels: LOBBY_PIXELS + 1, elements: 0 });
        accept(&mut state, 8, stock, Ok(Look::Imported("online-characters://x.glb".into())));
        assert_eq!(state.looks[&8].1, Look::Stock);
        assert!(file(&stock).exists() && state.cached.contains_key(&stock), "player 9 still waits on it");
        assert!(in_use(&state).contains(&left) && in_use(&state).contains(&stock), "making room keeps both");
        for h in [left, stock] {
            let _ = std::fs::remove_file(file(&h));
        }
    }
    #[test]
    #[ignore = "requires an owned imported GLB via SKATE_ONLINE_TEST_GLB"]
    fn online_appearance_accepts_owned_import() {
        let path = std::env::var("SKATE_ONLINE_TEST_GLB").unwrap();
        validate_glb(&std::fs::read(path).unwrap()).unwrap();
    }
}
