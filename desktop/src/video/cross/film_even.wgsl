@group(0) @binding(4) var first: texture_2d<f32>;
@group(0) @binding(5) var second: texture_2d<f32>;
@group(0) @binding(6) var third: texture_2d<f32>;

fn glance(sheet: u32, uv: vec2f) -> vec2f {
    switch sheet {
        case 0u: { return textureSampleLevel(first, even, uv, 0.0).rg; }
        case 1u: { return textureSampleLevel(second, even, uv, 0.0).rg; }
        default: { return textureSampleLevel(third, even, uv, 0.0).rg; }
    }
}
