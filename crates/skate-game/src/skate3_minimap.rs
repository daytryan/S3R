//! Skate 3's minimap (user preview 11-08 item 16; .superpowers/sdd/2026-10-20-skate3-story-mode-stage1/research-minimap.md
//! has every address). HUD2's MiniMap component on FE screen 53, hud2/hudminimap (the career export's
//! screens/runtime/hudminimap.json): a heading-up compass radar, no map art. The movie draws the disc (depth 1) and the
//! gloss (depth 13); the native component draws at its placeholder (depth 11, `_type` MiniMapComponent: apt_scene
//! [`crate::apt_movie::Movie::components`]) the north needle and the icon groups in creation order. The export's
//! minimap/minimap.json (tools/skate3_career_minimap.py) gives the icon definitions and each career row's sign-up icon;
//! screens/minimap/<texture>.png the HUD's atlas (data/fe/source/images/icons/minimap.rx2). Skate 3 assets only: Skate 1's
//! and Skate 2's minimaps are old_minimap.rs. Not tested in play.
use crate::apt_scene::{Draw, Vertex};
use bevy::prelude::*;
use std::collections::BTreeMap;

/// The placeholder's component type (a clip event sets `_type`).
pub(crate) const COMPONENT: &str = "MiniMapComponent";
/// The movie, its name on the career layer (drawn first, under the career's screens) and the data file.
const MOVIE: &str = "hudminimap";
const SCREEN: &str = "0-minimap";
const DATA: &str = "minimap/minimap.json";
/// 8268D044: an icon farther than this (component units) is pinned at it, along its direction.
const PIN: f32 = 71.281_097;
/// 0x822F959C: past the pin an icon's alpha is 1 - (dist - 60) / 290.
const FADE_FROM: f32 = 60.;
const FADE_SPAN: f32 = 290.;
/// The pool's hide distance for an icon whose definition has none (> 0): 8268CB40.
const POOL_HIDE: f32 = 1000.;
/// An icon's quad: 32 x scale units square, upright (8268CB40); never sized from its texture.
const QUAD: f32 = 32.;
/// 82665848: the needle's quad (+-16, +-100) units of north_pointer, white.
const NEEDLE: [f32; 2] = [16., 100.];
const NEEDLE_TEXTURE: &str = "north_pointer";
/// 82665388 / 82665848: each render the heading keeps 0.85 and takes 0.15 of the travel (or facing), the needle 0.15 of
/// the heading. The component has no per-frame update (vt+0x10 is the stub 0x82B61BB8): this runs only while it draws.
/// INFERRED: at Skate 3's 30 Hz render (the per-render step is converted with dt, as old_minimap.rs does).
const KEEP: f32 = 0.85;
const RETAIL_HZ: f32 = 30.;
/// 82665388: travel turns the heading above 1 m/s (player+0x6C) with |v_xz| > 0.001.
const MOVING: f32 = 1.;
/// A group whose max is below this draws only its nearest `max` visible icons; at it, every visible icon in list order.
pub(crate) const ALL: usize = 128;
/// A jump faster than this (m/s) is a teleport, not travel (old_minimap.rs).
const TELEPORT: f32 = 60.;
/// 824FF8A8: team 0 / 1, else the skater slot's colour, else white.
const TEAMS: [[f32; 3]; 2] = [[0.502, 0., 0.], [0., 0.325, 0.651]];
const SLOTS: [[f32; 3]; 6] = [[0.502, 0., 0.], [0., 0.325, 0.651], [0.875, 0.639, 0.], [0.188, 0.518, 0.086], [0.290, 0., 0.502], [0.890, 0.439, 0.]];
pub(crate) const WHITE: [f32; 4] = [1.; 4];
/// The definitions the Map natives use (research 3.5): Map.AddRaceGate's default (82849B78, mini_gate), AddRaceCheckPoint's
/// (mini_spotracegate) and AddObjectiveVisualIndicatorToMap's (82849DE8, mini_teleport fading to 1000), the last two by key.
pub(crate) const RACE_GATE: &str = "race_gate";
pub(crate) const RACE_CHECKPOINT: &str = "DA9C220FBBBBC774";
pub(crate) const OBJECTIVE_ICON: &str = "6AE8EBAC95CC3108";

/// A skater dot's colour (824FF8A8): its team's (0 or 1) when it has one, else its slot's (0-5), else white.
pub(crate) fn skater_colour(team: Option<usize>, slot: usize) -> [f32; 4] {
    let [r, g, b] = team.and_then(|t| TEAMS.get(t)).or_else(|| SLOTS.get(slot)).copied().unwrap_or([1.; 3]);
    [r, g, b, 1.]
}

/// An icon definition (skatercollections class F788504A8D922CED) as the export writes it.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct Def {
    pub texture: Option<String>,
    pub hide: f32,
}

/// A career row's sign-up icon (MiniMapManager's Refresh / ShouldTrack, tools/skate3_career_minimap.py).
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct RowIcon {
    pub texture: Option<String>,
    pub hide: f32,
    pub tracked: bool,
    pub ai_dot: bool,
    pub max_icons: usize,
    /// SignUpLocation (world, locator), where the row has one.
    pub signup: Option<crate::skate3_career::data::Place>,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct Data {
    /// By key hash (16 hex digits).
    pub icons: BTreeMap<String, Def>,
    pub rows: BTreeMap<String, RowIcon>,
}

impl Data {
    /// The definition AddIcon / Map.* name: their name is hashed (8268CB40's key); a natives' own key (16 hex digits) as is.
    pub(crate) fn def(&self, name: &str) -> Option<&Def> {
        self.icons.get(&format!("{:016X}", skate_data::attrib_hash::hash(name))).or_else(|| self.icons.get(name))
    }
    /// A definition's icon at `at`: white, visible, fading to its hide distance.
    pub(crate) fn icon(&self, name: &str, at: Vec3) -> Option<Icon> {
        let def = self.def(name)?;
        Some(Icon::new(def.texture.clone()?, at, def.hide))
    }
}

/// One pool icon (8268CB40): texture, world position, +0x28 visible, +0x40 colour, the hide distance and +0x30 fades.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Icon {
    pub texture: String,
    pub at: Vec3,
    pub visible: bool,
    pub colour: [f32; 4],
    pub hide: f32,
    pub fades: bool,
}

impl Icon {
    pub(crate) fn new(texture: String, at: Vec3, hide: f32) -> Self {
        Icon { texture, at, visible: true, colour: WHITE, hide: if hide > 0. { hide } else { POOL_HIDE }, fades: true }
    }
}

/// Who made a group (its icons' source, research 3.3-3.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// MiniMapEventServiceProvider's own group (presentation AddIcon / RemoveIcon), made at its construction.
    Present,
    /// MiniMapManager +0x618, made at OnEnterMode in the career's mode (4).
    SignUps,
    /// MiniMapManager +0x61C, made at every OnEnterMode.
    Skaters,
    /// The running challenge's group (OnChallengeStart), max = its row's MaxMiniMapIcons.
    Challenge,
}

#[derive(Clone, Debug)]
struct Group {
    kind: Kind,
    max: usize,
    icons: Vec<(u64, Icon)>,
}

#[derive(Default, Debug)]
struct View {
    at: Option<Vec3>,
    heading: Vec2,
    needle: Vec2,
}

/// The component's state: its groups (drawn in creation order, later on top), main.minimap's element and the shadow a
/// challenge's own HUD group puts over it, and the heading.
#[derive(Resource)]
pub(crate) struct MiniMap {
    pub data: Option<Data>,
    groups: Vec<Group>,
    next: u64,
    /// The "main" group's minimap element (+8): HUD2.ShowMiniMap, presentation events 15 / 16 (MiniMapEventServiceProvider
    /// 0x82577560) and the provider's Reset (0x82577960) write it.
    pub element: bool,
    /// The provider's icons by (name, locator) (AddIcon's a, b).
    present: BTreeMap<(String, String), u64>,
    view: View,
    /// The movie is up on the career layer.
    pub(crate) loaded: Option<u64>,
    /// Last frame's visibility (a change calls the movie's SetState 1 / 2).
    shown: bool,
}

impl Default for MiniMap {
    fn default() -> Self {
        // The provider makes its group at construction (82577338), before any mode is entered.
        MiniMap {
            data: None,
            groups: vec![Group { kind: Kind::Present, max: ALL, icons: Vec::new() }],
            next: 0,
            element: true,
            present: BTreeMap::new(),
            view: View::default(),
            loaded: None,
            shown: false,
        }
    }
}

impl MiniMap {
    fn group(&mut self, kind: Kind) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.kind == kind)
    }
    pub(crate) fn has(&self, kind: Kind) -> bool {
        self.groups.iter().any(|g| g.kind == kind)
    }
    /// A group made (8268D6F8 + 82644BB0): appended, so it draws over the older ones; one of that kind is replaced.
    pub(crate) fn create(&mut self, kind: Kind, max: usize) {
        self.drop_group(kind);
        self.groups.push(Group { kind, max, icons: Vec::new() });
    }
    /// A group removed (82644C58 + 8268D7E0).
    pub(crate) fn drop_group(&mut self, kind: Kind) {
        self.groups.retain(|g| g.kind != kind);
    }
    /// 8268D5D8: a group emptied.
    pub(crate) fn clear(&mut self, kind: Kind) {
        if let Some(g) = self.group(kind) {
            g.icons.clear();
        }
    }
    /// An icon added to a group (8268D408); its id, or None when the group does not exist.
    pub(crate) fn add(&mut self, kind: Kind, icon: Icon) -> Option<u64> {
        self.next += 1;
        let id = self.next;
        self.group(kind)?.icons.push((id, icon));
        Some(id)
    }
    pub(crate) fn remove(&mut self, id: u64) {
        for g in &mut self.groups {
            g.icons.retain(|(i, _)| *i != id);
        }
    }
    #[cfg(test)]
    pub(crate) fn icons(&self, kind: Kind) -> Vec<&Icon> {
        self.groups.iter().filter(|g| g.kind == kind).flat_map(|g| g.icons.iter().map(|(_, i)| i)).collect()
    }
    /// A group's icons replaced by `icons`, kept in its place in the draw order (a mode that republishes its whole
    /// group each frame: the skater dots 8254E540, a race's or a Domination's map objects).
    pub(crate) fn set(&mut self, kind: Kind, icons: Vec<Icon>) {
        let Some(g) = self.groups.iter_mut().find(|g| g.kind == kind) else { return };
        if g.icons.len() == icons.len() && g.icons.iter().zip(&icons).all(|((_, a), b)| a == b) {
            return;
        }
        g.icons.clear();
        for icon in icons {
            self.next += 1;
            g.icons.push((self.next, icon));
        }
    }

    /// OnEnterMode (8254E2E8): the career (mode 4) makes the sign-up group, then every mode the skater group.
    pub(crate) fn enter_mode(&mut self, career: bool) {
        if career {
            self.create(Kind::SignUps, ALL);
        }
        self.create(Kind::Skaters, ALL);
    }
    /// OnExitMode (8254E370): both go.
    pub(crate) fn exit_mode(&mut self) {
        self.drop_group(Kind::SignUps);
        self.drop_group(Kind::Skaters);
    }
    /// OnChallengeStart (8254DB30): the sign-up icons go and the challenge's group is made with its row's max.
    pub(crate) fn challenge_start(&mut self, max: usize) {
        self.clear(Kind::SignUps);
        self.create(Kind::Challenge, max);
    }
    /// OnChallengeEnd (8254E258).
    pub(crate) fn challenge_end(&mut self) {
        self.drop_group(Kind::Challenge);
    }
    /// A group's max (an online row's MaxMiniMapIcons, known to its mode once the match runs; OnChallengeStart's read).
    pub(crate) fn set_max(&mut self, kind: Kind, max: usize) {
        if let Some(g) = self.group(kind) {
            g.max = max;
        }
    }
    /// Refresh (8254DF70): the sign-up group emptied and filled with `icons` (none without the group: modes but 4).
    pub(crate) fn refresh(&mut self, icons: Vec<Icon>) {
        if !self.has(Kind::SignUps) {
            return;
        }
        self.clear(Kind::SignUps);
        for icon in icons {
            self.add(Kind::SignUps, icon);
        }
    }
    /// AddIcon (0x82577560): definition `name` at `at` in the provider's group, keyed by (name, locator).
    pub(crate) fn present_add(&mut self, name: &str, locator: &str, at: Vec3) {
        let Some(icon) = self.data.as_ref().and_then(|d| d.icon(name, at)) else { return };
        let key = (name.to_owned(), locator.to_owned());
        if let Some(old) = self.present.remove(&key) {
            self.remove(old);
        }
        if let Some(id) = self.add(Kind::Present, icon) {
            self.present.insert(key, id);
        }
    }
    /// RemoveIcon: by the (name, locator) pair.
    pub(crate) fn present_remove(&mut self, name: &str, locator: &str) {
        if let Some(id) = self.present.remove(&(name.to_owned(), locator.to_owned())) {
            self.remove(id);
        }
    }
    /// The provider's Reset (0x82577960): its icons go and main.minimap shows.
    pub(crate) fn present_reset(&mut self) {
        self.clear(Kind::Present);
        self.present.clear();
        self.element = true;
    }
    #[cfg(test)]
    pub(crate) fn present_keys(&self) -> Vec<(String, String)> {
        self.present.keys().cloned().collect()
    }

    /// One render's heading (82665388) for the player at `at` facing `facing` (world x, z), `dt` seconds on; the needle
    /// follows the heading (82665848).
    pub(crate) fn update(&mut self, at: Vec3, facing: Vec2, dt: f32) {
        let v = &mut self.view;
        let Some(last) = v.at.replace(at).filter(|_| dt > 0.) else {
            if v.heading == Vec2::ZERO {
                let f = facing.normalize_or(Vec2::NEG_Y);
                (v.heading, v.needle) = (f, f);
            }
            return;
        };
        let velocity = (at - last) / dt;
        let velocity = if velocity.length() > TELEPORT { Vec3::ZERO } else { velocity };
        let travel = Vec2::new(velocity.x, velocity.z);
        let keep = KEEP.powf(dt * RETAIL_HZ);
        v.heading = if velocity.length() > MOVING && travel.length() > 0.001 {
            (v.heading * keep + travel.normalize() * (1. - keep)).normalize_or(v.heading)
        } else {
            // INFERRED: player[0x94] & 0x20, which keeps the heading as it is, is not mapped; the facing always eases in.
            v.heading * keep + facing * (1. - keep)
        };
        v.needle = v.needle * keep + v.heading * (1. - keep);
    }
    #[cfg(test)]
    pub(crate) fn heading(&self) -> Vec2 {
        self.view.heading
    }

    /// The component's draws in its own units (u right, v down, origin at the disc's centre): the needle, then each group's
    /// icons (8268CB40) seen from the player at `at`; `textures` is the folder of the atlas's PNGs.
    pub(crate) fn draws(&self, at: Vec3, textures: &str) -> Vec<Draw> {
        let mut out = vec![needle(self.view.needle, textures)];
        let turn = rotation(self.view.heading);
        for g in &self.groups {
            let mut shown: Vec<&Icon> = g.icons.iter().map(|(_, i)| i).filter(|i| i.visible).collect();
            if g.max < ALL {
                let d = |i: &Icon| Vec2::new(i.at.x - at.x, i.at.z - at.z).length_squared();
                shown.sort_by(|a, b| d(a).total_cmp(&d(b)));
                shown.truncate(g.max);
            }
            out.extend(shown.into_iter().filter_map(|i| icon(i, at, turn, textures)));
        }
        out
    }
}

/// 8268C858: the angle t = atan2(-h.x, -h.z) turning world offsets into the disc (facing north, -Z is up and +X right).
fn rotation(heading: Vec2) -> Vec2 {
    let h = heading.normalize_or(Vec2::NEG_Y);
    Vec2::from_angle((-h.x).atan2(-h.y))
}

/// (u, v) = (cos t dx - sin t dz, sin t dx + cos t dz).
fn turned(turn: Vec2, d: Vec2) -> Vec2 {
    Vec2::new(turn.x * d.x - turn.y * d.y, turn.y * d.x + turn.x * d.y)
}

fn quad(texture: String, corners: [Vec2; 4], colour: [f32; 4]) -> Draw {
    let uv = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
    let v = |i: usize| Vertex { position: corners[i].into(), uv: uv[i] };
    Draw { texture, size: [0; 2], vertices: vec![v(0), v(1), v(2), v(0), v(2), v(3)], multiply: colour, add: [0.; 4] }
}

/// One icon's quad, pinned and faded (8268CB40), or None when it fades out.
fn icon(i: &Icon, at: Vec3, turn: Vec2, textures: &str) -> Option<Draw> {
    let mut d = Vec2::new(i.at.x - at.x, i.at.z - at.z);
    let dist = d.length();
    let alpha = if !i.fades || dist <= PIN {
        if i.fades { 1. } else { i.colour[3] }
    } else if dist > i.hide {
        0.
    } else {
        // INFERRED: unclamped in the exe; clamped when the colour is packed.
        (1. - (dist - FADE_FROM) / FADE_SPAN).clamp(0., 1.)
    };
    if alpha <= 0. {
        return None;
    }
    if dist > PIN {
        d *= PIN / dist;
    }
    let c = turned(turn, d);
    let h = QUAD / 2.;
    let corners = [c + Vec2::new(-h, -h), c + Vec2::new(h, -h), c + Vec2::new(h, h), c + Vec2::new(-h, h)];
    let [r, g, b, _] = i.colour;
    Some(quad(format!("{textures}/{}.png", i.texture), corners, [r, g, b, alpha]))
}

/// The needle (82665848): north_pointer's quad turned by the angle from north (0, 0, -1) to its heading (8296EC98); its
/// pointed end is north (INFERRED sign: the tip points where a far-north icon sits).
fn needle(heading: Vec2, textures: &str) -> Draw {
    let turn = rotation(heading);
    let [w, h] = NEEDLE;
    let corners = [Vec2::new(-w, -h), Vec2::new(w, -h), Vec2::new(w, h), Vec2::new(-w, h)].map(|p| turned(turn, p));
    quad(format!("{textures}/{NEEDLE_TEXTURE}.png"), corners, WHITE)
}

/// IsEnabled (0x82665278) once the HUD's +0x77 is on: the career (game mode 1) and its lessons (6) always, Party Play (2)
/// never, every other mode by Settings > Minimap (profile +0x9E).
pub(crate) fn enabled(career: bool, party_play: bool, setting: bool) -> bool {
    !party_play && (career || setting)
}

/// Whether the component shows (82C0F870 / 82C0FDD0): the HUD's whole-HUD mask (hud+0x18) clear, the element of the
/// front-most active group that lists it (a challenge's own `shadow`, else "main"), and IsEnabled.
pub(crate) fn visible(whole_hud: bool, element: bool, shadow: Option<bool>, enabled: bool) -> bool {
    whole_hud && shadow.unwrap_or(element) && enabled
}

/// What is up over the HUD this frame, for the whole-HUD mask (hud+0x18): each screen's writer in tu3.bin.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Over {
    /// The Start menu and its pages (the map 70, Team 108, the cheat keyboard, Edit Skater): the FE state's bit 1
    /// (0x825EFE38).
    pub menu: bool,
    /// The Replay Editor (71 / 72), a Start menu page.
    pub replay_editor: bool,
    /// A cutscene (NIS 32), the scripted replay, a match's intro.
    pub scene: bool,
    /// The career's post-challenge presentation (skate3_career::core::Core::presenting): the lock's bit 0x40 through the
    /// result's rewards and the reward chain (109 / 111 / 112), a Skate 101 or popup raised inside it.
    pub presenting: bool,
    /// A map load behind the tip loader (131): StateLoading's bit 0x10 (0x82706DB0 sets, 0x82706E90 clears).
    pub loading: bool,
}

/// Whether the whole-HUD mask is set: `over`, or the career layer's end dialog (33 / 34 / 36: end_options takes the
/// presentation lock, 0x827CFBA8, before OpenContinueRetryDialog) or photo selection (89: the photo state's bit 1,
/// 0x82616EC0). Popups (17, opener 0x825EF370), the sign-up poster (23, 0x825ED020) and a Skate 101 (37, FE state 30,
/// 0x825EC698) set no bit: the HUD stays over them outside the presentation.
pub(crate) fn masked<'a>(career_layer: impl IntoIterator<Item = &'a str>, over: Over) -> bool {
    use crate::skate3_career::film_run::{DIALOG, PHOTOS};
    over.menu || over.replay_editor || over.scene || over.presenting || over.loading
        || career_layer.into_iter().any(|name| name == DIALOG || name == PHOTOS)
}

// ---------------------------------------------------------------- Bevy side
/// The minimap's own systems: the sources (the career's feed, skate3_career::minimap) run before them.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Drawing;

pub(crate) struct Skate3MiniMapPlugin;
impl Plugin for Skate3MiniMapPlugin {
    fn build(&self, app: &mut App) {
        let root = app.world().get_resource::<crate::config::Config>().map(|c| crate::skate3_career::root(&c.asset_root));
        let data = root.and_then(|r| std::fs::read(r.join(DATA)).ok()).and_then(|b| serde_json::from_slice::<Data>(&b).ok());
        app.insert_resource(MiniMap { data, ..default() })
            .add_systems(Update, (online, draw).chain().in_set(Drawing).after(crate::app::FrameSet::Physics));
    }
}

/// The online modes (challenge-system mode 8): OnEnterMode on joining a session, every skater a dot (+0x5FC, 8254E540)
/// in its slot's or team's colour, the local one too; a running match's challenge group and its HUD group's MiniMap element.
#[allow(clippy::needless_pass_by_value)]
fn online(
    mut mm: ResMut<MiniMap>,
    net: Option<Res<crate::multiplayer::Multiplayer>>,
    roster: Option<Res<crate::online_roster::OnlineRoster>>,
    matched: Option<Res<crate::match_core::Match>>,
    skater: Res<crate::physics::SkaterRuntime>,
    remotes: Query<(&crate::multiplayer::appearance::RemoteCharacter, &GlobalTransform)>,
    mut was: Local<(bool, bool)>,
) {
    let on = net.as_deref().is_some_and(crate::multiplayer::Multiplayer::active);
    let running = matched.as_deref().is_some_and(|m| m.mode.is_some());
    if !on && was.0 {
        mm.exit_mode();
    }
    // Entered again should the career's exit (its runs() a frame behind) have dropped the group after the session began.
    if on && !mm.has(Kind::Skaters) {
        mm.enter_mode(false);
    }
    if running != was.1 && (on || was.0) {
        if running {
            mm.challenge_start(ALL);
        } else {
            mm.challenge_end();
        }
    }
    *was = (on, running);
    let (Some(roster), true) = (roster.as_deref(), on) else { return };
    let members: Vec<u64> = roster.members.iter().map(|m| m.actor).collect();
    let mut skaters: Vec<(u64, Vec3)> = remotes.iter().map(|(r, at)| (r.0, at.translation())).collect();
    skaters.push((roster.local_actor, crate::old_minimap::skater_pose(&skater).0));
    let game = roster.state.game.as_ref().filter(|_| running).map(|g| (g.slots.as_slice(), g.teams.as_slice()));
    let Some(table) = mm.data.as_ref() else { return };
    let icons = skater_dots(&members, game, &skaters)
        .into_iter()
        .filter_map(|(at, colour)| Some(Icon { colour, ..table.icon("skater", at)? }))
        .collect();
    mm.set(Kind::Skaters, icons);
}

/// The online skater dots (8254E540; mode 8, +0x5FC): every skater of the session, the local one too, in session order,
/// coloured by its slot (824FF8A8): while a match runs its match slot and that slot's team, as the mode's Lua numbers its
/// competitors (so a Domination spot an owner takes is the owner's dot colour), else its place in the session.
fn skater_dots(members: &[u64], game: Option<(&[u64], &[u8])>, skaters: &[(u64, Vec3)]) -> Vec<(Vec3, [f32; 4])> {
    let mut dots: Vec<(usize, Vec3, [f32; 4])> = skaters
        .iter()
        .filter_map(|&(actor, at)| {
            let session = members.iter().position(|&m| m == actor)?;
            let colour = match game.and_then(|(slots, teams)| Some((slots.iter().position(|&a| a == actor)?, teams))) {
                Some((slot, teams)) => skater_colour(teams.get(slot).map(|t| usize::from(*t).saturating_sub(1)), slot),
                None => skater_colour(None, session),
            };
            Some((session, at, colour))
        })
        .collect();
    dots.sort_by_key(|d| d.0);
    dots.into_iter().map(|(_, at, colour)| (at, colour)).collect()
}

/// Loads the movie on the career layer once, then each frame shows or hides it (SetState 1 / 2: no fade, no sound, as
/// retail's never leaves frame 0) and, while it shows, turns the heading and writes the component's draws.
#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
fn draw(
    mut mm: ResMut<MiniMap>,
    screens: Option<ResMut<crate::apt_screen::Screens>>,
    map: Res<crate::map_transition::CurrentMap>,
    skater: Res<crate::physics::SkaterRuntime>,
    time: Res<Time>,
    (menu, customiser, replay_hud, replay, cutscene): (
        Option<Res<crate::graphics_menu::Menu>>,
        Option<Res<crate::customiser::Customiser>>,
        Option<Res<crate::replay::hud::ReplayHud>>,
        Option<Res<crate::replay::Replay>>,
        Option<Res<crate::challenge::cutscene::Cutscene>>,
    ),
    (career, party, matched, transition): (
        Option<Res<crate::skate3_career::glue::Career>>,
        Option<Res<crate::party_play::PartyPlay>>,
        Option<Res<crate::match_core::Match>>,
        Option<Res<crate::map_transition::MapTransition>>,
    ),
) {
    let Some(mut screens) = screens else { return };
    let layer = screens.layer(crate::apt_screen::CAREER);
    // The movie loads with each map, as the HUD's movies do; none without the export.
    if mm.loaded != Some(map.generation) {
        mm.loaded = Some(map.generation);
        mm.shown = false;
        if let Err(e) = layer.open(SCREEN, MOVIE, &[]) {
            layer.close(SCREEN);
            debug!("Skate 3 minimap unavailable: {e}");
        }
    }
    let menu = menu.as_deref();
    // The whole-HUD mask (hud+0x18) screen by screen (`masked`), then Settings > HUD (+0x77) and HUD Style (a Skate 3 HUD
    // on a Skate 3 map).
    let over = Over {
        menu: menu.is_some_and(|m| m.open) || customiser.is_some_and(|c| c.in_room()),
        replay_editor: replay_hud.is_some_and(|r| r.open()),
        scene: replay.is_some_and(|r| r.scripted)
            || cutscene.is_some_and(|c| c.active())
            || matched.as_deref().is_some_and(|m| matches!(m.phase, crate::match_core::Phase::Intro { .. })),
        presenting: career.as_deref().is_some_and(|c| c.core.presenting()),
        loading: transition.is_some_and(|t| t.busy()),
    };
    let whole = !masked(layer.open.keys().map(String::as_str), over)
        && menu.is_none_or(crate::graphics_menu::Menu::hud_visible)
        && crate::skate2_hud::hud_game(menu, &map) == 3
        && crate::skate2_hud::map_game(&map) == 3;
    let Some(screen) = layer.get(SCREEN) else { return };
    let party = party.is_some_and(|p| p.active);
    let on = enabled(career.is_some_and(|c| c.runs()), party, menu.is_none_or(crate::graphics_menu::Menu::minimap));
    let shadow = matched.as_deref().filter(|m| m.mode.is_some()).and_then(|m| m.minimap);
    let show = visible(whole, mm.element, shadow, on);
    if show != mm.shown {
        mm.shown = show;
        if let Err(e) = screen.call("SetState", &[serde_json::json!(if show { 1 } else { 2 })]) {
            warn!("Skate 3 minimap: {e}");
        }
    }
    if !show {
        return;
    }
    let (at, facing) = crate::old_minimap::skater_pose(&skater);
    mm.update(at, facing, time.delta_secs());
    let draws = mm.draws(at, "minimap");
    let slot = screen.bindings.movie.components.entry(COMPONENT.into()).or_default();
    if *slot != draws {
        *slot = draws;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> Data {
        let def = |t: &str, hide: f32| Def { texture: Some(t.into()), hide };
        let mut icons = BTreeMap::new();
        for (name, t, hide) in [("race_final", "mini_gate_final", 1000.), ("skater", "mini_skater", 1000.), ("teleport", "mini_teleport", 500.)] {
            icons.insert(format!("{:016X}", skate_data::attrib_hash::hash(name)), def(t, hide));
        }
        Data { icons, rows: BTreeMap::new() }
    }
    fn centre(d: &Draw) -> Vec2 {
        d.vertices.iter().map(|v| Vec2::from(v.position)).sum::<Vec2>() / d.vertices.len() as f32
    }
    fn facing(h: Vec2) -> MiniMap {
        let mut m = MiniMap { data: Some(data()), ..default() };
        m.view = View { at: Some(Vec3::ZERO), heading: h, needle: h };
        m
    }
    fn one(m: &mut MiniMap, at: Vec3) -> Option<Draw> {
        m.create(Kind::Challenge, ALL);
        m.clear(Kind::Challenge);
        m.add(Kind::Challenge, Icon::new("x".into(), at, 1000.));
        m.draws(Vec3::ZERO, "t").into_iter().nth(1)
    }

    /// 8268C858: facing north -Z is up and +X right; facing east an east icon is up and a north one left; south and west
    /// the same turn on; never mirrored.
    #[test]
    fn the_disc_turns_with_the_heading() {
        let cases = [
            (Vec2::NEG_Y, Vec3::new(0., 0., -10.), Vec2::new(0., -10.)),
            (Vec2::NEG_Y, Vec3::new(10., 0., 0.), Vec2::new(10., 0.)),
            (Vec2::X, Vec3::new(10., 0., 0.), Vec2::new(0., -10.)),
            (Vec2::X, Vec3::new(0., 0., -10.), Vec2::new(-10., 0.)),
            (Vec2::Y, Vec3::new(0., 0., 10.), Vec2::new(0., -10.)),
            (Vec2::Y, Vec3::new(10., 0., 0.), Vec2::new(-10., 0.)),
            (Vec2::NEG_X, Vec3::new(-10., 0., 0.), Vec2::new(0., -10.)),
            (Vec2::NEG_X, Vec3::new(0., 0., -10.), Vec2::new(10., 0.)),
        ];
        for (h, at, want) in cases {
            let d = one(&mut facing(h), at).unwrap();
            assert!((centre(&d) - want).length() < 1e-3, "heading {h}: {at} drew at {}", centre(&d));
        }
    }

    /// 8268CB40: within 71.28 an icon sits at true scale and opaque; past it it is pinned there and fades 1 - (d - 60) / 290
    /// out to its hide distance (300 / 500 / 1000), gone beyond; its quad is 32 units square, upright.
    #[test]
    fn icons_pin_at_the_rim_and_fade_out() {
        let mut m = facing(Vec2::NEG_Y);
        let at = |d: f32| Vec3::new(0., 0., -d);
        for (dist, alpha) in [(10., 1.), (71.28, 1.), (200., 1. - 140. / 290.), (349.9, 1. - 289.9 / 290.)] {
            let d = one(&mut m, at(dist)).unwrap();
            assert!((d.multiply[3] - alpha).abs() < 1e-4, "{dist}: {}", d.multiply[3]);
            assert!((centre(&d).y + dist.min(PIN)).abs() < 1e-3, "{dist}: {}", centre(&d));
            assert!((d.vertices[1].position[0] - d.vertices[0].position[0] - QUAD).abs() < 1e-4);
        }
        assert!(one(&mut m, at(400.)).is_none(), "past 350 the fade reaches 0");
        m.create(Kind::Challenge, ALL);
        m.add(Kind::Challenge, Icon::new("x".into(), at(320.), 300.));
        assert_eq!(m.draws(Vec3::ZERO, "t").len(), 1, "past its hide distance");
        let mut far = Icon::new("x".into(), at(600.), 500.);
        far.fades = false;
        m.clear(Kind::Challenge);
        m.add(Kind::Challenge, far);
        assert_eq!(m.draws(Vec3::ZERO, "t")[1].multiply[3], 1., "+0x30 off: no fade");
    }

    /// 8268CB40: only visible icons count; a group with max below 128 draws its max nearest, else every one in list order.
    #[test]
    fn a_small_group_draws_its_nearest_visible_icons() {
        let mut m = facing(Vec2::NEG_Y);
        m.create(Kind::Challenge, 3);
        for (t, z, visible) in [("a", -50., true), ("b", -5., false), ("c", -40., true), ("d", -30., true), ("e", -20., true)] {
            let mut i = Icon::new(t.into(), Vec3::new(0., 0., z), 1000.);
            i.visible = visible;
            m.add(Kind::Challenge, i);
        }
        let names = |m: &MiniMap| m.draws(Vec3::ZERO, "t").iter().skip(1).map(|d| d.texture.clone()).collect::<Vec<_>>();
        assert_eq!(names(&m), ["t/e.png", "t/d.png", "t/c.png"]);
        m.create(Kind::Challenge, ALL);
        for t in ["z", "y"] {
            m.add(Kind::Challenge, Icon::new(t.into(), Vec3::new(0., 0., -60.), 1000.));
        }
        assert_eq!(names(&m), ["t/z.png", "t/y.png"], "list order");
    }

    /// Groups draw in creation order: the provider's first, then (mode entry) sign-ups and skaters, then the challenge's;
    /// a challenge start empties the sign-ups, a Refresh outside the career's mode does nothing.
    #[test]
    fn groups_draw_in_creation_order() {
        let mut m = facing(Vec2::NEG_Y);
        m.refresh(vec![Icon::new("s".into(), Vec3::new(0., 0., -1.), 1000.)]);
        assert!(m.icons(Kind::SignUps).is_empty(), "no sign-up group yet");
        m.enter_mode(true);
        m.refresh(vec![Icon::new("s".into(), Vec3::new(0., 0., -1.), 1000.)]);
        m.present_add("race_final", "l", Vec3::new(0., 0., -2.));
        m.set(Kind::Skaters, vec![Icon::new("k".into(), Vec3::new(0., 0., -3.), 1000.)]);
        let names = |m: &MiniMap| m.draws(Vec3::ZERO, "t").iter().map(|d| d.texture.clone()).collect::<Vec<_>>();
        assert_eq!(names(&m), ["t/north_pointer.png", "t/mini_gate_final.png", "t/s.png", "t/k.png"]);
        m.challenge_start(3);
        assert!(m.icons(Kind::SignUps).is_empty() && m.has(Kind::Challenge));
        m.challenge_end();
        m.present_remove("race_final", "l");
        assert_eq!(names(&m), ["t/north_pointer.png", "t/k.png"]);
        m.exit_mode();
        m.enter_mode(false);
        assert!(!m.has(Kind::SignUps), "outside the career no sign-up group");
    }

    /// 82665388: moving faster than 1 m/s the heading turns toward travel, 0.15 a 30 Hz render (renormalised); standing it
    /// eases toward the facing; the needle trails the heading the same way.
    #[test]
    fn the_heading_follows_travel_then_facing() {
        let mut m = MiniMap::default();
        m.update(Vec3::ZERO, Vec2::NEG_Y, 0.);
        m.update(Vec3::new(1., 0., 0.), Vec2::NEG_Y, 1. / 30.);
        let want = (Vec2::NEG_Y * 0.85 + Vec2::X * 0.15).normalize();
        assert!((m.heading() - want).length() < 1e-5, "{}", m.heading());
        assert!((m.view.needle - (Vec2::NEG_Y * 0.85 + want * 0.15)).length() < 1e-5);
        for _ in 0..300 {
            m.update(Vec3::new(1., 0., 0.), Vec2::Y, 1. / 60.);
        }
        assert!(m.heading().normalize().dot(Vec2::Y) > 0.999, "standing: the facing");
        let h = m.heading();
        m.update(Vec3::new(5000., 0., 0.), Vec2::Y, 1. / 60.);
        assert!(m.heading().dot(h) > 0.999, "a teleport is no travel");
    }

    /// The needle is north_pointer's (+-16, +-100) quad, its tip where a far-north icon sits.
    #[test]
    fn the_needle_points_north() {
        let m = facing(Vec2::X);
        let d = &m.draws(Vec3::ZERO, "t")[0];
        assert_eq!(d.texture, "t/north_pointer.png");
        let tip = (Vec2::from(d.vertices[0].position) + Vec2::from(d.vertices[1].position)) / 2.;
        assert!((tip - Vec2::new(-100., 0.)).length() < 1e-3, "facing east north is left: {tip}");
    }

    /// 824FF8A8 and IsEnabled 0x82665278 / the HUD's resolve: the career always, Party Play never, else the setting; a
    /// challenge's own element over main's; the whole-HUD mask over all.
    #[test]
    fn colours_and_the_show_rules() {
        assert_eq!(skater_colour(Some(1), 4), [0., 0.325, 0.651, 1.]);
        assert_eq!(skater_colour(None, 2), [0.875, 0.639, 0., 1.]);
        assert_eq!(skater_colour(None, 7), WHITE);
        assert!(enabled(true, false, false) && !enabled(true, true, true) && !enabled(false, false, false) && enabled(false, false, true));
        assert!(visible(true, true, None, true) && !visible(true, true, Some(false), true) && visible(true, false, Some(true), true));
        assert!(!visible(false, true, None, true) && !visible(true, true, None, false));
    }

    /// Online (8254E540 / 824FF8A8): every skater of the session a dot, the local one too, in session order; in a match
    /// its match slot's colour (a team match: its team's), a skater outside the match its session place's; none for a
    /// skater the session does not list.
    #[test]
    fn online_every_skater_is_a_dot_in_its_slot_colour() {
        let at = |x: f32| Vec3::new(x, 0., 0.);
        let skaters = [(30, at(3.)), (10, at(1.)), (99, at(9.)), (20, at(2.))];
        let slot = |s: usize| skater_colour(None, s);
        assert_eq!(skater_dots(&[10, 20, 30], None, &skaters), [(at(1.), slot(0)), (at(2.), slot(1)), (at(3.), slot(2))]);
        // 20 is not in the match: 10 and 30 are its slots 0 and 1.
        assert_eq!(skater_dots(&[10, 20, 30], Some((&[10, 30], &[])), &skaters), [(at(1.), slot(0)), (at(2.), slot(1)), (at(3.), slot(1))]);
        let team = |t: usize| skater_colour(Some(t), 0);
        assert_eq!(skater_dots(&[10, 20, 30], Some((&[10, 30], &[2, 1])), &skaters), [(at(1.), team(1)), (at(2.), slot(1)), (at(3.), team(0))]);
    }

    /// The Map natives' definitions: a name is hashed (AddRaceGate's "race_gate"), a key used as is (AddRaceCheckPoint's).
    #[test]
    fn a_definition_is_found_by_name_or_key() {
        let mut d = data();
        d.icons.insert(RACE_CHECKPOINT.into(), Def { texture: Some("mini_spotracegate".into()), hide: 1000. });
        assert_eq!(d.def("race_final").and_then(|x| x.texture.as_deref()), Some("mini_gate_final"));
        assert_eq!(d.icon(RACE_CHECKPOINT, Vec3::ZERO).map(|i| i.texture), Some("mini_spotracegate".into()));
        assert!(d.def("nothing").is_none());
    }

    /// The career layer in free roam: the minimap, the tutorial callout, a career screen (popups.rs "career": sk8popup 17,
    /// challenge_signup 23, skate101 37).
    const FREE_ROAM: [&str; 3] = ["0-minimap", "a-hudtutorial", "career"];

    /// The Start menu and its pages (the map, Team, the cheat keyboard): the FE state's bit 1 (0x825EFE38).
    #[test]
    fn the_start_menu_and_its_pages_hide_the_minimap() {
        assert!(!masked(FREE_ROAM, Over::default()), "free roam");
        assert!(masked(FREE_ROAM, Over { menu: true, ..Over::default() }));
    }

    /// End dialogs 33 / 34 / 36 (film_run's "film-end", every runner's): LockForPresentation's 0x40 at end_options.
    #[test]
    fn an_end_dialog_hides_the_minimap() {
        assert!(masked(["0-minimap", crate::skate3_career::film_run::DIALOG], Over::default()));
    }

    /// Photo selection 89 ("film-photos"): the photo state's bit 1 (0x82616EC0).
    #[test]
    fn photo_selection_hides_the_minimap() {
        assert!(masked(["0-minimap", crate::skate3_career::film_run::PHOTOS], Over::default()));
    }

    /// The reward chain (109 / 111 / 112) and a Skate 101 or popup a result raises: the presentation lock's 0x40.
    #[test]
    fn the_reward_chain_and_what_waits_inside_it_hide_the_minimap() {
        assert!(masked(FREE_ROAM, Over { presenting: true, ..Over::default() }));
    }

    /// Popups 17 (yes / no, 306, the teleport's "Are you sure?"), the sign-up poster 23 and a Skate 101 (37) outside the
    /// presentation: their states write no bit, the minimap stays.
    #[test]
    fn popups_the_poster_and_a_skate_101_keep_the_minimap() {
        assert!(!masked(FREE_ROAM, Over::default()));
        assert!(!masked(["career"], Over::default()));
    }

    /// The Replay Editor (71 / 72), a cutscene (NIS 32) and a map load (the tip loader 131: StateLoading's 0x10).
    #[test]
    fn the_replay_editor_a_cutscene_and_a_load_hide_the_minimap() {
        let cases = [Over { replay_editor: true, ..Over::default() }, Over { scene: true, ..Over::default() }, Over { loading: true, ..Over::default() }];
        for over in cases {
            assert!(masked(FREE_ROAM, over), "{over:?}");
        }
    }

    /// The provider's Reset clears its icons and shows main.minimap again (0x82577960).
    #[test]
    fn the_providers_reset_shows_the_minimap() {
        let mut m = facing(Vec2::NEG_Y);
        m.present_add("race_final", "l", Vec3::ZERO);
        m.present_add("unknown", "l", Vec3::ZERO);
        m.element = false;
        assert_eq!(m.present_keys(), [("race_final".to_owned(), "l".to_owned())], "a name with no definition adds nothing");
        m.present_reset();
        assert!(m.element && m.icons(Kind::Present).is_empty() && m.present_keys().is_empty());
    }

    /// APT-GAMMA (lead 11-08, measure only): the minimap's north scenario (as the snapshot below), both blends.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) with the minimap"]
    fn apt_gamma_minimap() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap());
        let data: Data = serde_json::from_slice(&std::fs::read(root.join(DATA)).unwrap()).unwrap();
        let screens = root.join("screens");
        let out = std::env::var("SKATE_CORE_MENU_OUT").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let mut screen = crate::apt_screen::Screen::load(&screens.join("runtime").join(format!("{MOVIE}.json")), &[]).unwrap();
        screen.call("SetState", &[serde_json::json!(1)]).unwrap();
        let mut m = MiniMap { data: Some(data), ..default() };
        m.view = View { at: Some(Vec3::ZERO), heading: Vec2::NEG_Y, needle: Vec2::NEG_Y };
        m.create(Kind::Challenge, ALL);
        for (t, x, z) in [("mini_hom", 0., -40.), ("mini_spotfilm", 30., 0.), ("mini_teleport", 0., 200.), ("mini_tutorial", -150., -150.), ("mini_spotphoto", 400., 0.)] {
            m.add(Kind::Challenge, Icon::new(t.into(), Vec3::new(x, 0., z), 1000.));
        }
        screen.bindings.movie.components.insert(COMPONENT.into(), m.draws(Vec3::ZERO, "minimap"));
        let draws = screen.draws().unwrap();
        crate::core_menu_runtime::tests::gamma_compare(&draws, &screens, "minimap", &out.join("apt-gamma-minimap.png"));
    }

    /// Snapshot (SKATE3_CAREER_DIR, the export with screens/runtime/hudminimap.json): research-minimap.md's two reference
    /// scenarios drawn through the movie (disc, component, gloss) and compared with work/minimap/reference_exact_north.png /
    /// _east.png (reference_exact.py: the same trace on exact sub-pixel quads, as the GPU samples them; crop 1040..1220 x
    /// 30..190, 4x). At most 16 px may differ by over 8 / 255 (a seam down one quad's diagonal alone is 170+); the renders go
    /// to SKATE_CORE_MENU_OUT.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) with the minimap"]
    fn the_minimap_matches_the_reference_renders() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap());
        let data: Data = serde_json::from_slice(&std::fs::read(root.join(DATA)).unwrap()).unwrap();
        let screens = root.join("screens");
        let reference = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.superpowers/sdd/2026-10-20-skate3-story-mode-stage1/work/minimap");
        let out = std::env::var("SKATE_CORE_MENU_OUT").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        std::fs::create_dir_all(&out).unwrap();
        let icons = [("mini_hom", 0., -40.), ("mini_spotfilm", 30., 0.), ("mini_teleport", 0., 200.), ("mini_tutorial", -150., -150.), ("mini_spotphoto", 400., 0.)];
        for (name, h) in [("north", Vec2::NEG_Y), ("east", Vec2::X)] {
            let mut screen = crate::apt_screen::Screen::load(&screens.join("runtime").join(format!("{MOVIE}.json")), &[]).unwrap();
            screen.call("SetState", &[serde_json::json!(1)]).unwrap();
            let mut m = MiniMap { data: Some(data.clone()), ..default() };
            m.view = View { at: Some(Vec3::ZERO), heading: h, needle: h };
            m.create(Kind::Challenge, ALL);
            for (t, x, z) in icons {
                let hide = if t == "mini_teleport" { 500. } else { 1000. };
                m.add(Kind::Challenge, Icon::new(t.into(), Vec3::new(x, 0., z), hide));
            }
            screen.bindings.movie.components.insert(COMPONENT.into(), m.draws(Vec3::ZERO, "minimap"));
            let draws = screen.draws().unwrap();
            assert!(draws.iter().any(|d| d.texture.ends_with("north_pointer.png")), "the component draws at its placeholder");
            let gloss = draws.iter().rposition(|d| !d.texture.starts_with("minimap/")).unwrap();
            assert!(draws.iter().rposition(|d| d.texture.starts_with("minimap/")).unwrap() < gloss, "the gloss covers the icons");
            let ours = crate::old_minimap::tests::raster::render(&screens, &draws, [1040., 30., 180., 160.], 4, image::Rgba([96, 112, 128, 255]));
            ours.save(out.join(format!("p16-minimap-{name}.png"))).unwrap();
            let want = image::open(reference.join(format!("reference_exact_{name}.png"))).unwrap().into_rgba8();
            assert_eq!(ours.dimensions(), want.dimensions());
            let diffs: Vec<u8> = ours.pixels().zip(want.pixels()).map(|(a, b)| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0)).collect();
            let over = diffs.iter().filter(|&&d| d > 8).count();
            let mean = diffs.iter().map(|&d| f64::from(d)).sum::<f64>() / diffs.len() as f64;
            let max = diffs.iter().max().copied().unwrap_or(0);
            eprintln!("P16 minimap {name}: {over} px over 8 / 255 (max {max}), mean {mean:.2} against reference_exact_{name}.png");
            assert!(over <= 16 && mean < 1., "{name}: {over} px over 8 / 255 (max {max}), mean {mean:.2}");
        }
    }
}
