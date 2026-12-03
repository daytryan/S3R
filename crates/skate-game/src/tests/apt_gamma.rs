//! APT-GAMMA (lead 11-09): the console draws its UI onto the gamma-encoded frame buffer, so the original menus and HUDs
//! blend in gamma space. The APT canvases (apt_canvas, scoring_hud) render with `GammaBlend::Main` and the presentation
//! camera's UI pass with `GammaBlend::Ui` (vendor/README.md). A headless GPU harness drawing as the game shows a screen,
//! and its guards; they need a GPU adapter.
use crate::{
    apt_canvas::Canvas,
    apt_scene::Draw,
    scoring_hud::{HudComposite, HudMaterial},
};
use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, visibility::RenderLayers},
    ecs::system::SystemState,
    image::ImageSampler,
    prelude::*,
    render::{
        RenderApp, RenderPlugin,
        pipelined_rendering::PipelinedRenderingPlugin,
        render_resource::{Extent3d, PipelineCache, TextureDimension, TextureFormat},
        settings::{Backends, RenderCreation, WgpuSettings},
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    window::{ExitCondition, WindowPlugin},
    winit::WinitPlugin,
};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

/// The stage, and the window the harness draws at.
const SIZE: [u32; 2] = [1280, 720];
/// core_menu_runtime's raster draws over this backdrop.
const BACKDROP: [u8; 3] = [70, 80, 90];
/// The harness canvas's render layer.
const LAYER: usize = 7;

/// A windowless app on the GPU with the APT materials (scoring_hud::add_hud_materials); nothing of the game started.
pub(crate) fn gpu_app() -> App {
    let mut app = App::new();
    app.add_plugins(crate::app::without_dlss(
        DefaultPlugins
            .set(WindowPlugin { primary_window: None, exit_condition: ExitCondition::DontExit, close_when_requested: false, ..default() })
            .set(RenderPlugin {
                render_creation: RenderCreation::Automatic(WgpuSettings { backends: Some(Backends::VULKAN | Backends::DX12), ..default() }),
                ..default()
            })
            .disable::<WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<PipelinedRenderingPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>(),
    ));
    crate::scoring_hud::add_hud_materials(&mut app);
    app.finish();
    app.cleanup();
    app
}

/// Frames until every render pipeline asked for has compiled.
pub(crate) fn settle(app: &mut App) {
    for frame in 0.. {
        app.update();
        let waiting = app.sub_app(RenderApp).world().resource::<PipelineCache>().waiting_pipelines().next().is_some();
        if frame >= 4 && !waiting {
            break;
        }
        assert!(frame < 2000, "pipelines still compiling");
    }
}

/// A window-sized render target in the window's sRGB format.
pub(crate) fn new_target(app: &mut App) -> Handle<Image> {
    let image = Image::new_target_texture(SIZE[0], SIZE[1], TextureFormat::Rgba8UnormSrgb, None);
    app.world_mut().resource_mut::<Assets<Image>>().add(image)
}

/// A full-window UI node.
pub(crate) fn full() -> Node {
    Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }
}

/// The game's presentation camera (graphics_menu::presentation_camera, on no render layer as the game puts it) drawing
/// into `target`, cleared to the raster's backdrop.
pub(crate) fn presentation(app: &mut App, target: &Handle<Image>) -> Entity {
    app.world_mut()
        .spawn((
            crate::graphics_menu::presentation_camera(),
            Camera { clear_color: ClearColorConfig::Custom(Color::srgb_u8(BACKDROP[0], BACKDROP[1], BACKDROP[2])), ..default() },
            RenderTarget::Image(target.clone().into()),
            RenderLayers::none(),
        ))
        .id()
}

/// `target`'s bytes as stored, read back.
pub(crate) fn read_back(app: &mut App, target: &Handle<Image>) -> image::RgbaImage {
    let seen: Arc<Mutex<Option<Image>>> = Arc::default();
    let sink = seen.clone();
    app.world_mut().spawn(Screenshot::image(target.clone())).observe(move |captured: On<ScreenshotCaptured>| {
        *sink.lock().unwrap() = Some(captured.image.clone());
    });
    for _ in 0..600 {
        app.update();
        if seen.lock().unwrap().is_some() {
            break;
        }
    }
    let image = seen.lock().unwrap().take().expect("read back");
    let (width, height) = (image.width(), image.height());
    image::RgbaImage::from_raw(width, height, image.data.expect("pixels")).expect("RGBA8 rows")
}

/// An image of `rgba` sampled nearest (1:1 checks).
pub(crate) fn image(size: [u32; 2], rgba: Vec<u8>, format: TextureFormat) -> Image {
    let mut image = Image::new(
        Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// `draws` on an APT canvas (apt_canvas::Canvas: its own camera, target and slots, `textures` inserted as a host fills
/// its pictures) composited by `camera`, as the game's screens are.
fn draw_canvas(app: &mut App, camera: Entity, draws: &[Draw], root: &Path, textures: &[(&str, Handle<Image>)]) {
    let window = Window { resolution: SIZE.into(), ..default() };
    let world = app.world_mut();
    let mut state = SystemState::<(Commands, ResMut<Assets<Image>>, ResMut<Assets<HudComposite>>, ResMut<Assets<Mesh>>, ResMut<Assets<HudMaterial>>)>::new(world);
    let canvas_camera = {
        let (mut commands, mut images, mut composites, mut meshes, mut materials) = state.get_mut(world);
        let mut canvas = Canvas::new(&mut commands, &mut images, &mut composites, &window, root.to_path_buf(), LAYER, -1);
        for (key, texture) in textures {
            canvas.insert_texture(key, texture.clone());
        }
        canvas.draw(draws, &mut commands, &mut images, &mut meshes, &mut materials);
        commands.spawn((MaterialNode(canvas.composite.clone()), UiTargetCamera(camera), full()));
        canvas.camera()
    };
    state.apply(world);
    world.get_mut::<Camera>(canvas_camera).unwrap().is_active = true;
}

/// `draws` (movie coordinates; textures under `root`) drawn on the GPU as the game shows a screen: an APT canvas
/// composited by the presentation camera over the raster's backdrop, at 1280 x 720; the frame read back.
pub(crate) fn gpu_render(draws: &[Draw], root: &Path) -> image::RgbaImage {
    let mut app = gpu_app();
    let target = new_target(&mut app);
    let camera = presentation(&mut app, &target);
    draw_canvas(&mut app, camera, draws, root, &[]);
    settle(&mut app);
    read_back(&mut app, &target)
}

/// The pixel where `gamma` and `linear` differ most (their largest channel difference) among those whose 5 x 5
/// neighbourhood is flat in both: away from every edge, so sampling and rounding there decide nothing.
pub(crate) fn widest_flat_difference(gamma: &image::RgbaImage, linear: &image::RgbaImage) -> (u32, u32) {
    let flat = |i: &image::RgbaImage, x: u32, y: u32| {
        let c = i.get_pixel(x, y);
        (y - 2..=y + 2).all(|v| (x - 2..=x + 2).all(|u| i.get_pixel(u, v) == c))
    };
    let mut best = (0, (0, 0));
    for y in 2..gamma.height() - 2 {
        for x in 2..gamma.width() - 2 {
            let (a, b) = (gamma.get_pixel(x, y), linear.get_pixel(x, y));
            let apart = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
            if apart > best.0 && flat(gamma, x, y) && flat(linear, x, y) {
                best = (apart, (x, y));
            }
        }
    }
    best.1
}

/// `panels` side by side, 8 black pixels apart, for the shots.
pub(crate) fn side_by_side(panels: &[&image::RgbaImage]) -> image::RgbaImage {
    let width = panels.iter().map(|p| p.width() + 8).sum::<u32>() - 8;
    let height = panels.iter().map(|p| p.height()).max().unwrap_or(0);
    let mut out = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
    let mut x = 0;
    for panel in panels {
        image::imageops::replace(&mut out, *panel, i64::from(x), 0);
        x += panel.width() + 8;
    }
    out
}

/// A test card for the native shots: a grey ramp across the top half (0 at the left, 255 at the right), eight colour
/// bars below (white, yellow, cyan, green, magenta, red, blue, black).
pub(crate) fn test_card() -> image::RgbaImage {
    const BARS: [[u8; 3]; 8] = [[255, 255, 255], [255, 255, 0], [0, 255, 255], [0, 255, 0], [255, 0, 255], [255, 0, 0], [0, 0, 255], [0, 0, 0]];
    image::RgbaImage::from_fn(SIZE[0], SIZE[1], |x, y| {
        if y < SIZE[1] / 2 {
            let v = (x * 255 / (SIZE[0] - 1)) as u8;
            image::Rgba([v, v, v, 255])
        } else {
            let [r, g, b] = BARS[(x * 8 / SIZE[0]) as usize];
            image::Rgba([r, g, b, 255])
        }
    })
}

/// The test card as the world's image under every UI node (graphics_menu's SceneView).
pub(crate) fn backdrop(app: &mut App, camera: Entity) {
    let card = image(SIZE, test_card().into_raw(), TextureFormat::Rgba8UnormSrgb);
    let handle = app.world_mut().resource_mut::<Assets<Image>>().add(card);
    app.world_mut().spawn((ImageNode::new(handle), UiTargetCamera(camera), full()));
}

/// Guards (lead 11-09): what is opaque reaches the screen byte for byte as the game presents it, every value of every
/// channel: an sRGB image node on the presentation camera (the world's frame after the tone pass; a movie) and an opaque
/// texture drawn through an APT canvas (a boot screen's video frame, in the canvas's format).
#[test]
fn opaque_images_reach_the_screen_unchanged() {
    let pattern: Vec<u8> =
        (0..4u32).flat_map(|y| (0..256u32).flat_map(move |x| [x as u8, (255 - x) as u8, ((x * 37 + y * 64) % 256) as u8, 255])).collect();
    let mut app = gpu_app();
    let target = new_target(&mut app);
    let camera = presentation(&mut app, &target);
    let (frame, video) = {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let frame = images.add(image([256, 4], pattern.clone(), TextureFormat::Rgba8UnormSrgb));
        (frame, images.add(image([256, 4], pattern.clone(), crate::apt_canvas::FORMAT)))
    };
    let at = |top| Node { position_type: PositionType::Absolute, left: px(0), top: px(top), width: px(256), height: px(4), ..default() };
    app.world_mut().spawn((ImageNode::new(frame), UiTargetCamera(camera), at(0)));
    draw_canvas(&mut app, camera, &[crate::boot::quad("guard-video", [256, 4], [0., 8., 256., 12.], [1.; 4])], Path::new("."), &[("guard-video", video)]);
    settle(&mut app);
    let shot = read_back(&mut app, &target);
    for y in 0..4 {
        for x in 0..256 {
            let want = &pattern[((y * 256 + x) * 4) as usize..][..4];
            assert_eq!(&shot.get_pixel(x, y).0[..], want, "the frame's image node at {x}, {y}");
            assert_eq!(&shot.get_pixel(x, 8 + y).0[..], want, "the canvas's video frame at {x}, {}", 8 + y);
        }
    }
}
