#import bevy_ui::ui_vertex_output::UiVertexOutput
struct HudWarp {
    inverse: mat3x3<f32>,
    view: vec4<f32>,
    on: u32,
}
@group(1) @binding(0) var hud: texture_2d<f32>;
@group(1) @binding(1) var hud_sampler: sampler;
@group(1) @binding(2) var<uniform> warp: HudWarp;
@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    var uv = in.uv;
    var inside = 1.0;
    if warp.on != 0u {
        // A 3D HUD layer: this pixel's stage point back through the layer's projection to the flat stage.
        let p = warp.inverse * vec3<f32>(warp.view.xy + in.uv * warp.view.zw, 1.0);
        uv = (p.xy / p.z - warp.view.xy) / warp.view.zw;
        inside = select(0.0, 1.0, all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0)) && p.z > 0.0);
    }
    return textureSample(hud, hud_sampler, uv) * inside;
}
