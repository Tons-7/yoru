struct Sizes {
    source: vec2f,
    taps: vec2f,
    area: vec4f,
}

@group(0) @binding(0) var<uniform> sizes: Sizes;
@group(0) @binding(1) var even: sampler;
@group(0) @binding(2) var whole: texture_2d<f32>;

@vertex
fn cover(@builtin(vertex_index) id: u32) -> @builtin(position) vec4f {
    let place = vec2f(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4f(place * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

fn taken(uv: vec2f) -> vec3f {
    return textureSampleLevel(whole, even, uv, 0.0).rgb;
}

fn sharp(uv: vec2f) -> vec3f {
    let place = uv * sizes.source;
    let middle = floor(place - 0.5) + 0.5;
    let f = place - middle;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let p0 = (middle - 1.0) / sizes.source;
    let p3 = (middle + 2.0) / sizes.source;
    let p12 = (middle + w2 / w12) / sizes.source;
    var sum = taken(vec2f(p0.x, p0.y)) * w0.x * w0.y;
    sum += taken(vec2f(p12.x, p0.y)) * w12.x * w0.y;
    sum += taken(vec2f(p3.x, p0.y)) * w3.x * w0.y;
    sum += taken(vec2f(p0.x, p12.y)) * w0.x * w12.y;
    sum += taken(vec2f(p12.x, p12.y)) * w12.x * w12.y;
    sum += taken(vec2f(p3.x, p12.y)) * w3.x * w12.y;
    sum += taken(vec2f(p0.x, p3.y)) * w0.x * w3.y;
    sum += taken(vec2f(p12.x, p3.y)) * w12.x * w3.y;
    sum += taken(vec2f(p3.x, p3.y)) * w3.x * w3.y;
    return sum;
}

fn resample(at: vec2f) -> vec3f {
    let uv = (at - sizes.area.xy) / sizes.area.zw;
    let count = max(vec2i(sizes.taps), vec2i(1));
    if (count.x == 1 && count.y == 1) {
        return sharp(uv);
    }
    var sum = vec3f(0.0);
    for (var y = 0; y < count.y; y++) {
        for (var x = 0; x < count.x; x++) {
            let step = (vec2f(vec2i(x, y)) + 0.5) / vec2f(count) - 0.5;
            sum += taken(uv + step / sizes.area.zw);
        }
    }
    return sum / f32(count.x * count.y);
}

fn noise(at: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(at, vec2f(0.06711056, 0.00583715))));
}

@fragment
fn fit(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(saturate(resample(at.xy) + (noise(at.xy) - 0.5) / 255.0), 1.0);
}

@fragment
fn wide(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(resample(at.xy), 1.0);
}
