//! Persistent local visual characters. Import and ECS publication are separate transactions.
use bevy::{
    asset::{
        LoadState,
        io::{AssetSourceBuilder, file::FileAssetReader},
    },
    gltf::Gltf,
    input::mouse::{MouseScrollUnit, MouseWheel},
    mesh::skinning::SkinnedMesh,
    prelude::*,
    scene::SceneInstance,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Instant,
};

const COLUMNS: usize = 3;
const CARD_HEIGHT: f32 = 246.;
const ROW_HEIGHT: f32 = CARD_HEIGHT + 10.;
#[derive(Clone, Deserialize)]
pub(crate) struct Entry {
    version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    native: Option<NativeCharacter>,
    /// The importer's verdict: false, too big to go online (None: an entry from before it).
    #[serde(default)]
    online: Option<bool>,
    /// The online-copy rules its online.glb was made under (the importer's ONLINE_VERSION; None: before them).
    #[serde(default)]
    online_version: Option<u32>,
    #[serde(skip)]
    asset_prefix: String,
}
/// tools/mixamo_to_skate library_import.ONLINE_VERSION: copies made under older rules (11-04/05: every stock image, no
/// 32-image cap) are refused by others' games, so the start-up refresh makes them again (review 11-07, I5).
const ONLINE_VERSION: u32 = 2;
impl Entry {
    fn asset_path(&self, file: &str) -> String {
        let prefix = if self.asset_prefix.is_empty() {
            "characters://"
        } else {
            &self.asset_prefix
        };
        format!("{prefix}entries/{}/{file}", self.id)
    }
}
/// A Custom Models menu row's model.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuEntry {
    pub id: String,
    pub name: String,
    /// Its preview.png on disk (the movie's thumbnail loader reads .png paths).
    pub thumbnail: String,
    pub imported: bool,
    pub worn: bool,
}
#[derive(Clone, Deserialize)]
struct NativeCharacter {
    key: String,
    category: String,
}
pub(crate) fn native_animation_style(key: &str) -> &'static str {
    // TU3 GetCACSettings 82590BE0..82590DBC; other Marquees use Aggressive.
    match key {
        "danny_way" => "DannyWay",
        "mike_carroll" => "MikeCarroll",
        "pj_ladd" => "PJLadd",
        "jason_dill" => "JasonDill",
        "jerry_hsu" => "JerryHsu",
        "rob_dyrdek" => "RobDyrdek",
        _ => "Aggressive",
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Selection {
    version: u32,
    selected: Option<String>,
}
struct Pending {
    id: String,
    root: Entity,
    asset: Handle<Gltf>,
    started: Instant,
    /// Saved as the selection once worn (false: Party Play's per-player looks).
    save: bool,
}
struct Import {
    child: Child,
    result: PathBuf,
    started: Instant,
}
#[derive(Component)]
pub(crate) struct CustomModelRoot;
#[derive(Component)]
pub(crate) struct NativeModelRoot(pub String);
#[derive(Component)]
struct Panel;
#[derive(Component)]
struct Action(usize);
#[derive(Component)]
struct ModelScroll;

#[derive(Resource, Default)]
pub(crate) struct CustomModels {
    pub open: bool,
    just_opened: bool,
    pub active: Option<String>,
    /// The choice selection.json names (read at start-up, kept by each save): a failed load puts it back on.
    saved: Option<String>,
    entries: Vec<Entry>,
    directory: PathBuf,
    native_directory: PathBuf,
    native_prefix: String,
    request: Option<Option<String>>,
    /// The request is Party Play's (`wear`): not saved as the selection.
    transient: bool,
    pending: Option<Pending>,
    active_root: Option<Entity>,
    /// The worn model's scene was spawned again ([`respawned`]): its new joints need binding.
    rebind: bool,
    stock_visibility: Vec<(Entity, Visibility)>,
    import: Option<Import>,
    /// The background job making old entries' online copies ([`CustomModels::refresh_online`]), once a run.
    refresh: Option<Import>,
    refreshed: bool,
    /// The entry an import just made: the menu offers to name it (create_skater).
    pub(crate) imported_now: Option<String>,
    status: String,
    selected: usize,
    scroll: f32,
    filter: usize,
    dirty: bool,
}
impl CustomModels {
    pub(crate) fn online_selection(&self) -> Option<(Option<String>, PathBuf)> {
        let e = self
            .entries
            .iter()
            .find(|e| Some(&e.id) == self.active.as_ref())?;
        let folder = self.folder(e);
        // Custom models (user 11-04): an import goes out as its online copy (textures shrunk) when it has one.
        let online = folder.join("online.glb");
        let file = if e.native.is_none() && online.is_file() { online } else { folder.join("character.glb") };
        Some((e.native.as_ref().map(|n| n.key.clone()), file))
    }
    /// An entry's folder on disk: the personal library's, or the installed roster's.
    fn folder(&self, e: &Entry) -> PathBuf {
        let directory = if e.asset_prefix.is_empty() { &self.directory } else { &self.native_directory };
        directory.join("entries").join(&e.id)
    }
    pub(crate) fn online_native_path(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.native.as_ref().is_some_and(|n| n.key == key))
            .map(|e| e.asset_path("character.glb"))
    }
    pub(crate) fn native_style(&self) -> Option<&'static str> {
        self.active
            .as_ref()
            .and_then(|id| self.entries.iter().find(|e| &e.id == id))
            .and_then(|e| e.native.as_ref())
            .map(|n| native_animation_style(&n.key))
    }
    /// An imported entry's folder (never a pro's, never outside the library).
    fn personal_entry(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) || !self.entries.iter().any(|e| e.id == id && e.native.is_none()) {
            return Err("That model isn't in your library.".into());
        }
        Ok(self.directory.join("entries").join(id))
    }
    fn rediscover(&mut self) {
        self.entries = discover_all(&self.directory, &self.native_directory, &self.native_prefix);
        self.dirty = true;
    }
    pub(crate) fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(NAME_MAX).collect();
        if name.is_empty() {
            return Err("Type a name for the model.".into());
        }
        let entry = self.personal_entry(id)?;
        let manifest = entry.join("manifest.json");
        let mut data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        data.as_object_mut().ok_or("The model's manifest.json is not an object.")?.insert("name".into(), name.into());
        let temporary = entry.join("manifest.tmp");
        std::fs::write(&temporary, serde_json::to_vec_pretty(&data).unwrap()).map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, &manifest).map_err(|e| e.to_string())?;
        self.rediscover();
        Ok(())
    }
    pub(crate) fn delete(&mut self, id: &str) -> Result<(), String> {
        let entry = self.personal_entry(id)?;
        // Worn, asked for or loading (the menu's highlight puts each model on): it comes off, and "no model" is not saved
        // over the player's choice (review, 11-05).
        if self.wearing() == Some(id) {
            (self.request, self.transient) = (Some(None), true);
        }
        // A folder already gone counts as deleted; whatever happened, the list is read again (no stale tile).
        let removed = std::fs::remove_dir_all(&entry)
            .or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e.to_string()) });
        self.rediscover();
        match removed {
            Err(_) => self.status = "That model couldn't be deleted.".into(),
            // The player's choice itself: "no model" saved, so the same file imported again isn't worn at the next start.
            Ok(()) if self.saved.as_deref() == Some(id) => self.save_choice(None),
            Ok(()) => (),
        }
        removed
    }
    /// Starts an import of `file` (None: the importer's file picker), named `name` (None: the file's name).
    pub(crate) fn import_file(&mut self, file: Option<PathBuf>, name: Option<String>, reference: &Path) {
        if self.import.is_some() {
            return;
        }
        self.status = match start_import(&self.directory, reference, file.as_deref(), name.as_deref()) {
            Ok(job) => {
                self.import = Some(job);
                match &file {
                    None => "Choose a model in the file picker.".into(),
                    Some(_) => "Importing your model. This can take a moment.".into(),
                }
            }
            Err(e) => e,
        };
        self.dirty = true;
    }
    /// Old library entries (before online copies) get theirs made once a run, in the background.
    pub(crate) fn refresh_online(&mut self, reference: &Path) {
        if self.refreshed || self.import.is_some() {
            return;
        }
        self.refreshed = true;
        if self.entries.iter().any(|e| needs_online_copy(e, &self.folder(e))) {
            if let Ok(job) = start_job(&self.directory, reference, &["--refresh-online".as_ref(), self.directory.as_os_str()]) {
                self.refresh = Some(job);
            }
        }
    }
    /// Online, the worn import's look waits while the start-up refresh makes its online copy (review I2, 11-05).
    pub(crate) fn online_copy_pending(&self) -> bool {
        self.refresh.is_some()
            && self.entries.iter().find(|e| Some(&e.id) == self.active.as_ref()).is_some_and(|e| needs_online_copy(e, &self.folder(e)))
    }
    /// The start-up refresh ended: its result file goes, and the list is read again (its copies' verdicts and versions,
    /// review 11-07 I5).
    fn refresh_done(&mut self) {
        if let Some(job) = self.refresh.take() {
            let _ = std::fs::remove_file(job.result);
        }
        self.rediscover();
    }
    pub(crate) fn status(&self) -> &str {
        &self.status
    }
    pub(crate) fn importing(&self) -> bool {
        self.import.is_some()
    }
    /// A file dropped on the window: imported while the Custom Models menu is open. True if an import started.
    pub(crate) fn dropped(&mut self, path: &Path, reference: &Path) -> bool {
        if !self.open || self.import.is_some() {
            return false;
        }
        let supported = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .is_some_and(|e| SUPPORTED.contains(&e.as_str()));
        if !supported {
            self.status = UNSUPPORTED.into();
            self.dirty = true;
            return false;
        }
        self.import_file(Some(path.to_owned()), None, reference);
        self.import.is_some()
    }
    /// Custom Models menu rows (create_skater): imports first, then pros and specials, each with its preview file.
    pub(crate) fn entries_for_menu(&self) -> Vec<MenuEntry> {
        let wearing = self.wearing();
        let (imports, roster): (Vec<&Entry>, Vec<&Entry>) = self.entries.iter().partition(|e| e.native.is_none());
        imports
            .into_iter()
            .chain(roster)
            .map(|e| MenuEntry {
                id: e.id.clone(),
                name: e.name.clone(),
                thumbnail: self.folder(e).join("preview.png").to_string_lossy().into_owned(),
                imported: e.native.is_none(),
                worn: wearing == Some(e.id.as_str()),
            })
            .collect()
    }
    /// The model the skater wears, or is being dressed in (asked for, or loading); None: the player's own skater.
    pub(crate) fn wearing(&self) -> Option<&str> {
        match &self.request {
            Some(request) => request.as_deref(),
            None => self.pending.as_ref().map(|p| p.id.as_str()).or(self.active.as_deref()),
        }
    }
    /// Wear `id` (None: the player's own skater) and save it as the selection: the menu's A.
    pub(crate) fn choose(&mut self, id: Option<String>) {
        // Worn already (the highlight put it on): only the choice is saved.
        if !self.busy() && id == self.active {
            self.save_choice(id);
            return;
        }
        (self.request, self.transient) = (Some(id), false);
    }
    /// Save `selected` as the player's choice (selection.json), kept as `saved`; a failure says so plainly.
    fn save_choice(&mut self, selected: Option<String>) {
        match save_selection(&self.directory, selected.clone()) {
            Ok(()) => self.saved = selected,
            Err(e) => {
                warn!("Custom model selection not saved: {e}");
                self.status = "Your choice couldn't be saved.".into();
            }
        }
    }
    /// A model is being put on (asked for or loading): online, the look waits for it (appearance::sync).
    pub(crate) fn busy(&self) -> bool {
        self.request.is_some() || self.pending.is_some()
    }
    /// Imported (non-native) models as (id, name), in the panel's order (Party Play's own skaters).
    pub(crate) fn imported(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().filter(|e| e.native.is_none()).map(|e| (e.id.as_str(), e.name.as_str()))
    }
    fn visible_entries(&self) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|e| match self.filter {
                1 => e.native.as_ref().is_some_and(|n| n.category == "Pro"),
                2 => e.native.as_ref().is_some_and(|n| n.category == "Special"),
                3 => e.native.is_none(),
                _ => true,
            })
            .collect()
    }
    pub fn begin(&mut self) {
        self.open = true;
        self.just_opened = true;
        self.dirty = true;
    }
    pub fn request_stock(&mut self) {
        self.request = Some(None);
    }
    /// Party Play: wear an entry (None: the player's own skater) without saving it as the selection.
    pub(crate) fn wear(&mut self, id: Option<String>) {
        // Asked for but not loading yet counts too: B on the frame a highlight asked for a model still puts this back.
        if id != self.active || self.busy() {
            (self.request, self.transient) = (Some(id), true);
        }
    }
    /// Model `id` failed to load. With the menu closed the saved choice goes back on (the player's own skater when it
    /// is the one that failed), so a browsed model never stays on and goes online. In a Party Play turn (`party`) the
    /// turn's player keeps the skater.
    fn load_failed(&mut self, id: &str, party: bool) {
        let back = self.saved.clone().filter(|saved| saved != id);
        if self.open || party || back == self.active {
            self.status = "That model couldn't be loaded, so your skater is unchanged.".into();
            return;
        }
        self.status = if back.is_some() {
            "That model couldn't be loaded, so your saved one is back on."
        } else {
            "That model couldn't be loaded, so your own skater is back on."
        }
        .into();
        (self.request, self.transient) = (Some(back), true);
    }
    /// An import too big to go online (its manifest's "online": false): other players see the default skater.
    pub(crate) fn too_big_online(&self, id: &str) -> bool {
        self.entries.iter().any(|e| e.id == id && e.online == Some(false))
    }
    /// An import made entry `id`: the list shows it and the open menu names it (create_skater). Its name, once listed.
    fn import_finished(&mut self, id: &str) -> Option<String> {
        let index = self.entries.iter().position(|e| e.id == id)?;
        let entry = self.entries[index].clone();
        self.filter = 0;
        self.selected = index + 4;
        self.scroll = (index / COLUMNS) as f32 * ROW_HEIGHT;
        // Named in the open menu (create_skater, take_imported): not worn under another model's page or its popup.
        if self.open {
            self.imported_now = Some(entry.id);
        }
        Some(entry.name)
    }
    /// The import just made, for the open menu's grid to name (create_skater): worn there as a preview, kept only when
    /// the player picks Wear.
    pub(crate) fn take_imported(&mut self) -> Option<String> {
        let id = self.imported_now.take()?;
        self.wear(Some(id.clone()));
        Some(id)
    }
    #[cfg(test)]
    pub(crate) fn requested(&self) -> Option<Option<String>> {
        self.request.clone()
    }
    /// The request is a preview (`wear`), not the saved selection.
    #[cfg(test)]
    pub(crate) fn transient(&self) -> bool {
        self.transient
    }
    /// A roster of one native entry `id` for character `key` (tests outside this file).
    #[cfg(test)]
    pub(crate) fn with_native(id: &str, key: &str) -> Self {
        let native = NativeCharacter { key: key.into(), category: "Pro".into() };
        let entry = Entry {
            version: 1,
            id: id.into(),
            name: key.into(),
            native: Some(native),
            online: None,
            online_version: None,
            asset_prefix: "native://".into(),
        };
        Self { entries: vec![entry], ..default() }
    }
    /// The entry converted from a native roster character (party_play::PROS keys).
    pub(crate) fn native_entry(&self, key: &str) -> Option<String> {
        self.entries.iter().find(|e| e.native.as_ref().is_some_and(|n| n.key == key)).map(|e| e.id.clone())
    }
    /// An entry's model, as the asset server loads it.
    pub(crate) fn entry_path(&self, id: &str) -> Option<String> {
        self.entries.iter().find(|e| e.id == id).map(|e| e.asset_path("character.glb"))
    }
}
/// An import from before online copies goes online as its online copy only (its full model is usually too big to go):
/// the start-up refresh makes that copy (or remakes one from before ONLINE_VERSION), and a worn one waits meanwhile
/// (review I2, 11-05; review I5, 11-07).
fn needs_online_copy(e: &Entry, folder: &Path) -> bool {
    e.native.is_none()
        && !(folder.join("online.glb").is_file() && e.online_version.is_some_and(|v| v >= ONLINE_VERSION))
}
pub(crate) fn library_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Skate3RustEngine/custom-characters")
}
pub(crate) fn register_source(app: &mut App) {
    let cache = crate::multiplayer::appearance::cache_directory().to_owned();
    app.register_asset_source(
        "online-characters",
        AssetSourceBuilder::new(move || Box::new(FileAssetReader::new(cache.clone()))),
    );
    let directory = library_path();
    app.register_asset_source(
        "characters",
        AssetSourceBuilder::new(move || Box::new(FileAssetReader::new(directory.clone()))),
    );
}
fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn discover(directory: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(directory.join("entries"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|folder| {
            let id = folder.file_name().to_string_lossy().into_owned();
            if !valid_id(&id) || !folder.file_type().ok()?.is_dir() {
                return None;
            }
            let path = folder.path();
            let data = std::fs::read(path.join("manifest.json")).ok()?;
            if data.len() > 65536 {
                return None;
            }
            let mut entry: Entry = serde_json::from_slice(&data).ok()?;
            if entry.version != 1
                || entry.id != id
                || !path.join("character.glb").is_file()
                || !path.join("preview.png").is_file()
            {
                return None;
            }
            entry.name = entry
                .name
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            Some(entry)
        })
        .collect();
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    entries
}
fn discover_all(directory: &Path, native_directory: &Path, native_prefix: &str) -> Vec<Entry> {
    let mut entries = discover(directory);
    for mut native in discover(native_directory)
        .into_iter()
        .filter(|e| e.native.is_some())
    {
        entries.retain(|entry| entry.id != native.id);
        native.asset_prefix = native_prefix.to_owned();
        entries.push(native);
    }
    entries.sort_by_key(|e| (e.name.to_lowercase(), e.id.clone()));
    entries
}
fn save_selection(directory: &Path, selected: Option<String>) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let temporary = directory.join("selection.tmp");
    std::fs::write(
        &temporary,
        serde_json::to_vec(&Selection {
            version: 1,
            selected,
        })
        .unwrap(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(temporary, directory.join("selection.json")).map_err(|e| e.to_string())
}
pub(crate) struct CustomModelsPlugin;
impl Plugin for CustomModelsPlugin {
    fn build(&self, app: &mut App) {
        let directory = library_path();
        let assets = &app.world().resource::<crate::config::Config>().asset_root;
        let native_directory =
            crate::customiser_parts::asset_directory(assets).join("native-roster");
        let native_prefix = format!(
            "{}/",
            native_directory
                .strip_prefix(assets)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        );
        let entries = discover_all(&directory, &native_directory, &native_prefix);
        let saved = std::fs::read(directory.join("selection.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Selection>(&b).ok())
            .filter(|s| s.version == 1)
            .and_then(|s| s.selected)
            .filter(|id| entries.iter().any(|e| &e.id == id));
        app.insert_resource(CustomModels {
            open: false,
            just_opened: false,
            active: None,
            entries,
            directory,
            native_directory,
            native_prefix,
            request: saved.clone().map(Some),
            saved,
            transient: false,
            pending: None,
            active_root: None,
            rebind: false,
            stock_visibility: vec![],
            import: None,
            refresh: None,
            refreshed: false,
            imported_now: None,
            status: String::new(),
            selected: 0,
            scroll: 0.,
            filter: 0,
            dirty: true,
        })
        .add_systems(PreUpdate, interact.after(crate::graphics_menu::MenuInput))
        .add_systems(
            Update,
            (poll_import, publish, draw)
                .chain()
                .before(crate::customiser_parts::update)
                .before(crate::app::FrameSet::Animation),
        )
        .add_systems(Update, drop_files)
        .add_systems(Last, stop_import)
        .add_observer(respawned);
    }
}
/// User 11-03 (Party Play: player 3's pro T-posed on their turn): a puppet showed this model from its Scene0 alone, so
/// Bevy freed the glb's root; `publish` loading the root again replaces the scene a frame after binding the old joints
/// (the mechanism: customiser_parts::respawned). `publish` binds the new joints next frame.
fn respawned(ready: On<bevy::scene::SceneInstanceReady>, mut state: ResMut<CustomModels>) {
    if state.active_root == Some(ready.entity) {
        state.rebind = true;
    }
}
fn interact(
    mut state: ResMut<CustomModels>,
    keys: Res<ButtonInput<KeyCode>>,
    nav: Res<crate::customiser::Navigation>,
    buttons: Query<(&Interaction, &Action), Changed<Interaction>>,
    mut wheel: MessageReader<MouseWheel>,
    mut scroll_nodes: Query<(&mut ScrollPosition, &ComputedNode), With<ModelScroll>>,
    config: Res<crate::config::Config>,
    manifest: Res<crate::assets::AssetManifest>,
    customiser: Option<Res<crate::customiser::Customiser>>,
) {
    // User 11-04: the menu is the Create-a-Skater screen's (create_skater); this panel stands in when that can't show.
    if !state.open || customiser.is_some_and(|c| !c.fallback) {
        wheel.clear();
        return;
    }
    for event in wheel.read() {
        let amount = if event.unit == MouseScrollUnit::Line {
            event.y * 48.
        } else {
            event.y
        };
        for (mut position, computed) in &mut scroll_nodes {
            let limit = ((computed.content_size().y - computed.size().y)
                * computed.inverse_scale_factor())
            .max(0.);
            state.scroll = (state.scroll - amount).clamp(0., limit);
            position.y = state.scroll;
        }
    }
    if state.just_opened {
        state.just_opened = false;
        return;
    }
    if keys.just_pressed(KeyCode::Escape) || nav.pressed & (0x2000 | 0x10) != 0 {
        state.open = false;
        state.dirty = true;
        return;
    }
    let count = state.visible_entries().len() + 4;
    let previous = state.selected;
    if keys.just_pressed(KeyCode::ArrowUp) || nav.pressed & 1 != 0 {
        state.selected = if state.selected >= 4 + COLUMNS {
            state.selected - COLUMNS
        } else {
            state.selected.saturating_sub(1)
        };
    }
    if keys.just_pressed(KeyCode::ArrowDown) || nav.pressed & 2 != 0 {
        state.selected =
            (state.selected + if state.selected >= 4 { COLUMNS } else { 1 }).min(count - 1);
    }
    if keys.just_pressed(KeyCode::ArrowLeft) || nav.pressed & 4 != 0 {
        state.selected = state.selected.saturating_sub(1);
    }
    if keys.just_pressed(KeyCode::ArrowRight) || nav.pressed & 8 != 0 {
        state.selected = (state.selected + 1).min(count - 1);
    }
    if previous != state.selected {
        if state.selected >= 4 {
            let top = ((state.selected - 4) / COLUMNS) as f32 * ROW_HEIGHT;
            let height = scroll_nodes
                .iter()
                .next()
                .map(|(_, n)| n.size().y * n.inverse_scale_factor())
                .unwrap_or(400.);
            state.scroll = state
                .scroll
                .min(top)
                .max(top + CARD_HEIGHT - height)
                .max(0.);
        }
        state.dirty = true;
    }
    let mut action = if keys.just_pressed(KeyCode::Enter) || nav.pressed & 0x1000 != 0 {
        Some(state.selected)
    } else {
        None
    };
    for (interaction, button) in &buttons {
        if *interaction == Interaction::Pressed {
            action = Some(button.0);
        }
    }
    if let Some(action) = action {
        state.selected = action;
        match action {
            0 if state.import.is_none() => state.import_file(None, None, &reference(&config, &manifest)),
            1 => state.request_stock(),
            2 => {
                state.filter = (state.filter + 1) % 4;
                state.scroll = 0.;
            }
            3 => state.open = false,
            action if action >= 4 => {
                if let Some(entry) = state.visible_entries().get(action - 4) {
                    state.request = Some(Some(entry.id.clone()));
                }
            }
            _ => (),
        }
        state.dirty = true;
    }
}
fn start_import(directory: &Path, reference: &Path, file: Option<&Path>, name: Option<&str>) -> Result<Import, String> {
    let mut args: Vec<&std::ffi::OsStr> = vec!["--library-import".as_ref(), directory.as_os_str()];
    if let Some(name) = name {
        args.extend([std::ffi::OsStr::new("--name"), std::ffi::OsStr::new(name)]);
    }
    if let Some(file) = file {
        args.push(file.as_os_str());
    }
    start_job(directory, reference, &args)
}
/// The importer (support/skate3setup.exe --character-import) with `args`, its result in the library's jobs folder.
fn start_job(directory: &Path, reference: &Path, args: &[&std::ffi::OsStr]) -> Result<Import, String> {
    let executable = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or("Missing game directory")?
        .join("support/skate3setup.exe");
    if !executable.is_file() {
        return Err("Character importer is missing. Restore support/skate3setup.exe from the complete Windows package.".into());
    }
    let jobs = directory.join("jobs");
    std::fs::create_dir_all(&jobs).map_err(|e| e.to_string())?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let result = jobs.join(format!("{}-{nonce}.json", std::process::id()));
    let mut command = Command::new(&executable);
    // Preserve optional calibration from earlier local Custom Models builds.
    let profile = executable
        .parent()
        .unwrap()
        .join("custom-models/calibration.json");
    command.arg("--character-import");
    if profile.is_file() {
        command.arg("--profile").arg(profile);
    }
    command
        .arg("--reference")
        .arg(reference)
        .arg("--result")
        .arg(&result)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let child = command
        .spawn()
        .map_err(|e| format!("Could not open importer: {e}"))?;
    Ok(Import {
        child,
        result,
        started: Instant::now(),
    })
}
fn poll_import(mut state: ResMut<CustomModels>) {
    if state.refresh.as_mut().is_some_and(|job| !matches!(job.child.try_wait(), Ok(None))) {
        state.refresh_done();
    }
    let Some(job) = state.import.as_mut() else {
        return;
    };
    if job.started.elapsed().as_secs() > 900 {
        let _ = job.child.kill();
    }
    let finished = match job.child.try_wait() {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(_) => true,
    };
    if !finished {
        return;
    }
    let job = state.import.take().unwrap();
    let reply = std::fs::read(&job.result)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let _ = std::fs::remove_file(&job.result);
    state.rediscover();
    let mut name = None;
    if reply.as_ref().is_some_and(|r| r["status"] == "ready") {
        name = state.import_finished(reply.as_ref().unwrap()["id"].as_str().unwrap_or(""));
    }
    state.status = import_status(reply.as_ref(), name.as_deref());
    state.dirty = true;
}
fn restore_stock(
    state: &mut CustomModels,
    parts: &mut crate::customiser_parts::Parts,
    animation: &mut crate::animation::AnimationStatus,
    scenes: &mut Query<(Entity, &ChildOf, &mut Visibility), With<SceneRoot>>,
) {
    for (e, visibility) in state.stock_visibility.drain(..) {
        if let Ok((_, _, mut v)) = scenes.get_mut(e) {
            *v = visibility;
        }
    }
    state.active = None;
    parts.applied = serde_json::Value::Null;
    *animation = default();
}
fn publish(
    mut commands: Commands,
    mut state: ResMut<CustomModels>,
    server: Res<AssetServer>,
    skater: Res<crate::physics::SkaterRuntime>,
    mut animation: ResMut<crate::animation::AnimationStatus>,
    mut parts: ResMut<crate::customiser_parts::Parts>,
    roots: Query<Entity, With<crate::world::PlayerRoot>>,
    spawner: Res<SceneSpawner>,
    instances: Query<&SceneInstance>,
    skins: Query<(Entity, &SkinnedMesh)>,
    nodes: Query<(&Name, &Transform)>,
    parents: Query<&ChildOf>,
    mut scenes: Query<(Entity, &ChildOf, &mut Visibility), With<SceneRoot>>,
    party: Option<Res<crate::party_play::PartyPlay>>,
) {
    let Ok(player) = roots.single() else {
        return;
    };
    if let Some(request) = state.request.take() {
        let save = !std::mem::take(&mut state.transient);
        if let Some(p) = state.pending.take() {
            commands.entity(p.root).despawn();
        }
        match request {
            None => {
                if let Some(root) = state.active_root.take() {
                    commands.entity(root).despawn();
                }
                // Visibility was owned by the alternate character while active.
                // Reapply the current outfit even if its saved JSON is unchanged.
                restore_stock(&mut state, &mut parts, &mut animation, &mut scenes);
                if save {
                    state.save_choice(None);
                }
            }
            Some(id)
                if state.active.as_ref() != Some(&id)
                    && state.entries.iter().any(|e| e.id == id) =>
            {
                let path = state
                    .entries
                    .iter()
                    .find(|e| e.id == id)
                    .unwrap()
                    .asset_path("character.glb");
                // Drawn, never read: its textures keep no RAM copy after upload (4 MB a 1024x1024 one; RAM work
                // 11-07), as other players' models and the maps. Both loads take the same settings.
                let asset = crate::customiser_parts::load_gltf(&server, path.clone().into(), true);
                let root = commands
                    .spawn((
                        CustomModelRoot,
                        Transform::default(),
                        Visibility::Hidden,
                        SceneRoot(crate::customiser_parts::load_gltf(
                            &server,
                            GltfAssetLabel::Scene(0).from_asset(path),
                            true,
                        )),
                    ))
                    .id();
                commands.entity(player).add_child(root);
                if let Some(native) = state
                    .entries
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| e.native.as_ref())
                {
                    commands
                        .entity(root)
                        .insert(NativeModelRoot(native.key.clone()));
                }
                state.pending = Some(Pending {
                    id,
                    root,
                    asset,
                    started: Instant::now(),
                    save,
                });
            }
            // Worn already (a preview the player then chose): only the choice is saved.
            Some(id) if save && state.active.as_ref() == Some(&id) => state.save_choice(Some(id)),
            _ => (),
        }
        state.dirty = true;
    }
    if state.rebind {
        state.rebind = false;
        let names = crate::animation::with_face(&skater.animation.evaluator.frames.bone_names);
        match state.active_root.map(|root| crate::animation::AnimationStatus::for_scene(root, &names, &skins, &nodes, &parents)) {
            Some(Ok(bindings)) => seed_rig(&mut commands, &skater, bindings, &mut animation),
            Some(Err(e)) => warn!("Custom model spawned again, not rebound: {e}"),
            None => (),
        }
    }
    let Some(p) = state.pending.as_ref() else {
        return;
    };
    let error = match server.get_load_state(p.asset.id()) {
        Some(LoadState::Failed(e)) => Some(format!("Could not load model: {e}")),
        _ if p.started.elapsed().as_secs() > 120 => Some("Character loading timed out.".into()),
        _ => None,
    };
    let prepared = if let Some(error) = error {
        Some(Err(error))
    } else if server.is_loaded_with_dependencies(p.asset.id())
        && instances
            .get(p.root)
            .is_ok_and(|i| spawner.instance_is_ready(**i))
    {
        Some(crate::animation::AnimationStatus::for_scene(
            p.root,
            &crate::animation::with_face(&skater.animation.evaluator.frames.bone_names),
            &skins,
            &nodes,
            &parents,
        ))
    } else {
        None
    };
    let Some(prepared) = prepared else {
        return;
    };
    let pending = state.pending.take().unwrap();
    match prepared {
        Err(error) => {
            commands.entity(pending.root).despawn();
            warn!("Custom model not worn: {error}");
            state.load_failed(&pending.id, party.is_some_and(|p| p.active));
        }
        Ok(bindings) => {
            if state.active_root.is_none() {
                for (entity, parent, mut visibility) in &mut scenes {
                    if parent.parent() == player && entity != pending.root {
                        state.stock_visibility.push((entity, *visibility));
                        *visibility = Visibility::Hidden;
                    }
                }
            }
            if let Some(old) = state.active_root.replace(pending.root) {
                commands.entity(old).despawn();
            }
            if let Ok((_, _, mut visibility)) = scenes.get_mut(pending.root) {
                *visibility = Visibility::Inherited;
            }
            seed_rig(&mut commands, &skater, bindings, &mut animation);
            state.active = Some(pending.id.clone());
            if pending.save {
                state.save_choice(Some(pending.id));
            }
        }
    }
    state.dirty = true;
}
/// Seed a model's rig with the skater's pose (even when paused) before it shows, and animate it from now on.
fn seed_rig(
    commands: &mut Commands,
    skater: &crate::physics::SkaterRuntime,
    bindings: crate::animation::AnimationStatus,
    animation: &mut crate::animation::AnimationStatus,
) {
    let pose: Vec<_> = skater.render_pose.iter().copied().map(crate::animation::native_matrix).collect();
    for (joint, transform) in bindings.pose_transforms(&pose) {
        commands.entity(joint).insert(transform);
    }
    *animation = bindings;
}
fn stop_import(mut state: ResMut<CustomModels>, mut exit: MessageReader<AppExit>) {
    if exit.read().next().is_some() {
        if let Some(mut job) = state.import.take() {
            let _ = job.child.kill();
            let _ = job.child.wait();
        }
        if let Some(mut job) = state.refresh.take() {
            let _ = job.child.kill();
            let _ = job.child.wait();
            let _ = std::fs::remove_file(job.result);
        }
    }
}
fn draw(
    mut commands: Commands,
    mut state: ResMut<CustomModels>,
    server: Res<AssetServer>,
    existing: Query<Entity, With<Panel>>,
    customiser: Option<Res<crate::customiser::Customiser>>,
) {
    if !state.dirty {
        return;
    }
    state.dirty = false;
    for e in &existing {
        commands.entity(e).despawn();
    }
    if !state.open || customiser.is_some_and(|c| !c.fallback) {
        return;
    }
    let selected = state.selected;
    commands.spawn((Panel, GlobalZIndex(30), Node { position_type:PositionType::Absolute, width:percent(100), height:percent(100),
        justify_content:JustifyContent::Center, align_items:AlignItems::Center, ..default() }, BackgroundColor(Color::srgba(0.015,0.025,0.04,0.94))))
        .with_children(|root| { root.spawn((Node { width:px(800), height:percent(94), max_width:percent(96), padding:UiRect::all(px(20)),
            flex_direction:FlexDirection::Column, row_gap:px(14), ..default() }, BackgroundColor(Color::srgb(0.035,0.055,0.08))))
            .with_children(|panel| {
                label(panel, "CUSTOM MODELS", 30.);
                label(panel, "Choose a pro, special character, or your own imported model.", 17.);
                panel.spawn(Node { column_gap:px(10), ..default() }).with_children(|bar| {
                    button(bar,0, if state.import.is_some() { "Importing..." } else { "Import model..." },selected);
                    button(bar,2,["Show: All", "Show: Pros", "Show: Specials", "Show: Imported"][state.filter],selected);
                    button(bar,1,if state.active.is_none() { "Stock skater (active)" } else { "Use stock skater" },selected);
                });
                panel.spawn((ModelScroll, ScrollPosition(Vec2::new(0., state.scroll)), Node {
                    display:Display::Grid, grid_template_columns:RepeatedGridTrack::flex(COLUMNS as u16, 1.),
                    grid_auto_rows:vec![GridTrack::px(CARD_HEIGHT)], column_gap:px(10), row_gap:px(10),
                    flex_grow:1., min_height:px(0), overflow:Overflow::scroll_y(), align_content:AlignContent::Start,
                    ..default() })).with_children(|cards| {
                    for (i,entry) in state.visible_entries().into_iter().enumerate() {
                        let action=i+4;
                        cards.spawn((Button,Action(action),Node { min_width:px(0),height:px(CARD_HEIGHT),align_items:AlignItems::Center,padding:UiRect::all(px(6)),flex_direction:FlexDirection::Column,row_gap:px(6), ..default() },
                            BackgroundColor(if selected==action { Color::srgb(0.12,0.3,0.34) } else { Color::srgb(0.075,0.105,0.14) })))
                            .with_children(|card| {
                                card.spawn((ImageNode::new(server.load(entry.asset_path("preview.png"))),Node {width:px(128),height:px(160),..default()}));
                                label(card,&entry.name,15.);
                                if let Some(native) = &entry.native { label(card,&format!("{} · Native",native.category),12.); }
                                if state.active.as_ref()==Some(&entry.id) { label(card,"Equipped",14.); }
                            });
                    }
                    if state.visible_entries().is_empty() { label(cards,"Your imported characters will appear here.",18.); }
                });
                panel.spawn(Node { column_gap:px(10), ..default() }).with_children(|bar| {
                    label(bar,&format!("{} models / Scroll to browse",state.visible_entries().len()),16.);
                    button(bar,3,"Back",selected);
                });
                label(panel,&state.status,16.);
                label(panel,"Up/Down select · Enter/A equip · Escape/B back\nNative characters retain retail animation styles. Imports use your customiser style.",14.);
            }); });
}
fn label(parent: &mut ChildSpawnerCommands, text: &str, size: f32) {
    parent.spawn((
        Text::new(text),
        TextFont {
            font_size: size,
            ..default()
        },
        TextColor(Color::srgb(0.85, 0.91, 0.95)),
    ));
}
fn button(parent: &mut ChildSpawnerCommands, action: usize, text: &str, selected: usize) {
    parent
        .spawn((
            Button,
            Action(action),
            Node {
                padding: UiRect::all(px(10)),
                ..default()
            },
            BackgroundColor(if action == selected {
                Color::srgb(0.12, 0.3, 0.34)
            } else {
                Color::srgb(0.08, 0.12, 0.17)
            }),
        ))
        .with_children(|p| label(p, text, 17.));
}

/// The status line for an importer reply (None: it stopped without one).
fn import_status(reply: Option<&serde_json::Value>, name: Option<&str>) -> String {
    let name = name.unwrap_or("Your model");
    let Some(reply) = reply else {
        return "The importer stopped before finishing.".into();
    };
    match reply["status"].as_str() {
        Some("ready") if reply["online"] == false => {
            format!("{name} is ready. It's too big to use online, so other players will see a default skater.")
        }
        Some("ready") => format!("{name} is ready."),
        Some("cancelled") => "Import cancelled.".into(),
        Some("error") => reply["message"]
            .as_str()
            .unwrap_or("This model couldn't be imported.")
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect(),
        _ => "The importer stopped before finishing.".into(),
    }
}
const SUPPORTED: [&str; 4] = ["fbx", "glb", "gltf", "vrm"];
const UNSUPPORTED: &str = "Only FBX, GLB, glTF and VRM models can be imported.";
/// While the Custom Models menu is open (user 11-04): a file dropped on the game window is imported. Entries from
/// before online copies get theirs made once a run, from start-up (review I2, 11-05: online they go only as the copy).
fn drop_files(
    mut state: ResMut<CustomModels>,
    mut drops: MessageReader<bevy::window::FileDragAndDrop>,
    config: Res<crate::config::Config>,
    manifest: Res<crate::assets::AssetManifest>,
) {
    if !state.refreshed {
        state.refresh_online(&reference(&config, &manifest));
    }
    for event in drops.read() {
        if let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = event {
            state.dropped(path_buf, &reference(&config, &manifest));
        }
    }
}
/// Start > Custom Models (offline and online): the menu in the Create-a-Skater screen, or the old panel alone when
/// that screen is missing or broke.
pub(crate) fn open_menu(models: &mut CustomModels, customiser: &mut crate::customiser::Customiser) {
    models.begin();
    if !customiser.fallback {
        customiser.begin();
    }
}
/// The longest model name.
pub(crate) const NAME_MAX: usize = 64;
/// The stock skater scene the importer fits models to.
pub(crate) fn reference(config: &crate::config::Config, manifest: &crate::assets::AssetManifest) -> PathBuf {
    config.asset_root.join(manifest.0.character_scene.split('#').next().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A personal library in a temp folder with one imported entry, `id` "c" x 64.
    fn library(tag: &str) -> (CustomModels, PathBuf, String) {
        let root = std::env::temp_dir().join(format!("skate-models-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let id = "c".repeat(64);
        let entry = root.join("entries").join(&id);
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(entry.join("manifest.json"), serde_json::to_vec(&serde_json::json!({"version":1,"id":id,"name":"Old name"})).unwrap()).unwrap();
        std::fs::write(entry.join("character.glb"), b"fixture").unwrap();
        std::fs::write(entry.join("preview.png"), b"fixture").unwrap();
        let models = CustomModels { entries: discover(&root), directory: root.clone(), native_directory: root.join("none"), ..default() };
        (models, root, id)
    }
    #[test]
    fn wearing_saves_the_selection() {
        let (mut models, root, id) = library("choose");
        models.choose(Some(id.clone()));
        assert_eq!(models.requested(), Some(Some(id.clone())));
        assert!(!models.transient, "saved as the selection");
        models.active = Some(id.clone());
        models.choose(None);
        assert_eq!(models.requested(), Some(None));
        // Highlighting already put it on (a preview, not saved): A saves it as it is.
        models.request = None;
        models.choose(Some(id.clone()));
        let saved: Selection = serde_json::from_slice(&std::fs::read(root.join("selection.json")).unwrap()).unwrap();
        assert_eq!(saved.selected, Some(id));
        let _ = std::fs::remove_dir_all(root);
    }
    /// Custom models (user 11-04): the online copy goes out when the entry has one; an older entry sends its model.
    #[test]
    fn online_selection_prefers_the_online_copy() {
        let (mut models, root, id) = library("online");
        models.active = Some(id.clone());
        assert!(models.online_selection().unwrap().1.ends_with("character.glb"), "an entry from before online copies");
        std::fs::write(root.join("entries").join(&id).join("online.glb"), b"fixture").unwrap();
        let (native, path) = models.online_selection().unwrap();
        assert_eq!((native, path), (None, root.join("entries").join(&id).join("online.glb")));
        let _ = std::fs::remove_dir_all(root);
    }
    /// Review focus 5: online, the look waits while a model is asked for or loading (a browsed model put back).
    #[test]
    fn a_model_being_put_on_holds_the_online_look() {
        let mut models = CustomModels::default();
        assert!(!models.busy());
        models.wear(Some("a".repeat(64)));
        assert!(models.busy(), "asked for");
        models.request = None;
        assert!(!models.busy());
    }
    #[test]
    fn the_models_menu_opens_in_the_edit_skater_screen_unless_that_fell_back() {
        let mut parts = crate::customiser_parts::Parts::default();
        parts.library.defaults.insert("male".into(), serde_json::json!({}));
        let screen = |fallback| {
            let mut c = crate::customiser::Customiser::for_test(&parts, Vec::new(), "male");
            (c.open, c.fallback) = (false, fallback);
            c
        };
        let (mut models, mut customiser) = (CustomModels::default(), screen(false));
        open_menu(&mut models, &mut customiser);
        assert!(models.open && customiser.open, "the Create-a-Skater screen shows it");
        let (mut models, mut customiser) = (CustomModels::default(), screen(true));
        open_menu(&mut models, &mut customiser);
        assert!(models.open && !customiser.open, "without that screen: the old panel alone");
    }
    #[test]
    fn menu_entries_list_imports_first_with_their_preview_files() {
        let (mut models, root, id) = library("menu");
        models.active = Some(id.clone());
        let rows = models.entries_for_menu();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].imported && rows[0].worn && rows[0].id == id);
        assert!(std::path::Path::new(&rows[0].thumbnail).is_file(), "{}", rows[0].thumbnail);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn rename_writes_the_manifest_name_atomically() {
        let (mut models, root, id) = library("rename");
        models.rename(&id, "  New\u{7}name  ").unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("entries").join(&id).join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["name"], "Newname");
        assert_eq!(manifest["version"], 1, "the rest kept");
        assert_eq!(models.imported().next().unwrap().1, "Newname");
        assert!(!root.join("entries").join(&id).join("manifest.tmp").exists());
        assert!(models.rename(&id, "   ").is_err(), "a blank name is refused");
        assert!(models.rename(&"d".repeat(64), "x").is_err(), "unknown entry");
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn delete_removes_the_entry_and_unwears_it() {
        let (mut models, root, id) = library("delete");
        models.active = Some(id.clone());
        models.delete(&id).unwrap();
        assert!(!root.join("entries").join(&id).exists());
        assert_eq!(models.requested(), Some(None), "back to the default skater");
        assert_eq!(models.imported().count(), 0);
        assert!(models.delete(&"../x".repeat(1)).is_err());
        let _ = std::fs::remove_dir_all(root);
    }
    /// Review (11-05): every Delete in the menu is of the model the highlight put on. It comes off without "no model"
    /// being saved over the player's choice (B then puts their model back as saved), and a load still running stops.
    #[test]
    fn deleting_a_previewed_model_keeps_the_saved_choice() {
        let (mut models, root, id) = library("delete-loading");
        models.wear(Some(id.clone()));
        models.delete(&id).unwrap();
        assert_eq!(models.requested(), Some(None), "asked for (still loading): it comes off");
        assert!(models.transient, "not saved as the choice");
        let _ = std::fs::remove_dir_all(root);
        let (mut models, root, id) = library("delete-previewed");
        models.active = Some(id.clone());
        models.delete(&id).unwrap();
        assert_eq!(models.requested(), Some(None), "worn as a preview: it comes off");
        assert!(models.transient, "not saved as the choice");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Menu audit (11-07): a model that fails to load after the menu closed (Wear, or B putting the entry model back)
    /// must not leave the browsed one on, out online while selection.json names another: the saved choice goes back on,
    /// the player's own skater when the saved one is what failed (never retried). A Party Play turn keeps its look.
    #[test]
    fn a_failed_load_after_the_menu_closed_puts_the_saved_model_back() {
        let (saved, browsed, other) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        let after = |open: bool, party: bool, active: Option<&str>, failed: &str| {
            let mut models = CustomModels { open, active: active.map(str::to_owned), saved: Some(saved.clone()), ..default() };
            models.load_failed(failed, party);
            models
        };
        let models = after(false, false, Some(browsed.as_str()), other.as_str());
        assert_eq!(models.wearing(), Some(saved.as_str()), "the saved choice back on");
        assert!(models.transient, "nothing saved over it");
        assert_eq!(models.status(), "That model couldn't be loaded, so your saved one is back on.");
        assert_eq!(after(false, false, Some(browsed.as_str()), saved.as_str()).wearing(), None, "the saved one failed: the player's own skater");
        assert_eq!(after(false, false, None, saved.as_str()).wearing(), None, "at start-up: not retried");
        assert_eq!(after(true, false, Some(browsed.as_str()), other.as_str()).wearing(), Some(browsed.as_str()), "still browsing: the next highlight decides");
        assert_eq!(after(false, true, Some(browsed.as_str()), other.as_str()).wearing(), Some(browsed.as_str()), "a Party Play turn: its player keeps the skater");
    }
    /// Menu audit (11-07): B on the frame a highlight (or a finished import) asked for another model, before it began
    /// loading: the model the menu opened with stays on and the browsed one never goes on.
    #[test]
    fn putting_the_entry_model_back_wins_over_a_browse_not_yet_loading() {
        let (entry, browsed) = ("a".repeat(64), "b".repeat(64));
        let mut models = CustomModels { active: Some(entry.clone()), ..default() };
        models.wear(Some(browsed.clone()));
        models.wear(Some(entry.clone()));
        assert_eq!(models.wearing(), Some(entry.as_str()));
        let mut models = CustomModels::default();
        models.wear(Some(browsed));
        models.wear(None);
        assert_eq!(models.wearing(), None, "the player's own skater, the same way");
    }
    /// Menu audit (11-07): a model whose folder is already gone counts as deleted, and its tile goes.
    #[test]
    fn deleting_a_model_already_gone_from_disk_removes_its_tile() {
        let (mut models, root, id) = library("delete-gone");
        std::fs::remove_dir_all(root.join("entries").join(&id)).unwrap();
        assert_eq!(models.delete(&id), Ok(()));
        assert_eq!(models.imported().count(), 0, "the list is read again");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Menu audit (11-07): a delete that fails still reads the list again, and says so in one plain sentence.
    #[test]
    fn a_failed_delete_reads_the_list_again_and_says_so_plainly() {
        let (mut models, root, id) = library("delete-fails");
        // A folder that can't be removed: a file in its place (in play, a file another program holds open).
        let entry = root.join("entries").join(&id);
        std::fs::remove_dir_all(&entry).unwrap();
        std::fs::write(&entry, b"not a folder").unwrap();
        assert!(models.delete(&id).is_err());
        assert_eq!(models.status(), "That model couldn't be deleted.");
        assert_eq!(models.imported().count(), 0, "the list is read again");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Menu audit (11-07): deleting the saved model saves "no model", so the same file imported again is not worn at the
    /// next start; deleting a model only browsed keeps the choice (review 11-05).
    #[test]
    fn deleting_the_saved_model_saves_no_model() {
        let choice = |root: &Path| serde_json::from_slice::<Selection>(&std::fs::read(root.join("selection.json")).unwrap()).unwrap().selected;
        let (mut models, root, id) = library("delete-saved");
        models.active = Some(id.clone());
        models.choose(Some(id.clone()));
        assert_eq!(choice(&root), Some(id.clone()));
        models.delete(&id).unwrap();
        assert_eq!(choice(&root), None, "no model saved");
        let _ = std::fs::remove_dir_all(root);
        let (mut models, root, id) = library("delete-browsed");
        let saved = Some("d".repeat(64));
        save_selection(&root, saved.clone()).unwrap();
        models.saved = saved.clone();
        models.active = Some(id.clone());
        models.delete(&id).unwrap();
        assert_eq!(choice(&root), saved, "a browsed model's delete keeps the choice");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Menu audit (11-07): an import finishing under another model's page (or its Delete popup) is not worn there; it
    /// goes on where its name keyboard opens, on the grid (create_skater takes it).
    #[test]
    fn an_import_is_worn_only_where_its_name_keyboard_opens() {
        let (mut models, root, id) = library("import-done");
        models.open = true;
        assert_eq!(models.import_finished(&id).as_deref(), Some("Old name"));
        assert_eq!(models.wearing(), None, "not under another model's page");
        assert_eq!(models.take_imported(), Some(id.clone()), "the grid names it");
        assert_eq!(models.wearing(), Some(id.as_str()), "worn as its name keyboard opens");
        assert!(models.transient, "a preview: Wear keeps it");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Menu audit (11-07): a manifest that is valid JSON but not an object (edited or broken on disk) is refused, not a
    /// crash.
    #[test]
    fn renaming_a_model_whose_manifest_is_not_an_object_is_an_error() {
        let (mut models, root, id) = library("rename-array");
        std::fs::write(root.join("entries").join(&id).join("manifest.json"), b"[]").unwrap();
        assert!(models.rename(&id, "New name").is_err());
        let _ = std::fs::remove_dir_all(root);
    }
    /// Menu audit (11-07): an import too big to go online ("online": false in its manifest) is known, for its page to say
    /// so; an entry from before the flag goes online.
    #[test]
    fn a_model_too_big_for_online_is_known_from_its_manifest() {
        let (mut models, root, id) = library("too-big");
        assert!(!models.too_big_online(&id), "no flag: it goes");
        let manifest = serde_json::json!({"version":1,"id":id,"name":"Old name","online":false});
        std::fs::write(root.join("entries").join(&id).join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        models.rediscover();
        assert!(models.too_big_online(&id));
        let _ = std::fs::remove_dir_all(root);
    }
    /// Review I2 (11-05): an entry from before online copies goes online only as its online copy (its full model is
    /// usually too big): the start-up refresh makes it, and the worn one's look waits while that runs.
    #[test]
    fn an_old_entry_waits_for_its_online_copy_while_the_refresh_runs() {
        let (_, root, id) = library("refresh-wait");
        let folder = root.join("entries").join(&id);
        let entry = || discover(&root).into_iter().find(|e| e.id == id).unwrap();
        assert!(needs_online_copy(&entry(), &folder), "no online copy yet: made, and waited for");
        std::fs::write(folder.join("online.glb"), b"fixture").unwrap();
        let manifest = serde_json::json!({"version":1,"id":id,"name":"Old name","online":true,"online_version":2});
        std::fs::write(folder.join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(!needs_online_copy(&entry(), &folder), "its copy is there");
        let pro: Entry = serde_json::from_value(serde_json::json!({"version":1,"id":"p","name":"Pro","native":{"key":"pro","category":"Pros"}})).unwrap();
        assert!(!needs_online_copy(&pro, &root.join("none")), "a pro never waits");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Review 11-07 (I5): an online copy made before the 11-07 limits (its manifest's online_version under 2) is made
    /// again by the start-up refresh like a missing one (others' games refuse many of them), and the worn one waits.
    #[test]
    fn an_online_copy_from_before_its_limits_is_made_again() {
        let (_, root, id) = library("stale-copy");
        let folder = root.join("entries").join(&id);
        std::fs::write(folder.join("online.glb"), b"fixture").unwrap();
        let entry = || discover(&root).into_iter().find(|e| e.id == id).unwrap();
        assert!(needs_online_copy(&entry(), &folder), "an 11-04 copy: no online_version");
        let manifest = serde_json::json!({"version":1,"id":id,"name":"Old name","online":true,"online_version":1});
        std::fs::write(folder.join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(needs_online_copy(&entry(), &folder), "online_version 1");
        let _ = std::fs::remove_dir_all(root);
    }
    /// Review 11-07 (I5): once the start-up refresh ends, the list is read again, so its copies' verdicts ("too big")
    /// and versions are what the game goes by.
    #[test]
    fn a_finished_refresh_reads_the_list_again() {
        let (mut models, root, id) = library("refresh-done");
        let manifest = serde_json::json!({"version":1,"id":id,"name":"Old name","online":false,"online_version":2});
        std::fs::write(root.join("entries").join(&id).join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        models.refresh_done();
        assert!(models.too_big_online(&id), "the refreshed verdict");
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn dropped_file_outside_the_menu_is_ignored() {
        let (mut models, root, _) = library("drop-closed");
        assert!(!models.dropped(Path::new("C:/somewhere/model.fbx"), Path::new("ref.glb")));
        assert_eq!(models.status(), "");
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn dropped_unsupported_file_gives_the_plain_sentence() {
        let (mut models, root, _) = library("drop-txt");
        models.open = true;
        assert!(!models.dropped(Path::new("C:/somewhere/notes.txt"), Path::new("ref.glb")));
        assert_eq!(models.status(), "Only FBX, GLB, glTF and VRM models can be imported.");
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn import_result_codes_map_to_status_sentences() {
        let ready = serde_json::json!({"status":"ready","id":"x","online":true});
        assert_eq!(import_status(Some(&ready), Some("Steve")), "Steve is ready.");
        let heavy = serde_json::json!({"status":"ready","id":"x","online":false});
        assert_eq!(import_status(Some(&heavy), Some("Steve")),
                   "Steve is ready. It's too big to use online, so other players will see a default skater.");
        let failed = serde_json::json!({"status":"error","code":"no-skeleton","message":"This model has no skeleton. Rig it on Mixamo or AccuRIG first, then import it again."});
        assert_eq!(import_status(Some(&failed), None), "This model has no skeleton. Rig it on Mixamo or AccuRIG first, then import it again.");
        let cancelled = serde_json::json!({"status":"cancelled"});
        assert_eq!(import_status(Some(&cancelled), None), "Import cancelled.");
        assert_eq!(import_status(None, None), "The importer stopped before finishing.");
        let long = serde_json::json!({"status":"error","message":"x\ny".repeat(400)});
        let text = import_status(Some(&long), None);
        assert!(text.len() <= 200 && !text.contains('\n'));
    }
    #[test]
    fn customiser_fresh_roster_combines_with_personal_imports_without_duplicates() {
        let root =
            std::env::temp_dir().join(format!("skate-roster-sources-{}", std::process::id()));
        let personal = root.join("personal");
        let native = root.join("native");
        let pro_id = "a".repeat(64);
        let import_id = "b".repeat(64);
        for (library, id, name, pro) in [
            (&personal, &pro_id, "Legacy pro", true),
            (&personal, &import_id, "My import", false),
            (&native, &pro_id, "Current pro", true),
        ] {
            let entry = library.join("entries").join(id);
            std::fs::create_dir_all(&entry).unwrap();
            std::fs::write(entry.join("manifest.json"), serde_json::to_vec(&serde_json::json!({
                "version":1,"id":id,"name":name,"native":if pro {serde_json::json!({"key":"pro","category":"Pro"})} else {serde_json::Value::Null}
            })).unwrap()).unwrap();
            std::fs::write(entry.join("character.glb"), b"fixture").unwrap();
            std::fs::write(entry.join("preview.png"), b"fixture").unwrap();
        }
        let entries = discover_all(&personal, &native, "private/roster/");
        assert_eq!(entries.len(), 2);
        let pro = entries.iter().find(|e| e.id == pro_id).unwrap();
        assert_eq!(pro.name, "Current pro");
        assert_eq!(
            pro.asset_path("character.glb"),
            format!("private/roster/entries/{pro_id}/character.glb")
        );
        let imported = entries.iter().find(|e| e.id == import_id).unwrap();
        assert_eq!(
            imported.asset_path("preview.png"),
            format!("characters://entries/{import_id}/preview.png")
        );
        assert_eq!(discover(&personal).len(), 2); // No legacy entry was removed.
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn customiser_restore_stock_invalidates_cached_outfit_and_animation() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let player = world.spawn_empty().id();
        let scene = world
            .spawn((SceneRoot(default()), Visibility::Hidden, ChildOf(player)))
            .id();
        let mut state = CustomModels {
            active: Some("native".into()),
            stock_visibility: vec![(scene, Visibility::Inherited)],
            ..default()
        };
        let mut parts = crate::customiser_parts::Parts::default();
        parts.applied = serde_json::json!({"selections":{"body":"previous"}});
        let mut animation = crate::animation::AnimationStatus::default();
        animation.ready = true;
        let mut queries: SystemState<Query<(Entity, &ChildOf, &mut Visibility), With<SceneRoot>>> =
            SystemState::new(&mut world);
        restore_stock(
            &mut state,
            &mut parts,
            &mut animation,
            &mut queries.get_mut(&mut world),
        );
        assert_eq!(
            *world.get::<Visibility>(scene).unwrap(),
            Visibility::Inherited
        );
        assert!(state.active.is_none() && state.stock_visibility.is_empty());
        assert!(parts.applied.is_null());
        assert!(!animation.ready);
    }
    #[test]
    #[ignore = "Requires private retail roster and animation banks; asset loading only"]
    fn native_roster_assets_bind_to_the_retail_animation_skeleton() {
        use bevy::{
            asset::AssetPlugin, ecs::system::SystemState, gltf::GltfPlugin, image::ImagePlugin,
            mesh::MeshPlugin, scene::ScenePlugin,
        };
        let directory = PathBuf::from(std::env::var("SKATE_TEST_LIBRARY").unwrap());
        let banks = skate_data::animation_banks::AnimationBanks::load(Path::new(
            &std::env::var("SKATE_TEST_ASSETS").unwrap(),
        ))
        .unwrap();
        let names = skate_data::animation_frames::AnimationFrames::from_banks(&banks)
            .unwrap()
            .bone_names;
        let metadata = banks.metadata().unwrap();
        let mut supported = std::collections::HashSet::new();
        for bank in &banks.banks {
            for record in bank.records().iter().filter(|r| r.header.type_id == 8) {
                if let Ok(skate_data::animation_metadata::TreeMetadata::Selector(selector)) =
                    metadata.tree(&record.header.name)
                {
                    if selector.parameter.eq_ignore_ascii_case("ProSkater") {
                        for (value, child) in selector.values.iter().zip(&selector.children) {
                            assert!(
                                metadata.tree(child).is_ok(),
                                "Missing native style child {child}"
                            );
                            supported.insert(value.to_ascii_uppercase());
                        }
                    }
                }
            }
        }
        let entries: Vec<_> = discover(&directory)
            .into_iter()
            .filter(|e| e.native.is_some())
            .collect();
        assert_eq!(
            entries.len(),
            41,
            "All registered retail pros and specials must be installed"
        );
        for entry in &entries {
            let style = native_animation_style(&entry.native.as_ref().unwrap().key);
            assert!(
                supported.contains(&style.to_ascii_uppercase()),
                "Native animation bank has no {style} selector"
            );
        }
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: directory.to_string_lossy().into_owned(),
                ..default()
            },
            ImagePlugin::default(),
            MeshPlugin,
            ScenePlugin,
            GltfPlugin::default(),
        ));
        app.init_asset::<StandardMaterial>()
            .init_asset::<AnimationClip>();
        app.finish();
        app.cleanup();
        for entry in entries {
            let handle: Handle<Gltf> = app
                .world()
                .resource::<AssetServer>()
                .load(format!("entries/{}/character.glb", entry.id));
            let started = Instant::now();
            loop {
                app.update();
                let server = app.world().resource::<AssetServer>();
                if server.is_loaded_with_dependencies(handle.id()) {
                    break;
                }
                assert!(
                    !matches!(
                        server.get_load_state(handle.id()),
                        Some(LoadState::Failed(_))
                    ),
                    "{} failed to load",
                    entry.name
                );
                assert!(started.elapsed().as_secs() < 45, "{} timed out", entry.name);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let scene = app
                .world()
                .resource::<Assets<Gltf>>()
                .get(&handle)
                .unwrap()
                .scenes[0]
                .clone();
            let mut scenes = app.world_mut().resource_mut::<Assets<Scene>>();
            let world = &mut scenes.get_mut(&scene).unwrap().world;
            let roots: Vec<Entity> = world
                .query_filtered::<Entity, Without<ChildOf>>()
                .iter(world)
                .collect();
            let root = world.spawn_empty().id();
            for e in roots {
                world.entity_mut(e).insert(ChildOf(root));
            }
            let mut queries: SystemState<(
                Query<(Entity, &SkinnedMesh)>,
                Query<(&Name, &Transform)>,
                Query<&ChildOf>,
            )> = SystemState::new(world);
            let (skins, nodes, parents) = queries.get(world);
            let binding = crate::animation::AnimationStatus::for_scene(
                root, &names, &skins, &nodes, &parents,
            )
            .unwrap_or_else(|e| panic!("{}: {e}", entry.name));
            assert!(binding.ready);
            drop(scenes);
            drop(scene);
            drop(handle);
            app.update();
            app.update();
        }
    }
    #[test]
    fn imported_png_and_jpeg_textures_decode_in_the_game() {
        use bevy::{
            asset::RenderAssetUsages,
            image::{CompressedImageFormats, ImageSampler, ImageType},
        };
        for (data, mime) in [
            (
                include_bytes!("tests/fixtures/texture-codec.jpg").as_slice(),
                "image/jpeg",
            ),
            (
                include_bytes!("tests/fixtures/texture-codec.png").as_slice(),
                "image/png",
            ),
        ] {
            let image = Image::from_buffer(
                data,
                ImageType::MimeType(mime),
                CompressedImageFormats::NONE,
                true,
                ImageSampler::default(),
                RenderAssetUsages::default(),
            )
            .unwrap();
            assert_eq!(image.size(), UVec2::new(2, 2));
            let pixels = image.data.unwrap();
            assert!(
                pixels[0] > 200 && pixels[1] < 60 && pixels[2] < 40,
                "Texture must keep its authored red colour"
            );
        }
    }
    #[test]
    #[ignore = "Requires a private model and its expected diffuse image; loads assets only, no window or renderer"]
    fn private_model_keeps_its_diffuse_texture() {
        use bevy::{
            asset::AssetPlugin, gltf::GltfPlugin, image::ImagePlugin, mesh::MeshPlugin,
            scene::ScenePlugin,
        };
        let source = PathBuf::from(std::env::var("SKATE_TEST_CHARACTER").unwrap());
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: source.parent().unwrap().to_string_lossy().into_owned(),
                ..default()
            },
            ImagePlugin::default(),
            MeshPlugin,
            ScenePlugin,
            GltfPlugin::default(),
        ));
        app.init_asset::<StandardMaterial>()
            .init_asset::<AnimationClip>();
        app.finish();
        app.cleanup();
        let asset: Handle<Gltf> = app
            .world()
            .resource::<AssetServer>()
            .load(source.file_name().unwrap().to_string_lossy().into_owned());
        let started = Instant::now();
        loop {
            app.update();
            let server = app.world().resource::<AssetServer>();
            if server.is_loaded_with_dependencies(asset.id()) {
                break;
            }
            assert!(
                !matches!(
                    server.get_load_state(asset.id()),
                    Some(LoadState::Failed(_))
                ),
                "Model load failed"
            );
            assert!(started.elapsed().as_secs() < 30, "Model load timed out");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let gltf = app.world().resource::<Assets<Gltf>>().get(&asset).unwrap();
        let material = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&gltf.materials[0])
            .unwrap();
        let diffuse = app
            .world()
            .resource::<Assets<Image>>()
            .get(material.base_color_texture.as_ref().unwrap())
            .unwrap();
        let bytes = std::fs::read(std::env::var("SKATE_TEST_DIFFUSE").unwrap()).unwrap();
        let expected = Image::from_buffer(
            &bytes,
            bevy::image::ImageType::MimeType("image/png"),
            bevy::image::CompressedImageFormats::NONE,
            true,
            default(),
            default(),
        )
        .unwrap();
        assert_eq!(diffuse.size(), expected.size());
        assert_eq!(
            diffuse.data, expected.data,
            "Game material must use the authored diffuse, not a shifted texture handle"
        );
    }
    #[test]
    fn library_ids_cannot_escape_the_asset_source() {
        assert!(valid_id(&"ab".repeat(32)));
        for bad in ["../character", "C:/model", "", &"F".repeat(64)] {
            assert!(!valid_id(bad));
        }
    }
    #[test]
    fn corrupt_or_incomplete_entries_are_not_published() {
        let root = std::env::temp_dir().join(format!("skate-model-library-{}", std::process::id()));
        let id = "a".repeat(64);
        let entry = root.join("entries").join(&id);
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(
            entry.join("manifest.json"),
            format!(r#"{{"version":1,"id":"{id}","name":"Model"}}"#),
        )
        .unwrap();
        assert!(discover(&root).is_empty());
        std::fs::write(entry.join("character.glb"), b"fixture").unwrap();
        std::fs::write(entry.join("preview.png"), b"fixture").unwrap();
        assert_eq!(discover(&root).len(), 1);
        save_selection(&root, Some(id.clone())).unwrap();
        save_selection(&root, None).unwrap();
        let saved: Selection =
            serde_json::from_slice(&std::fs::read(root.join("selection.json")).unwrap()).unwrap();
        assert!(saved.selected.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    /// User 11-03: the worn model's scene spawned again (new joints) is bound again; a loading model's is not.
    #[test]
    fn a_worn_model_spawned_again_is_bound_again() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::scene::ScenePlugin));
        app.init_resource::<CustomModels>().add_observer(respawned);
        let model = || {
            let mut world = World::new();
            world.spawn((Name::new("HIPS"), Transform::default()));
            Scene::new(world)
        };
        let world = app.world_mut();
        let (worn, loading) = (world.resource_mut::<Assets<Scene>>().add(model()), world.resource_mut::<Assets<Scene>>().add(model()));
        let root = world.spawn((CustomModelRoot, Transform::default(), Visibility::Inherited, SceneRoot(worn.clone()))).id();
        world.spawn((CustomModelRoot, Transform::default(), Visibility::Hidden, SceneRoot(loading.clone())));
        // Past SceneSpawner's 3-frame debounce of a new scene's events; then publish wears the first one.
        for _ in 0..8 {
            app.update();
        }
        app.world_mut().resource_mut::<CustomModels>().active_root = Some(root);
        app.world_mut().resource_mut::<Assets<Scene>>().insert(loading.id(), model()).unwrap();
        for _ in 0..5 {
            app.update();
        }
        assert!(!app.world().resource::<CustomModels>().rebind, "a loading model spawned again: bound when it is ready");
        app.world_mut().resource_mut::<Assets<Scene>>().insert(worn.id(), model()).unwrap();
        for _ in 0..5 {
            app.update();
        }
        assert!(app.world().resource::<CustomModels>().rebind, "the worn model's new joints are bound again");
    }
}
