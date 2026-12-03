//! Original APT/GEO triangles, Xbox prompts and bitmap glyphs; no system fonts.
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, PrimitiveTopology, TextureDimension, TextureFormat},
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Hud {
    version: u32,
    canvas: [f32; 2],
    /// The exporter's vertex scale (old_hud.py PHONE_SCALE); absent: 1, or 0.6 for an older Skate 2 export.
    #[serde(default)]
    authored_scale: Option<f32>,
    textures: Vec<Texture>,
    meshes: Vec<Primitive>,
    /// Not retail (user 10-25): the B row as Player List (role "players"), apart from `meshes` so an older build never
    /// draws it. Absent from an install exported before it: the B row stays Object Dropper.
    #[serde(default)]
    player_list: Vec<Primitive>,
    /// Skate 2's `main2` page (hudphonelist SetState 2: no Contacts row, the phone collapsed), shown instead of `meshes`
    /// while the B row has nothing to offer. Absent from an older export: `meshes` always.
    #[serde(default)]
    main2: Vec<Primitive>,
}
#[derive(Deserialize)]
struct Texture {
    file: String,
    width: u32,
    height: u32,
}
#[derive(Deserialize)]
struct Primitive {
    texture: Option<usize>,
    color: [f32; 4],
    vertices: Vec<Vertex>,
    /// The exporters' row ("return", "place"; "dropper", "players", "art") and the clip it was flattened from.
    #[serde(default)]
    role: String,
    #[serde(default)]
    source: String,
}
#[derive(Deserialize)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
}
#[derive(Component)]
struct MarkerHudRoot {
    /// Whose panel: 0 Skate 3, 1 Skate 1, 2 Skate 2.
    game: u8,
    /// Shown while the panel is closed instead (Skate 1's tab in the top-left corner).
    tab: bool,
}

/// A marker row's mesh, drawn disabled while its action can't be taken. hudphonelist's UpdateMainMenu: Skate 3's
/// (do_init_action @4716) sets the row's text and button `_alpha = 40` while Game.CanUseSessionMarker (return) /
/// CanPlaceSessionMarker (place) is false, else 100; Skate 2's plays its text's `disabled` label, the same text in
/// #cccccc instead of #003399 (characters 46 / 45), and leaves the button as it is.
#[derive(Component)]
struct MarkerRow {
    place: bool,
    /// The exported (enabled) colour.
    color: [f32; 4],
    skate2: bool,
    /// The colour last written to its material.
    shown: [f32; 4],
}

/// Not retail (user 10-25): a B row mesh, the greyed Object Dropper (`false`) or the same row as Player List (`true`,
/// exporter role "players"); one of the two shows, by SessionMarker::player_list.
#[derive(Component)]
struct PlayerListRow(bool);

/// The row's colour, enabled or not.
fn row_color(row: &MarkerRow, enabled: bool) -> [f32; 4] {
    let [r, g, b, a] = row.color;
    match (enabled, row.skate2) {
        (true, _) => row.color,
        (false, false) => [r, g, b, a * 0.4],
        (false, true) => [0.8, 0.8, 0.8, a],
    }
}

/// hudphonelist SetState 51 (a marker set) plays mTextHelp1's `pulse`: character 48 frames 1-10 at 60 fps put this
/// colour transform (multiply, add; /255) on its mText, the Place Marker text; frame 11 is the identity and stops.
const PULSE: [(u8, u8); 10] =
    [(204, 50), (153, 101), (101, 152), (50, 203), (0, 254), (42, 211), (84, 169), (127, 127), (170, 84), (212, 42)];

/// The Place Marker text's colour `t` seconds after a set.
fn pulse([r, g, b, a]: [f32; 4], t: f32) -> [f32; 4] {
    let Some(&(m, add)) = PULSE.get((t * 60.).max(0.) as usize) else { return [r, g, b, a] };
    let f = |c: f32| (c * m as f32 / 255. + add as f32 / 255.).min(1.);
    [f(r), f(g), f(b), a]
}

/// A mesh's B-row layout (PlayerListRow: true shows with the Player List, false without; None always). A Skate 2
/// export with `main2` swaps whole pages; otherwise only the B row swaps between Player List and Object Dropper.
fn b_layout(role: &str, main2_page: Option<bool>, has_player_list: bool) -> Option<bool> {
    match (main2_page, role) {
        (Some(main2), _) => Some(!main2),
        (None, "players") => Some(true),
        (None, "dropper") if has_player_list => Some(false),
        _ => None,
    }
}

/// The factor back to the authored 1:1 size.
fn unscale(authored: Option<f32>, game: u8) -> f32 {
    1. / authored.unwrap_or(if game == 2 { 0.6 } else { 1. })
}

/// The marker panel to show: the active game's, or Skate 3's when that game's panel was not prepared.
fn pick(active: u8, has: impl Fn(u8) -> bool) -> u8 {
    if has(active) { active } else { 0 }
}

pub(super) fn install(app: &mut App) {
    // APT-GAMMA: after the presentation camera, whose UI pass composites the panels' canvas.
    app.add_systems(PostStartup, load.after(crate::graphics_menu::PresentationSetup))
        .add_systems(Update, (present, b_row))
        // perf 10-18: after every Update system, so it sees this frame's panel and noise visibility; APT-GAMMA: before the
        // composite follows the camera (apt_canvas::hide_idle_composites), with the canvas at the window's size.
        .add_systems(PostUpdate, (resize_canvas, camera_active.before(crate::apt_canvas::hide_idle_composites)));
}

#[derive(Component)]
struct MarkerCamera;

/// SKATE_MARKER_CAM=always: the marker camera draws every frame, as before perf 10-18.
fn camera_always() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SKATE_MARKER_CAM").is_ok_and(|v| v == "always"))
}

/// The panels' render layer: the panels, Skate 1's tab and the noise screen (effect.rs).
const LAYER: usize = 29;
/// APT-GAMMA (lead 11-09): the canvas renders before the presentation camera's UI pass composites it, as every APT canvas
/// does (the world -1, apt_canvas's -2 .. -20).
const ORDER: isize = -9;

/// APT-GAMMA (lead 11-09): the panels' canvas and its composite.
#[derive(Resource)]
struct MarkerCanvas {
    target: Handle<Image>,
    composite: Handle<crate::scoring_hud::HudComposite>,
    /// A resized target is bound to the composite again a frame later: UI materials do not wait for the GpuImage
    /// (apt_canvas::Canvas::resize).
    rebind: bool,
}

/// APT-GAMMA (lead 11-09, ruling 3): the panels' camera. Retail draws hudphonelist onto the gamma frame buffer, so its
/// layer blends in gamma: the camera draws into its own canvas (crate::apt_canvas::FORMAT with GammaBlend::Main, as the
/// APT screens), which the presentation camera's UI pass (`output`) composites over the whole UI (it drew straight to the
/// window after that pass before). The canvas has the window's size and scale, so the panels' layout in window pixels
/// (`present`) is unchanged; [`resize_canvas`] keeps it so.
pub(crate) fn spawn_camera(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    composites: &mut Assets<crate::scoring_hud::HudComposite>,
    window: Option<&Window>,
    output: Option<Entity>,
) -> Entity {
    let (size, scale) = window.map_or((UVec2::new(1280, 720), 1.), |w| (w.physical_size(), w.scale_factor()));
    let mut image = Image::new_target_texture(size.x.max(1), size.y.max(1), crate::apt_canvas::FORMAT, None);
    // GPU-drawn and redrawn each frame: no CPU copy, no copy on resize (apt_canvas::Canvas::new).
    image.data = None;
    image.copy_on_resize = false;
    let target = images.add(image);
    let camera = Camera { order: ORDER, is_active: camera_always(), clear_color: ClearColorConfig::Custom(Color::NONE), ..default() };
    let to = bevy::camera::RenderTarget::Image(bevy::camera::ImageRenderTarget { handle: target.clone(), scale_factor: scale });
    let camera = commands
        .spawn((MarkerCamera, Camera2d, camera, to, bevy::render::view::GammaBlend::Main, Msaa::Off, RenderLayers::layer(LAYER)))
        .id();
    let composite = composites.add(crate::scoring_hud::HudComposite { image: target.clone(), ..default() });
    let mut node = commands.spawn((
        GlobalZIndex(i32::MAX),
        Pickable::IGNORE,
        crate::apt_canvas::CompositeOf(camera),
        MaterialNode(composite.clone()),
        Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() },
    ));
    if let Some(output) = output {
        node.insert(UiTargetCamera(output));
    }
    commands.insert_resource(MarkerCanvas { target, composite, rebind: false });
    camera
}

/// APT-GAMMA: the canvas follows the window's physical size and its scale factor.
fn resize_canvas(
    canvas: Option<ResMut<MarkerCanvas>>,
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut targets: Query<&mut bevy::camera::RenderTarget, With<MarkerCamera>>,
    mut images: ResMut<Assets<Image>>,
    composites: Option<ResMut<Assets<crate::scoring_hud::HudComposite>>>,
) {
    let (Some(mut canvas), Ok(window), Some(mut composites)) = (canvas, window.single(), composites) else { return };
    let canvas = &mut *canvas;
    if std::mem::take(&mut canvas.rebind)
        && let Some(material) = composites.get_mut(&canvas.composite)
    {
        material.image = canvas.target.clone();
    }
    let size = Extent3d { width: window.physical_width().max(1), height: window.physical_height().max(1), depth_or_array_layers: 1 };
    if images.get(&canvas.target).is_some_and(|image| image.texture_descriptor.size != size) {
        if let Some(image) = images.get_mut(&canvas.target) {
            image.resize(size);
        }
        if let Some(material) = composites.get_mut(&canvas.composite) {
            material.image = canvas.target.clone();
        }
        canvas.rebind = true;
    }
    let scale = window.scale_factor();
    for mut target in &mut targets {
        if matches!(&*target, bevy::camera::RenderTarget::Image(i) if i.scale_factor != scale)
            && let bevy::camera::RenderTarget::Image(i) = &mut *target
        {
            i.scale_factor = scale;
        }
    }
}

/// perf 10-18: the marker camera draws only while a panel, the tab or the noise screen shows. Hidden, it drew nothing
/// but still cost a 2D pass and a second full-window blit (ClearColorConfig::None: the presentation camera's image).
fn camera_active(
    shown: Query<(&Visibility, Option<&MarkerHudRoot>), Or<(With<MarkerHudRoot>, With<super::effect::Screen>)>>,
    mut cameras: Query<&mut Camera, With<MarkerCamera>>,
) {
    // Skate 2's phone draws on the Skate 2 HUD's 3D layer, not this camera's.
    let active = camera_always() || shown.iter().any(|(v, root)| *v != Visibility::Hidden && root.is_none_or(|r| r.game != 2));
    for mut camera in &mut cameras {
        if camera.is_active != active {
            camera.is_active = active;
        }
    }
}

pub(super) fn overlay_path(root: &Path) -> PathBuf {
    std::env::var_os("SKATE3_SESSION_MARKER_OVERLAY")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("private/session-marker"))
}

#[allow(clippy::too_many_arguments)]
fn load(
    mut commands: Commands,
    config: Res<crate::config::Config>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut images: ResMut<Assets<Image>>,
    composites: Option<ResMut<Assets<crate::scoring_hud::HudComposite>>>,
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    output: Query<Entity, With<IsDefaultUiCamera>>,
) {
    let layer = RenderLayers::layer(LAYER);
    match composites {
        Some(mut composites) => {
            spawn_camera(&mut commands, &mut images, &mut composites, window.single().ok(), output.single().ok());
        }
        None => warn!("Session marker HUD: no HUD composite material (scoring_hud); its panels are not drawn"),
    }
    let private = config.asset_root.join("private");
    for (folder, game, tab) in [
        (overlay_path(&config.asset_root), 0, false),
        // Skate 2's phone list (skate2port/old_hud.py), shown instead while its HUD is up.
        (private.join("hud-skate2/session-marker"), 2, false),
        // Skate 1's D-pad panel and the tab it leaves in the corner while closed (skate2port/old_hud1.py).
        (private.join("hud-skate1/session-marker"), 1, false),
        (private.join("hud-skate1/session-marker-tab"), 1, true),
    ] {
        if let Err(e) = spawn_overlay(
            &mut commands,
            &mut meshes,
            &mut materials,
            &mut images,
            &layer,
            &folder,
            MarkerHudRoot { game, tab },
        ) {
            warn!(
                "Original session-marker HUD unavailable at {}: {e}. See docs/hud-installation.md",
                folder.display()
            );
        }
    }
}

fn spawn_overlay(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
    images: &mut Assets<Image>,
    layer: &RenderLayers,
    folder: &Path,
    root: MarkerHudRoot,
) -> Result<(), String> {
    let read = || -> Result<Hud, String> {
        let bytes = std::fs::read(folder.join("hud.json")).map_err(|e| e.to_string())?;
        let hud: Hud = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if hud.version != 1 || hud.canvas != [1280., 720.] {
            return Err("Unsupported original HUD manifest".into());
        }
        Ok(hud)
    };
    let hud = read()?;
    // Retail draws hudphonelist 1:1 on its 1280x720 stage; the old Skate 2 export shrank it to 0.6 by eye
    // (user 10-14, bug #3: its size looked wrong). Undone here so an existing install is right without a re-export.
    let unscale = unscale(hud.authored_scale, root.game);
    let mut textures = Vec::new();
    for t in hud.textures {
        let path = Path::new(&t.file);
        if path.components().count() != 1 || t.width == 0 || t.height == 0 {
            return Err("Invalid marker texture descriptor".into());
        }
        let Ok(bytes) = std::fs::read(folder.join(path)) else {
            return Err(format!("Missing marker texture {}", t.file));
        };
        if bytes.len() != t.width as usize * t.height as usize * 4 {
            return Err("Invalid marker texture length".into());
        }
        let mut image = Image::new(
            Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            bytes,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        image.sampler = ImageSampler::linear();
        textures.push(images.add(image));
    }
    if hud.meshes.iter().chain(&hud.player_list).chain(&hud.main2).any(|m| {
        m.vertices.len() % 3 != 0
            || m.texture.is_some_and(|t| t >= textures.len())
            || !m
                .vertices
                .iter()
                .all(|v| v.position.iter().chain(&v.uv).all(|x| x.is_finite()))
    }) {
        return Err("Invalid marker HUD geometry".into());
    }
    info!(
        "Original session-marker HUD loaded from {}",
        folder.display()
    );
    let game = root.game;
    // Skate 2's phone is on its 3D HUD layer (g3dHUD), drawn and tilted by the Skate 2 HUD's left canvas.
    let layer = &if game == 2 { RenderLayers::layer(crate::skate2_hud::LAYER_3D_LEFT) } else { layer.clone() };
    let player_list = !hud.player_list.is_empty();
    if game == 0 && !player_list {
        warn!(
            "Session-marker HUD at {} has no Player List row (exported before 10-25): online, B keeps the Object Dropper label until the HUD assets refresh",
            folder.display()
        );
    }
    commands
        .spawn((
            root,
            Transform::default(),
            Visibility::Hidden,
        ))
        .with_children(|parent| {
            // The Player List row last: drawn over the panel art, as the Object Dropper row it replaces. Skate 2's main2
            // page after it, swapped in by the same B-row switch.
            let has_main2 = !hud.main2.is_empty();
            let pages = hud.meshes.into_iter().chain(hud.player_list).map(|p| (false, p)).chain(hud.main2.into_iter().map(|p| (true, p)));
            for (order, (main2, primitive)) in pages.enumerate() {
                let mut mesh = Mesh::new(
                    PrimitiveTopology::TriangleList,
                    RenderAssetUsages::default(),
                );
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_POSITION,
                    primitive
                        .vertices
                        .iter()
                        .map(|v| [v.position[0] * unscale, -v.position[1] * unscale, 0.])
                        .collect::<Vec<_>>(),
                );
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_UV_0,
                    primitive.vertices.iter().map(|v| v.uv).collect::<Vec<_>>(),
                );
                // ponytail: Skate 1's D-pad panel has no disabled look mapped.
                let row = match primitive.role.as_str() {
                    "return" | "place" if game == 0 || game == 2 && primitive.source.contains("/mText") => Some(MarkerRow {
                        place: primitive.role == "place",
                        color: primitive.color,
                        skate2: game == 2,
                        shown: primitive.color,
                    }),
                    _ => None,
                };
                let b_row = b_layout(&primitive.role, has_main2.then_some(main2), player_list);
                let [r, g, b, a] = primitive.color;
                let material = ColorMaterial {
                    color: Color::srgba(r, g, b, a),
                    texture: primitive.texture.map(|i| textures[i].clone()),
                    ..default()
                };
                let mut child = parent.spawn((
                    Mesh2d(meshes.add(mesh)),
                    MeshMaterial2d(materials.add(material)),
                    layer.clone(),
                    Transform::from_xyz(0., 0., order as f32 * 0.01),
                ));
                if let Some(row) = row {
                    child.insert(row);
                }
                if let Some(players) = b_row {
                    child.insert((PlayerListRow(players), if players { Visibility::Hidden } else { Visibility::Inherited }));
                }
            }
        });
    Ok(())
}

/// The B row as Player List or as Object Dropper (PlayerListRow).
fn b_row(session: Res<super::SessionMarker>, mut rows: Query<(&PlayerListRow, &mut Visibility)>) {
    for (row, mut visibility) in &mut rows {
        visibility.set_if_neq(if row.0 == session.player_list { Visibility::Inherited } else { Visibility::Hidden });
    }
}

#[allow(clippy::too_many_arguments)]
fn present(
    session: Res<super::SessionMarker>,
    time: Res<Time>,
    mut pulsed: Local<Option<(u64, f32)>>,
    map: Res<crate::map_transition::CurrentMap>,
    menu: Option<Res<crate::graphics_menu::Menu>>,
    customiser: Option<Res<crate::customiser::Customiser>>,
    window: Single<&Window>,
    mut roots: Query<(&MarkerHudRoot, &mut Transform, &mut Visibility)>,
    mut rows: Query<(&mut MarkerRow, &MeshMaterial2d<ColorMaterial>)>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    // A set with the panel up restarts the Place Marker pulse (Skate 2's panel only: MarkerRow::skate2).
    let (sets, since) = pulsed.get_or_insert((session.sets, f32::INFINITY));
    *since = if *sets != session.sets && session.visible { 0. } else { *since + time.delta_secs() };
    *sets = session.sets;
    let since = *since;
    for (mut row, material) in &mut rows {
        let enabled = if row.place { session.can_place } else { session.can_return };
        let color = row_color(&row, enabled);
        let color = if row.place && row.skate2 { pulse(color, since) } else { color };
        if row.shown != color
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            row.shown = color;
            let [r, g, b, a] = color;
            m.color = Color::srgba(r, g, b, a);
        }
    }
    // The map's game's panel (Settings > HUD Style); Skate 3's is game 0 here.
    let active = crate::skate2_hud::hud_game(menu.as_deref(), &map) % 3;
    let game = pick(active, |g| roots.iter().any(|(r, _, _)| r.game == g && !r.tab));
    // The tab is part of the HUD: it hides with it (Settings > HUD, the Edit Skater screen).
    let hud_shown = menu.is_none_or(|m| m.hud_visible()) && customiser.is_none_or(|c| !c.in_room());
    let scale = (window.width() / 1280.).min(window.height() / 720.);
    // Unconditional writes would re-propagate the whole HUD tree every frame.
    for (root, mut transform, mut visibility) in &mut roots {
        let shown = root.game == game && if root.tab { !session.visible && hud_shown } else { session.visible };
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        // Skate 2's phone sits on its HUD canvas's 1280x720 stage (centred), over the trick display.
        let placed = match root.game {
            2 => transform.with_translation(Vec3::new(-640., 360., 50.)).with_scale(Vec3::ONE),
            _ => transform.with_translation(Vec3::new(-window.width() / 2., window.height() / 2., 0.)).with_scale(Vec3::splat(scale)),
        };
        transform.set_if_neq(placed);
    }
}

#[cfg(test)]
mod tests {
    use super::{MarkerRow, b_layout, pick, pulse, row_color, unscale};

    /// hudphonelist character 48 `pulse`, frame by frame at 60 fps, on Skate 2's enabled text colour (#003399).
    #[test]
    fn place_marker_pulses_through_mtexthelp1s_frames() {
        let blue = [0., 0.2, 0.6, 1.];
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        let k = |m: f32, add: f32| [add / 255., 0.2 * m / 255. + add / 255., 0.6 * m / 255. + add / 255., 1.];
        assert!(close(pulse(blue, 0.), k(204., 50.)), "frame 1");
        assert!(close(pulse(blue, 4.5 / 60.), k(0., 254.)), "frame 5: white");
        assert!(close(pulse(blue, 9.5 / 60.), k(212., 42.)), "frame 10");
        assert_eq!(pulse(blue, 10. / 60.), blue, "frame 11: the identity, stopped");
        assert_eq!(pulse(blue, f32::INFINITY), blue);
        assert!(pulse([1.; 4], 4.5 / 60.)[0] <= 1., "white stays in range");
    }

    /// Skate 2's main2 page (no Contacts row) shows while the B row has nothing; its main page with the Player List.
    #[test]
    fn skate2_swaps_main_and_main2_pages_by_the_b_row() {
        assert_eq!(b_layout("art", Some(false), true), Some(true), "main page: with the Player List");
        assert_eq!(b_layout("players", Some(false), true), Some(true));
        assert_eq!(b_layout("place", Some(true), true), Some(false), "main2: without");
        assert_eq!(b_layout("art", None, true), None, "Skate 3: only the B row swaps");
        assert_eq!(b_layout("players", None, true), Some(true));
        assert_eq!(b_layout("dropper", None, true), Some(false));
        assert_eq!(b_layout("dropper", None, false), None);
    }

    /// hudphonelist's UpdateMainMenu: Skate 3 dims a disabled row to _alpha 40, Skate 2 greys its text (#cccccc).
    #[test]
    fn a_disabled_marker_row_looks_as_retails() {
        let row = |skate2| MarkerRow { place: true, color: [0., 0.2, 0.6, 0.75], skate2, shown: [0.; 4] };
        assert_eq!(row_color(&row(false), true), [0., 0.2, 0.6, 0.75]);
        assert_eq!(row_color(&row(false), false), [0., 0.2, 0.6, 0.75 * 0.4]);
        assert_eq!(row_color(&row(true), true), [0., 0.2, 0.6, 0.75]);
        assert_eq!(row_color(&row(true), false), [0.8, 0.8, 0.8, 0.75]);
    }

    /// User 10-14, bug #3: Skate 2's phone list at retail's 1:1, from an old (0.6) or new (1.0) export.
    #[test]
    fn skate2s_phone_list_draws_at_its_authored_size() {
        assert!((unscale(None, 2) - 1. / 0.6).abs() < 1e-6);
        assert_eq!(unscale(Some(1.), 2), 1.);
        assert_eq!(unscale(None, 0), 1.);
    }

    /// APT-GAMMA (lead 11-09, ruling 3): the session marker's layer (hudphonelist, Skate 1's D-pad panel and tab, the
    /// noise screen) blends in gamma like the APT screens: a half-transparent white quad on it over the test card's grey
    /// ramp gives the gamma blend of the stored values, (s + 255) / 2, not the linear one. The real Skate 3 panel over the
    /// card (SKATE3_ASSET_ROOT's private/session-marker) goes to SKATE_CORE_MENU_OUT/apt-gamma-native-marker.png. Needs a
    /// GPU adapter (crate::apt_gamma_tests).
    #[test]
    fn the_marker_layer_blends_in_gamma() {
        use crate::apt_gamma_tests as gpu;
        use bevy::{
            camera::{RenderTarget, visibility::RenderLayers},
            ecs::system::SystemState,
            prelude::*,
        };
        let mut app = gpu::gpu_app();
        let target = gpu::new_target(&mut app);
        let output = gpu::presentation(&mut app, &target);
        gpu::backdrop(&mut app, output);
        let world = app.world_mut();
        let mut state = SystemState::<(
            Commands,
            ResMut<Assets<Image>>,
            ResMut<Assets<crate::scoring_hud::HudComposite>>,
            ResMut<Assets<Mesh>>,
            ResMut<Assets<ColorMaterial>>,
        )>::new(world);
        let camera = {
            let (mut commands, mut images, mut composites, mut meshes, mut materials) = state.get_mut(world);
            let camera = super::spawn_camera(&mut commands, &mut images, &mut composites, None, Some(output));
            let quad = (Mesh2d(meshes.add(Rectangle::new(1280., 100.))), MeshMaterial2d(materials.add(Color::srgba(1., 1., 1., 0.5))));
            commands.spawn((quad, RenderLayers::layer(29), Transform::from_xyz(0., 60., 0.)));
            if let Some(root) = std::env::var_os("SKATE3_ASSET_ROOT") {
                let folder = super::overlay_path(std::path::Path::new(&root));
                let root = super::MarkerHudRoot { game: 0, tab: false };
                super::spawn_overlay(&mut commands, &mut meshes, &mut materials, &mut images, &RenderLayers::layer(29), &folder, root).unwrap();
            }
            camera
        };
        state.apply(world);
        // Drawn straight to the window before (the seam's camera): here the presentation's image, after it.
        if matches!(world.get::<RenderTarget>(camera), None | Some(RenderTarget::Window(_))) {
            world.entity_mut(camera).insert(RenderTarget::Image(target.clone().into()));
        }
        world.get_mut::<Camera>(camera).unwrap().is_active = true;
        // The panel where `present` puts it on a 1280 x 720 window (its stage's top left at the window's), shown.
        let mut roots = world.query::<(&super::MarkerHudRoot, &mut Transform, &mut Visibility)>();
        for (_, mut transform, mut visibility) in roots.iter_mut(world) {
            *transform = Transform::from_xyz(-640., 360., 0.);
            *visibility = Visibility::Inherited;
        }
        gpu::settle(&mut app);
        let shot = gpu::read_back(&mut app, &target);
        if let Some(out) = std::env::var_os("SKATE_CORE_MENU_OUT") {
            shot.save(std::path::Path::new(&out).join("apt-gamma-native-marker.png")).unwrap();
        }
        // The quad's middle row (y 300, under the panel), over the ramp (stored s = x * 255 / 1279).
        for x in [160u32, 320, 640, 960] {
            let s = (x * 255 / 1279) as f32;
            let (want, got) = ((s + 255.) / 2., f32::from(shot.get_pixel(x, 300)[0]));
            assert!((got - want).abs() <= 2., "x {x}: {got}, not the gamma blend {want}");
        }
    }

    /// perf 10-18: the marker camera draws only while something on its layer shows.
    #[test]
    fn the_marker_camera_runs_only_while_a_panel_or_the_noise_shows() {
        use bevy::{ecs::system::RunSystemOnce, prelude::*};
        let mut world = World::new();
        let camera = world.spawn((super::MarkerCamera, Camera::default())).id();
        let root = world.spawn((super::MarkerHudRoot { game: 0, tab: false }, Visibility::Hidden)).id();
        let screen = world.spawn((super::super::effect::Screen, Visibility::Hidden)).id();
        let active = |world: &mut World| {
            world.run_system_once(super::camera_active).unwrap();
            world.get::<Camera>(camera).unwrap().is_active
        };
        assert!(!active(&mut world));
        world.entity_mut(root).insert(Visibility::Inherited);
        assert!(active(&mut world));
        world.entity_mut(root).insert(Visibility::Hidden);
        world.entity_mut(screen).insert(Visibility::Inherited);
        assert!(active(&mut world));
        world.entity_mut(screen).insert(Visibility::Hidden);
        assert!(!active(&mut world));
    }

    /// User 10-25: the B row reads Player List where retail's reads Swap Camera, else the greyed Object Dropper.
    #[test]
    fn the_b_row_reads_player_list_or_object_dropper() {
        use bevy::{ecs::system::RunSystemOnce, prelude::*};
        let mut world = World::new();
        world.insert_resource(super::super::SessionMarker::default());
        let dropper = world.spawn((super::PlayerListRow(false), Visibility::Inherited)).id();
        let players = world.spawn((super::PlayerListRow(true), Visibility::Hidden)).id();
        let shown = |world: &mut World, player_list| {
            world.resource_mut::<super::super::SessionMarker>().player_list = player_list;
            world.run_system_once(super::b_row).unwrap();
            [dropper, players].map(|e| *world.get::<Visibility>(e).unwrap() != Visibility::Hidden)
        };
        assert_eq!(shown(&mut world, true), [false, true]);
        assert_eq!(shown(&mut world, false), [true, false]);
    }

    #[test]
    fn the_active_games_panel_shows_when_prepared_else_skate3s() {
        assert_eq!(pick(1, |g| g == 0 || g == 1), 1);
        assert_eq!(pick(1, |g| g == 0), 0);
        assert_eq!(pick(2, |_| true), 2);
        assert_eq!(pick(0, |_| true), 0);
    }
}
