struct Recipe {
    size: vec2f,
    share: f32,
    unused: f32,
}

@group(0) @binding(0) var<uniform> recipe: Recipe;
@group(0) @binding(1) var now: texture_2d<f32>;
@group(0) @binding(2) var before: texture_2d<f32>;
@group(0) @binding(3) var even: sampler;
@group(0) @binding(4) var raw: texture_2d<u32>;

const GRID = 8.0;
const MOST = 128.0;

@vertex
fn cover(@builtin(vertex_index) id: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((id << 1) & 2), f32(id & 2));
    return vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn average(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let cell = floor(at.xy);
    let first = floor(cell * recipe.size / GRID);
    let wide = max(floor((cell + 1.0) * recipe.size / GRID) - first, vec2f(1.0));
    let count = vec2i(clamp(ceil(wide / 2.0), vec2f(1.0), vec2f(MOST)));
    var sum = vec3f(0.0);
    for (var y = 0; y < count.y; y++) {
        for (var x = 0; x < count.x; x++) {
            let part = (vec2f(f32(x), f32(y)) + 0.5) / vec2f(count);
            sum += saturate(textureSampleLevel(now, even, (first + part * wide) / recipe.size, 0.0).rgb);
        }
    }
    return vec4f(sum / f32(count.x * count.y), 1.0);
}

@fragment
fn blend(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let spot = vec2i(at.xy);
    return mix(textureLoad(before, spot, 0), textureLoad(now, spot, 0), recipe.share);
}

@fragment
fn lift(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(textureLoad(raw, vec2i(at.xy), 0)) / 65535.0;
}
