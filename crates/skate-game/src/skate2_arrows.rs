//! Skate 2's visual indicators over the tutorial's guide locators: the neon outline icons (guide chevrons, the red
//! "!" triangle, ...) exported by skate2port/old_indicators.py to private/skate2-tutorial/indicator/indicators.json.
//!
//! On the disc each one is a ribbon along a 2D spline outline (visual_indicators_sk82.rx2), drawn by
//! render.big shaders/spline.fx in two passes: "darken" (visual_indicator_background, alpha blend) then "default"
//! (the style's colour texture, additive ONE/ONE). The outline stands in the locator's XY plane (Y up), as authored.
//! The textures are ribbon cross-sections: V runs across the ribbon, U along it.
//!
//! ponytail: the per-type vault profile (class 2F57F64DD2B4F257: floats 0.2, 1, 90, 0.15, 0.4, 0.1, 1, 0.05, 20 and a
//! point graph) is unnamed, so no animation or distance fade is applied; WIDTH borrows its 0.15. Name those fields
//! from the spline indicator update code (exe 0x8267b480 manager) to add them.
use crate::config::Config;
use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path},
    mesh::Indices,
    prelude::*,
    render::render_resource::{AsBindGroup, PrimitiveTopology},
    shader::ShaderRef,
};
use serde::Deserialize;
use std::collections::HashMap;

const DIR: &str = "private/skate2-tutorial/indicator";
/// Ribbon width, metres.
const WIDTH: f32 = 0.15;
/// Shape and style for a locator the export doesn't list (the minimap waypoint): the tutorial's guide chevron.
const FALLBACK: (&str, &str) = ("0001AE2403E38707", "20BCE4F1E06CEC58");
/// An unlisted `signup:<locator>` (the Skate 3 career's rows): Skate 2's sign-up indicator from signup.json.
/// Not retail (story mode stage 1): Skate 3 draws its SignUpIndicator ribbons.
const SIGNUP: (&str, &str) = ("00019AF403E38707", "D7EDBD362D7D2152");
/// The outlines whose every indicator type stands 1 m over its locator, its vault `Offset` (0, 1, 0): arrow and
/// 03E671FA364B1D9F (0001AE2203E38707), 0D3CA3EC5796AA8B / 3A92BA28DD23FFEE (0001B33903E38707), 02CED9657D9BAF21 /
/// 5D54A7FBA9448686 (0001D0CB03E38707), 74095F976D5F99D9 / 862578E6E653391D (0001D0CC03E38707), teleport
/// (0001DA7E03E38707). The chevrons' types stand none; the sign-ups' 2 m are their callers' (SIGNUP_RISE).
const LIFTED: [&str; 5] = ["0001AE2203E38707", "0001B33903E38707", "0001D0CB03E38707", "0001D0CC03E38707", "0001DA7E03E38707"];

/// Locators (name, row-major matrix with translation in row 3) that should carry an indicator.
#[derive(Resource, Default)]
pub(crate) struct Arrows {
    pub wanted: Vec<(String, [[f32; 4]; 4])>,
    /// More indicators.json files (asset-relative, same format) whose shapes, styles and locators join the tutorial's
    /// (the Hall of Meat rows' indicators). Textures stay the tutorial folder's.
    pub more: Vec<String>,
    /// Each outline turns about world Y to face the gameplay camera. Not retail-traced (the spline indicator
    /// update, 0x827B2720, is not decoded): without it an outline whose plane runs along the view, as on
    /// Skate 3's Industrial S.K.A.T.E. rows, is a sliver from behind the skater.
    pub face_camera: bool,
    /// Ribbons along world points in a style of the loaded files (a kind-1 VisualIndicator: skate3_indicators::Shown::
    /// Ribbon). They lie where authored and never turn.
    pub ribbons: Vec<Ribbon>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ribbon {
    /// The colour pass's texture and the darkening pass's (asset paths).
    pub glow: String,
    pub darken: String,
    pub points: Vec<[f32; 3]>,
    pub closed: bool,
    /// Its visualindicators profile (a kind-1 ribbon's is "default", [`Profile::DEFAULT`]).
    pub profile: Profile,
}

/// A spline indicator's visualindicators profile (class 2F57F64DD2B4F257) as its update hands it to the draw
/// (VisualIndicator 0x827B1B70, the follow line's DynamicIndicator 0x827B2720): `half` the strip, (+0x3C + +0x40) / 4
/// (0x827B2834..0x827B283C); `intensity` i_intensity, glow +0x44 and darken +0x5C (0x827B27E4..0x827B2808); `clip`
/// i_clipvalues, its graph's g4, g5 - g4, g6, g7 - g6 (0x827B279C..0x827B27D8): spline_defaultVS fades the strip in from
/// g4 to g5 metres of view depth and out from g6 to g7 (a zero length cuts it at g6).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub(crate) struct Profile {
    pub half: f32,
    pub intensity: [f32; 2],
    pub clip: [f32; 4],
}
impl Profile {
    /// "default" (D7EDBD362D7D2152), a kind-1 entry's: its width parts 0.4 and 0.3, glow 1, darken 0.7, graph g4..g7
    /// 0, 8.31, 94.3, 100.
    pub(crate) const DEFAULT: Self = Self { half: 0.175, intensity: [1., 0.7], clip: [0., 8.30619, 94.2997, 5.7003] };
}

/// A row's kind-1 VisualIndicator as tools/skate3_online.py exports it (`outlines`): its spline's world points.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct Outline {
    pub points: Vec<[f32; 3]>,
    pub closed: bool,
}
impl Outline {
    /// Its ribbon in the textures of `dir` (a mode's indicator folder). The spline indicator keeps its glow texture at
    /// +0x1C and its darken texture at +0x20, filling them when unset with visual_indicator_orange and
    /// visual_indicator_background (0x827AD4A8, 0x827AFB1C). Retail S.K.A.T.E. glows blue ("blue boxes drawn on the
    /// ground"), so +0x1C is set there; nothing found sets +0x20, so the darken pass keeps the background, whose
    /// alpha falls off across the ribbon.
    pub fn ribbon(&self, dir: &str) -> Ribbon {
        Ribbon {
            glow: format!("{dir}/visual_indicator_blue.png"),
            darken: format!("{dir}/visual_indicator_background.png"),
            points: self.points.clone(),
            closed: self.closed,
            profile: Profile::DEFAULT,
        }
    }
}

/// An indicator root that [`face_camera`] turns.
#[derive(Component)]
struct FacesCamera;

#[derive(Deserialize, Default)]
struct Data {
    shapes: HashMap<String, Vec<[f32; 2]>>,
    styles: HashMap<String, Style>,
    locators: HashMap<String, Look>,
}
#[derive(Deserialize)]
struct Style {
    /// In DIR, or (with a `/`) an asset path: Skate 3 S.K.A.T.E.'s textures are its own.
    texture: String,
    background: Option<String>,
    tint: [f32; 4],
}
#[derive(Deserialize)]
struct Look {
    shape: String,
    style: String,
    /// Metres the outline stands over its locator ([`merge`]).
    #[serde(skip)]
    lift: f32,
    /// The type's visualindicators profile and Offset (the Skate 3 career's looks, 1108d P8): such a look is drawn as
    /// retail draws a kind-0 indicator ([`outline_world`], the spline strips); without them, the flat ribbon below.
    #[serde(default)]
    profile: Option<Profile>,
    #[serde(default)]
    offset: [f32; 3],
}

type Pass = (Handle<StandardMaterial>, Option<Handle<StandardMaterial>>);

#[derive(Default)]
struct Spawned {
    at: Vec<(String, [[f32; 4]; 4])>,
    more: Vec<String>,
    face: bool,
    ribbons: Vec<Ribbon>,
    roots: Vec<Entity>,
    /// The ribbons' roots: rebuilt alone when only they change (the follow line changes every frame).
    ribbon_roots: Vec<Entity>,
    data: Option<Option<Data>>,
    meshes: HashMap<String, Handle<Mesh>>,
    materials: HashMap<String, Pass>,
    /// The spline passes by texture, pass and profile.
    splines: HashMap<String, Handle<SplineMaterial>>,
}

pub(crate) struct Skate2ArrowsPlugin;
impl Plugin for Skate2ArrowsPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "skate2_arrows_spline.wgsl");
        app.add_plugins(MaterialPlugin::<SplineMaterial>::default())
            .init_resource::<Arrows>()
            .add_systems(Update, (sync, face_camera).chain());
    }
}

/// A kind-1 ribbon pass as retail draws it: spline_darkenPS blended over the scene, or spline_defaultPS added
/// (skate2_arrows_spline.wgsl). Blend states are assumed from Skate 2's spline.fx; retail's are set through its
/// effect pass (0x82CA5D10) and not traced.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
struct SplineMaterial {
    /// x glow, y darken, z 1 for the glow pass.
    #[uniform(0)]
    intensity: Vec4,
    #[uniform(1)]
    clip: Vec4,
    #[texture(2)]
    #[sampler(3)]
    texture: Handle<Image>,
    glow: bool,
}
impl Material for SplineMaterial {
    fn fragment_shader() -> ShaderRef {
        AssetPath::from(embedded_path!("skate2_arrows_spline.wgsl")).with_source("embedded").into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        if self.glow { AlphaMode::Add } else { AlphaMode::Blend }
    }
    fn depth_bias(&self) -> f32 {
        if self.glow { 1. } else { 0. }
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
    fn specialize(
        _: &bevy::pbr::MaterialPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        _: &bevy::mesh::MeshVertexBufferLayoutRef,
        _: bevy::pbr::MaterialPipelineKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        // Both faces: the crossed strips are seen from either side.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// A spline indicator's strips as retail draws them (0x827B2200 / 0x827B2BA8): the strip three times over the same
/// points, its two edges at -/+`half` along z, then y, then x (i_spline_pos_offset, filled at 0x827B2894..0x827B2950 /
/// 0x827B1F34..0x827B1FF4 while the profile's bool 5D92E494915216BD is set, as in every profile the Skate 3 looks use),
/// so the line reads from every side. INFERRED: the offsets are world axes (Skate 2's spline.fx defaultVS works in world
/// space after i_matWorld; Skate 3's adds the offsets, whose order is not in that source).
pub(crate) fn tube(points: &[[f32; 3]], closed: bool, half: f32) -> Mesh {
    let mut points: Vec<Vec3> = points.iter().map(|&p| Vec3::from(p)).collect();
    points.dedup_by(|a, b| a.distance(*b) < 1e-4);
    if closed && points.len() > 2 && points[0].distance(points[points.len() - 1]) >= 1e-4 {
        points.push(points[0]);
    }
    let (mut positions, mut normals, mut uvs, mut indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for axis in [Vec3::Z, Vec3::Y, Vec3::X] {
        let mut length = 0.;
        for (k, &p) in points.iter().enumerate() {
            if k > 0 {
                length += p.distance(points[k - 1]);
                let a = positions.len() as u32 - 2;
                indices.extend([a, a + 2, a + 1, a + 1, a + 2, a + 3]);
            }
            let along = points.get(k + 1).map_or(p - points[k.saturating_sub(1)], |&next| next - p);
            for (edge, v) in [(-1., 0.), (1., 1.)] {
                positions.push((p + axis * half * edge).to_array());
                normals.push(axis.cross(along).normalize_or(Vec3::Y).to_array());
                uvs.push([length / (2. * half), v]);
            }
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices))
}

/// 1108d P8: a kind-0 outline as retail places it (0x827ABA68..0x827ABBA0, then SetMatrix 0x827B14E0 every frame): each
/// point of the outline's plane (x, y, 0), moved by the type's Offset, then by the locator's matrix. Nothing turns it
/// after that: no camera or time term reaches the matrix (0x827A9F48, 0x827AB9C8, 0x827B1B70).
pub(crate) fn outline_world(outline: &[[f32; 2]], matrix: &[[f32; 4]; 4], offset: [f32; 3]) -> Vec<[f32; 3]> {
    let m = Mat4::from_cols_array_2d(matrix);
    outline.iter().map(|&[x, y]| m.transform_point3(Vec3::new(x, y, 0.) + Vec3::from(offset)).to_array()).collect()
}

/// The uniform cubic B-spline spline_defaultVS draws through its control points (Skate 2's spline.fx source; Skate 3's
/// vertex count, (n - 3) x steps x 2 at 0x827B2C00): segment s blends points s..s + 3 by (1 - t)^3, 3t^3 - 6t^2 + 4,
/// -3t^3 + 3t^2 + 3t + 1 and t^3, over 6, at t = 0, 1 / steps, .. (steps - 1) / steps.
pub(crate) fn bspline(cp: &[[f32; 3]], steps: usize) -> Vec<[f32; 3]> {
    let mut out = Vec::with_capacity(cp.len().saturating_sub(3) * steps);
    for s in 0..cp.len().saturating_sub(3) {
        for k in 0..steps {
            let t = k as f32 / steps as f32;
            let w = [(1. - t).powi(3), 3. * t.powi(3) - 6. * t * t + 4., -3. * t.powi(3) + 3. * t * t + 3. * t + 1., t.powi(3)];
            let p = (0..4).fold(Vec3::ZERO, |p, i| p + Vec3::from(cp[s + i]) * w[i]) / 6.;
            out.push(p.to_array());
        }
    }
    out
}

/// A flat ribbon WIDTH wide centred on the outline, mitred at corners.
pub(crate) fn ribbon(outline: &[[f32; 2]]) -> Mesh {
    let mut points: Vec<Vec2> = outline.iter().map(|&p| Vec2::from(p)).collect();
    points.dedup_by(|a, b| a.distance(*b) < 1e-4);
    let (mut positions, mut uvs, mut indices, mut length) = (Vec::new(), Vec::new(), Vec::new(), 0.);
    for (i, &p) in points.iter().enumerate() {
        let before = (p - points[i.saturating_sub(1)]).normalize_or_zero();
        let after = (points.get(i + 1).copied().unwrap_or(p) - p).normalize_or_zero();
        let along = (before + after).normalize_or(after.max(before));
        let side = along.perp();
        // Mitre: keep the edges WIDTH apart through the turn (capped so tips don't spike).
        let reach = WIDTH / 2. / side.dot(after.perp().normalize_or(side)).abs().max(0.5);
        if i > 0 {
            length += p.distance(points[i - 1]);
        }
        for (edge, v) in [(-1., 0.), (1., 1.)] {
            let q = p + side * reach * edge;
            positions.push([q.x, q.y, 0.]);
            uvs.push([length / WIDTH, v]);
        }
        if i > 0 {
            let a = 2 * i as u32 - 2;
            indices.extend([a, a + 2, a + 1, a + 1, a + 2, a + 3]);
        }
    }
    let normals = vec![[0., 0., 1.]; positions.len()];
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices))
}

fn load(config: &Config, more: &[String]) -> Option<Data> {
    let read = |path: std::path::PathBuf| -> Option<Data> {
        let text = std::fs::read_to_string(&path).map_err(|e| warn!("Skate 2 indicators: {}: {e}", path.display())).ok()?;
        serde_json::from_str(&text).map_err(|e| warn!("Skate 2 indicators: {}: {e}", path.display())).ok()
    };
    // The tutorial's own file first; without it (Skate 2 not installed) the others still draw.
    let base = read(config.asset_root.join(DIR).join("indicators.json"));
    merge(base, more.iter().filter_map(|m| read(config.asset_root.join(m))).collect())
}

/// The tutorial's file with the others' shapes, styles and looks over it. Retail stands each outline its type's vault
/// `Offset` up ([`LIFTED`]): here the modes' looks (S.K.A.T.E., the contests, Hall of Meat). The tutorial's own stay
/// where they were approved, though retail lifts its five arrows too.
fn merge(base: Option<Data>, extras: Vec<Data>) -> Option<Data> {
    let found = base.is_some();
    let mut data = base.unwrap_or_default();
    if !found && extras.is_empty() {
        return None;
    }
    for extra in extras {
        data.shapes.extend(extra.shapes);
        data.styles.extend(extra.styles);
        let lifted = |look: Look| Look { lift: if LIFTED.contains(&look.shape.as_str()) { 1. } else { 0. }, ..look };
        data.locators.extend(extra.locators.into_iter().map(|(name, look)| (name, lifted(look))));
    }
    Some(data)
}

/// The look an unlisted locator borrows: Skate 2's sign-up indicator for a `signup:` locator (Skate 2's tutorial), the
/// guide chevron for any other. 1108d P15: a Skate 3 career look (`career:`) borrows nothing (no Skate 2 asset there).
fn unlisted(locator: &str) -> Option<(&'static str, &'static str)> {
    if locator.starts_with("career:") {
        None
    } else if locator.starts_with("signup:") {
        Some(SIGNUP)
    } else {
        Some(FALLBACK)
    }
}

#[allow(clippy::too_many_arguments)]
fn sync(
    mut commands: Commands,
    arrows: Res<Arrows>,
    config: Res<Config>,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut splines: ResMut<Assets<SplineMaterial>>,
    mut spawned: Local<Spawned>,
) {
    let markers = spawned.at != arrows.wanted || spawned.more != arrows.more || spawned.face != arrows.face_camera;
    if !markers && spawned.ribbons == arrows.ribbons {
        return;
    }
    spawned.face = arrows.face_camera;
    spawned.ribbons = arrows.ribbons.clone();
    if spawned.more != arrows.more {
        spawned.more = arrows.more.clone();
        spawned.data = None;
    }
    for root in spawned.ribbon_roots.drain(..) {
        commands.entity(root).despawn();
    }
    if markers {
        for root in spawned.roots.drain(..) {
            commands.entity(root).despawn();
        }
        spawned.at = arrows.wanted.clone();
    }
    let spawned = &mut *spawned;
    let Some(data) = spawned.data.get_or_insert_with(|| load(&config, &spawned.more)) else { return };
    for (locator, matrix) in arrows.wanted.iter().filter(|_| markers) {
        let listed = data.locators.get(locator);
        let Some((shape, style)) = listed.map(|l| (l.shape.as_str(), l.style.as_str())).or_else(|| unlisted(locator)) else { continue };
        let (Some(outline), Some(look)) = (data.shapes.get(shape), data.styles.get(style)) else { continue };
        if let Some((l, profile)) = listed.and_then(|l| Some((l, l.profile?))) {
            // 1108d P8: retail's own kind-0 indicator (VisualIndicator 0x827B1B70 / 0x827B2200): its outline in the
            // locator's frame, drawn in its profile's strips, darken then glow, never turned.
            let mesh = tube(&outline_world(outline, matrix, l.offset), false, profile.half);
            let darken = look.background.as_deref().map(texture_path);
            let name = format!("Skate 3 visual indicator {locator}");
            let root = spline_root(&mut commands, (&mut meshes, &mut splines, &mut spawned.splines), &server, name, mesh, (texture_path(&look.texture).as_str(), darken.as_deref()), &profile);
            spawned.roots.push(root);
            continue;
        }
        let mesh = spawned.meshes.entry(shape.to_owned()).or_insert_with(|| meshes.add(ribbon(outline))).clone();
        let pass = spawned.materials.entry(style.to_owned()).or_insert_with(|| passes(look, &server, &mut materials)).clone();
        let mut at = Transform::from_matrix(Mat4::from_cols_array_2d(matrix));
        at.translation.y += listed.map_or(0., |l| l.lift);
        let root = spawn(&mut commands, format!("Skate 2 visual indicator {locator}"), at, mesh, pass);
        if spawned.face {
            commands.entity(root).insert(FacesCamera);
        }
        spawned.roots.push(root);
    }
    for r in &arrows.ribbons {
        let mesh = tube(&r.points, r.closed, r.profile.half);
        let name = "Skate 3 ribbon indicator".to_owned();
        let root = spline_root(&mut commands, (&mut meshes, &mut splines, &mut spawned.splines), &server, name, mesh, (r.glow.as_str(), Some(r.darken.as_str())), &r.profile);
        spawned.ribbon_roots.push(root);
    }
}

/// A spline indicator's two passes over `mesh` (0x827AFBE8 draws pass 0, the darken texture, then pass 1, the glow), the
/// materials kept by texture, pass and profile.
fn spline_root(
    commands: &mut Commands,
    (meshes, splines, cache): (&mut Assets<Mesh>, &mut Assets<SplineMaterial>, &mut HashMap<String, Handle<SplineMaterial>>),
    server: &AssetServer,
    name: String,
    mesh: Mesh,
    (glow, darken): (&str, Option<&str>),
    profile: &Profile,
) -> Entity {
    let mut pass = |texture: &str, glow: bool| {
        let key = format!("{texture}|{glow}|{:?}|{:?}", profile.intensity, profile.clip);
        let intensity = Vec4::new(profile.intensity[0], profile.intensity[1], if glow { 1. } else { 0. }, 0.);
        let clip = Vec4::from_array(profile.clip);
        cache.entry(key).or_insert_with(|| splines.add(SplineMaterial { intensity, clip, texture: server.load(texture.to_owned()), glow })).clone()
    };
    let darken = darken.map(|t| pass(t, false));
    let glow = pass(glow, true);
    let mesh = meshes.add(mesh);
    commands
        .spawn((Name::new(name), Transform::IDENTITY, Visibility::Inherited))
        .with_children(|root| {
            if let Some(darken) = darken {
                root.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(darken)));
            }
            root.spawn((Mesh3d(mesh), MeshMaterial3d(glow)));
        })
        .id()
}

/// A style's texture: in DIR, or (with a `/`) an asset path.
fn texture_path(texture: &str) -> String {
    if texture.contains('/') { texture.to_owned() } else { format!("{DIR}/{texture}") }
}

/// A style's two passes: the background darkening (alpha blend) and the colour glow (additive).
fn passes(look: &Style, server: &AssetServer, materials: &mut Assets<StandardMaterial>) -> Pass {
    let [r, g, b, a] = look.tint;
    let pass = |texture: &str, alpha_mode, color| StandardMaterial {
        base_color: color,
        base_color_texture: Some(server.load(texture_path(texture))),
        unlit: true,
        alpha_mode,
        double_sided: true,
        cull_mode: None,
        ..default()
    };
    // The colour pass adds (ONE, ONE): its texture's alpha is unused there.
    let mut glow = pass(&look.texture, AlphaMode::Add, Color::linear_rgba(r, g, b, a));
    glow.depth_bias = 1.;
    let darken = look.background.as_deref().map(|t| materials.add(pass(t, AlphaMode::Blend, Color::WHITE)));
    (materials.add(glow), darken)
}

fn spawn(commands: &mut Commands, name: String, at: Transform, mesh: Handle<Mesh>, (glow, darken): Pass) -> Entity {
    commands
        .spawn((Name::new(name), at, Visibility::Inherited))
        .with_children(|root| {
            if let Some(darken) = darken {
                root.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(darken)));
            }
            root.spawn((Mesh3d(mesh), MeshMaterial3d(glow)));
        })
        .id()
}

/// The yaw about world Y that turns an outline's plane (normal +Z) toward `camera`.
fn facing(at: Vec3, camera: Vec3) -> Quat {
    let d = camera - at;
    Quat::from_rotation_y(d.x.atan2(d.z))
}

fn face_camera(cameras: Query<&GlobalTransform, With<crate::camera::GameplayCamera>>, mut roots: Query<&mut Transform, With<FacesCamera>>) {
    let Some(camera) = cameras.iter().next().map(GlobalTransform::translation) else { return };
    for mut t in &mut roots {
        t.rotation = facing(t.translation, camera);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outline_is_drawn_three_times_crossed_on_z_y_and_x() {
        const SPLINE_HALF: f32 = Profile::DEFAULT.half;
        let mesh = tube(&[[0., 0., 0.], [2., 0., 0.]], false, SPLINE_HALF);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions")
        };
        assert_eq!(p.len(), 3 * 2 * 2, "three copies of a two-point strip");
        for (copy, axis) in [Vec3::Z, Vec3::Y, Vec3::X].into_iter().enumerate() {
            let gap = Vec3::from(p[copy * 4 + 1]) - Vec3::from(p[copy * 4]);
            assert!((gap - axis * 2. * SPLINE_HALF).length() < 1e-5, "copy {copy}: {gap}");
        }
        assert_eq!(mesh.indices().map(Indices::len), Some(3 * 6));
        assert_eq!(tube(&[[0., 0., 0.], [1., 0., 0.], [1., 0., 1.]], true, SPLINE_HALF).indices().map(Indices::len), Some(3 * 3 * 6));
    }

    /// 1108d P8 (0x827ABA68..0x827ABBA0, SetMatrix 0x827B14E0): a kind-0 outline stands in its locator's frame, moved
    /// first by its type's Offset in that frame (arrow_nonfade's (0, 1, 0)), and is never turned after that.
    #[test]
    fn a_kind_0_outline_stands_in_its_locators_frame_moved_by_its_offset() {
        // The locator turned a quarter round about Y (its x axis on -Z), at (10, 2, 5).
        let matrix = [[0., 0., -1., 0.], [0., 1., 0., 0.], [1., 0., 0., 0.], [10., 2., 5., 1.]];
        let got = outline_world(&[[1., 0.], [0., 2.]], &matrix, [0., 1., 0.]);
        let want = [[10., 3., 4.], [10., 5., 5.]];
        for (g, w) in got.iter().zip(want) {
            assert!((Vec3::from(*g) - Vec3::from(w)).length() < 1e-5, "{got:?}");
        }
        assert_eq!(got.len(), 2);
    }

    /// 1108d P5 (spline.fx defaultVS; 0x827B2C00): n control points draw n - 3 segments of `steps` points each, the
    /// uniform cubic B-spline (on evenly spaced points it is the straight line from the second point on).
    #[test]
    fn the_strip_is_the_uniform_cubic_b_spline_of_its_control_points() {
        let cp: Vec<[f32; 3]> = (0..5).map(|i| [i as f32, 0., 0.]).collect();
        let got = bspline(&cp, 10);
        assert_eq!(got.len(), 2 * 10, "(5 - 3) segments of 10");
        for (k, p) in got.iter().enumerate() {
            assert!((p[0] - (1. + k as f32 / 10.)).abs() < 1e-5 && p[1].abs() < 1e-6, "{k}: {p:?}");
        }
        let bent = bspline(&[[0., 0., 0.], [0., 6., 0.], [6., 6., 0.], [6., 0., 0.]], 2);
        assert_eq!(bent, [[1., 5., 0.], [3., 5.75, 0.]], "(p0 + 4 p1 + p2) / 6, then t = 1/2: (p0 + 23 p1 + 23 p2 + p3) / 48");
        assert!(bspline(&cp[..3], 10).is_empty(), "three points draw nothing (0x827B2C0C)");
    }

    /// 1108d P15: a Skate 3 career look that no file lists draws nothing; Skate 2's own unlisted locators keep their
    /// sign-up indicator and guide chevron.
    #[test]
    fn a_career_look_never_borrows_a_skate_2_look() {
        assert_eq!(unlisted("career:follow:default"), None);
        assert_eq!(unlisted("signup:m_1a_05_photo_rail_challengelocator01"), Some(SIGNUP));
        assert_eq!(unlisted("m_waypoint"), Some(FALLBACK));
    }

    /// skate_indu_03 ("Can You Spill SKATE?"): its arrow's locator plane runs along the attempt spawn's heading, so
    /// from a camera behind the skater the unturned outline is edge-on; turned, it faces that camera.
    #[test]
    fn an_arrow_edge_on_to_the_camera_turns_to_face_it() {
        let arrow = Mat4::from_cols_array_2d(&[
            [-4.371_139e-8, 0., -1., 0.],
            [0., 1., 0., 0.],
            [1., 0., -4.371_139e-8, 0.],
            [-29.587_644, 35.82687, -512.6513, 1.],
        ]);
        let (_, rotation, at) = arrow.to_scale_rotation_translation();
        // The spawn faces -Z; the camera sits 3 m behind it and 1.5 m up.
        let camera = Vec3::new(-29.587_644, 34.871_418, -511.769) + Vec3::new(0., 1.5, 3.);
        let view = (camera - at).with_y(0.).normalize();
        assert!((rotation * Vec3::Z).dot(view).abs() < 0.05, "as authored: edge-on");
        assert!((facing(at, camera) * Vec3::Z).dot(view) > 0.99, "turned: facing the camera");
        assert!((facing(at, camera) * Vec3::Y - Vec3::Y).length() < 1e-6, "still upright");
    }

    /// User 11-01 (bug 5): retail stands each indicator its type's vault `Offset` up, the arrows 1 m and the chevrons
    /// none. A mode's file (Arrows::more) gets it; the tutorial's own outlines stay as approved.
    #[test]
    fn a_modes_arrow_stands_a_metre_up_and_its_chevron_does_not() {
        let file = |looks: &[(&str, &str)]| Data {
            locators: looks
                .iter()
                .map(|&(name, shape)| (name.to_owned(), Look { shape: shape.into(), style: "s".into(), lift: 0., profile: None, offset: [0.; 3] }))
                .collect(),
            ..default()
        };
        let mode = file(&[("arrow", "0001AE2203E38707"), ("chevron", "0001AE2403E38707")]);
        let data = merge(Some(file(&[("guide", "0001AE2203E38707")])), vec![mode]).unwrap();
        let lift = |name: &str| data.locators[name].lift;
        assert_eq!((lift("arrow"), lift("chevron"), lift("guide")), (1., 0., 0.));
    }
}
