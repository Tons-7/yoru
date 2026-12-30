struct Colors {
    frame: vec4f,
    red: vec4f,
    green: vec4f,
    blue: vec4f,
    shift: vec2f,
    edge: vec2f,
    gain: f32,
    planar: f32,
    woven: vec2f,
}

@group(0) @binding(3) var<uniform> colors: Colors;

const COMBED = vec2f(0.0004, 0.0016);

fn row(sheet: u32, across: f32, number: f32, tall: f32) -> vec2f {
    return glance(sheet, vec2f(across, (number + 0.5) * tall));
}

fn unwoven(sheet: u32, across: f32, number: f32, tall: f32) -> vec2f {
    let own = row(sheet, across, number, tall);
    if (fract(number * 0.5) < 0.25) {
        return own;
    }
    let above = row(sheet, across, number - 1.0, tall);
    var below = above;
    if (number + 1.5 <= 1.0 / tall) {
        below = row(sheet, across, number + 1.0, tall);
    }
    let combed = smoothstep(vec2f(COMBED.x), vec2f(COMBED.y), (own - above) * (own - below));
    return mix(own, (above + below) * 0.5, combed);
}

fn part(sheet: u32, uv: vec2f, tall: f32) -> vec2f {
    if (tall <= 0.0) {
        return glance(sheet, uv);
    }
    let place = max(uv.y / tall - 0.5, 0.0);
    let number = floor(place + 0.001);
    let between = saturate(place - number);
    let upper = unwoven(sheet, uv.x, number, tall);
    if (between < 0.002) {
        return upper;
    }
    return mix(upper, unwoven(sheet, uv.x, min(number + 1.0, 1.0 / tall - 1.0), tall), between);
}

fn signal(place: vec2f) -> vec3f {
    let uv = colors.frame.xy + place * colors.frame.zw;
    let tint = min(uv + colors.shift, colors.edge);
    let light = part(0u, uv, colors.woven.x).r;
    var tints = part(1u, tint, colors.woven.y);
    if (colors.planar > 0.5) {
        tints.y = part(2u, tint, colors.woven.y).r;
    }
    let yuv = vec4f(vec3f(light, tints) * colors.gain, 1.0);
    return saturate(vec3f(dot(colors.red, yuv), dot(colors.green, yuv), dot(colors.blue, yuv)));
}

@fragment
fn color(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(signal(at.xy / sizes.source), 1.0);
}
