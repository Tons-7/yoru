@group(0) @binding(4) var first: texture_2d<u32>;
@group(0) @binding(5) var second: texture_2d<u32>;
@group(0) @binding(6) var third: texture_2d<u32>;

fn size_of(sheet: u32) -> vec2i {
    switch sheet {
        case 0u: { return vec2i(textureDimensions(first)); }
        case 1u: { return vec2i(textureDimensions(second)); }
        default: { return vec2i(textureDimensions(third)); }
    }
}

fn seat(sheet: u32, at: vec2i) -> vec2f {
    switch sheet {
        case 0u: { return vec2f(textureLoad(first, at, 0).rg); }
        case 1u: { return vec2f(textureLoad(second, at, 0).rg); }
        default: { return vec2f(textureLoad(third, at, 0).rg); }
    }
}

fn glance(sheet: u32, uv: vec2f) -> vec2f {
    let size = size_of(sheet);
    let place = uv * vec2f(size) - 0.5;
    let corner = floor(place + 0.001);
    let f = clamp(place - corner, vec2f(0.0), vec2f(1.0));
    let last = size - 1;
    let low = clamp(vec2i(corner), vec2i(0), last);
    let high = clamp(vec2i(corner) + 1, vec2i(0), last);
    var above = seat(sheet, low);
    if (f.x > 0.002) {
        above = mix(above, seat(sheet, vec2i(high.x, low.y)), f.x);
    }
    if (f.y <= 0.002) {
        return above / 65535.0;
    }
    var below = seat(sheet, vec2i(low.x, high.y));
    if (f.x > 0.002) {
        below = mix(below, seat(sheet, high), f.x);
    }
    return mix(above, below, f.y) / 65535.0;
}
