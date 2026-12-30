struct Place {
    room: vec2f,
    origin: vec2f,
    canvas: vec2f,
    ratio: vec2f,
    corner: vec2f,
    size: vec2f,
}

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var first: texture_2d<f32>;
@group(0) @binding(2) var second: texture_2d<f32>;
@group(0) @binding(3) var third: texture_2d<f32>;
@group(0) @binding(4) var fourth: texture_2d<f32>;

struct Stamp {
    @location(0) at: vec2i,
    @location(1) size: vec2u,
    @location(2) corner: vec2u,
    @location(3) page: u32,
    @location(4) color: vec4f,
}

struct Dab {
    @builtin(position) at: vec4f,
    @location(0) @interpolate(flat) color: vec4f,
    @location(1) @interpolate(flat) corner: vec3i,
}

fn spot(pixels: vec2f) -> vec4f {
    return vec4f((place.origin + pixels) / place.room * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

fn side(id: u32) -> vec2u {
    return vec2u(id & 1u, id >> 1u);
}

@vertex
fn stamp(@builtin(vertex_index) id: u32, now: Stamp) -> Dab {
    var dab: Dab;
    dab.at = spot(vec2f(now.at + vec2i(side(id) * now.size)));
    dab.color = now.color;
    dab.corner = vec3i(vec2i(now.corner) - now.at - vec2i(place.origin), i32(now.page));
    return dab;
}

@fragment
fn ink(dab: Dab) -> @location(0) vec4f {
    let seat = vec2i(dab.at.xy) + dab.corner.xy;
    var cover: f32;
    switch dab.corner.z {
        case 0: { cover = textureLoad(first, seat, 0).r; }
        case 1: { cover = textureLoad(second, seat, 0).r; }
        case 2: { cover = textureLoad(third, seat, 0).r; }
        default: { cover = textureLoad(fourth, seat, 0).r; }
    }
    return vec4f(dab.color.rgb, dab.color.a * cover);
}

const MOST_SCALE = 16.0;

@vertex
fn lay(@builtin(vertex_index) id: u32) -> @builtin(position) vec4f {
    let margin = 2.0 * max(place.ratio, vec2f(1.0));
    return spot((place.corner - margin + vec2f(side(id)) * (place.size + 2.0 * margin)) / place.ratio);
}

fn weight(offset: f32) -> f32 {
    let far = abs(offset);
    if (far < 1.0) {
        return 1.0 + far * far * (1.5 * far - 2.5);
    }
    if (far < 2.0) {
        return 2.0 + far * (-4.0 + far * (2.5 - 0.5 * far));
    }
    return 0.0;
}

fn total(middle: f32, scale: f32, low: i32, high: i32) -> f32 {
    var sum = 0.0;
    for (var at = low; at <= high; at++) {
        sum += weight((f32(at) - middle) / scale);
    }
    return sum;
}

@fragment
fn stretch(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let scale = clamp(place.ratio, vec2f(1.0), vec2f(MOST_SCALE));
    let middle = (at.xy - place.origin) * place.ratio - place.corner - 0.5;
    var low = max(vec2i(ceil(middle - 2.0 * scale)), -vec2i(place.corner));
    var high = min(vec2i(floor(middle + 2.0 * scale)), vec2i(place.canvas - place.corner) - 1);
    let all = total(middle.x, scale.x, low.x, high.x) * total(middle.y, scale.y, low.y, high.y);
    low = max(low, vec2i(0));
    high = min(high, vec2i(place.size) - 1);
    var sum = vec4f(0.0);
    for (var y = low.y; y <= high.y; y++) {
        var row = vec4f(0.0);
        for (var x = low.x; x <= high.x; x++) {
            row += textureLoad(first, vec2i(x, y), 0) * weight((f32(x) - middle.x) / scale.x);
        }
        sum += row * weight((f32(y) - middle.y) / scale.y);
    }
    sum /= all;
    let alpha = saturate(sum.a);
    return vec4f(clamp(sum.rgb, vec3f(0.0), vec3f(alpha)), alpha);
}
