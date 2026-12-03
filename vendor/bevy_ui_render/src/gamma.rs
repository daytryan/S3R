//! Skate 3 patch (vendor/README.md, APT-GAMMA): the UI of a camera with bevy_render's
//! [`GammaBlend::Ui`](bevy_render::view::GammaBlend) blends in gamma space, as the console draws its UI onto the
//! gamma-encoded frame buffer. Its UI view carries [`UiGamma`]: the pipelines target the main texture's non-sRGB view,
//! which `render_pass.rs` draws through, and their shaders write sRGB-encoded colour (`UI_GAMMA`; a `UiMaterial`'s
//! fragment shader gets it too).
use bevy_ecs::component::Component;
use bevy_render::render_resource::TextureFormat;
use bevy_shader::ShaderDefVal;

/// Render world: on the UI view of a camera with [`GammaBlend::Ui`](bevy_render::view::GammaBlend).
#[derive(Component, Clone, Copy, Debug)]
pub struct UiGamma;

/// A UI pipeline's colour target: a gamma view's is the non-sRGB format.
pub(crate) fn format(gamma: bool, format: TextureFormat) -> TextureFormat {
    if gamma {
        format.remove_srgb_suffix()
    } else {
        format
    }
}

/// A gamma view's shaders encode their colour (`UI_GAMMA`).
pub(crate) fn shader_defs(gamma: bool, defs: &mut Vec<ShaderDefVal>) {
    if gamma {
        defs.push("UI_GAMMA".into());
    }
}
