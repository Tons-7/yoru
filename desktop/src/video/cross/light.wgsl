struct Tone {
    inward: array<vec4f, 3>,
    outward: array<vec4f, 3>,
    back: array<vec4f, 3>,
    white: f32,
    most: f32,
    most_code: f32,
    hlg: f32,
    soft: f32,
    bright: f32,
    spare: vec2f,
}

struct Meter {
    grid: vec2u,
    rise: f32,
    fall: f32,
    fresh: f32,
    limit: f32,
    leap: f32,
    idle: f32,
}

@group(1) @binding(0) var<uniform> tone: Tone;
@group(1) @binding(1) var<uniform> level: vec4f;
@group(1) @binding(2) var<uniform> meter: Meter;
@group(1) @binding(3) var<storage, read_write> bins: array<atomic<u32>, BINS>;
@group(1) @binding(4) var<storage, read_write> gauge: vec4f;

const BINS = 512u;
const SIDE = 16u;
const BLINKS = 0.00005;
const CUT = vec2f(0.015, 0.045);
const HALVINGS = 8;
const DIMMING = 0.7;
const GRAZE = 1.01;

const M1 = 2610.0 / 16384.0;
const M2 = 2523.0 / 32.0;
const C1 = 3424.0 / 4096.0;
const C2 = 2413.0 / 128.0;
const C3 = 2392.0 / 128.0;

const LUMA = vec3f(0.2627, 0.6780, 0.0593);
const TO_CONES = mat3x3f(
    1688.0 / 4096.0, 2146.0 / 4096.0, 262.0 / 4096.0,
    683.0 / 4096.0, 2951.0 / 4096.0, 462.0 / 4096.0,
    99.0 / 4096.0, 309.0 / 4096.0, 3688.0 / 4096.0
);
const FROM_CONES = mat3x3f(
    3.436606694333, -2.506452118656, 0.069845424323,
    -0.791329555599, 1.983600451793, -0.192270896194,
    -0.025949899691, -0.098913714712, 1.124863614402
);
const TO_TINT = mat3x3f(
    0.5, 0.5, 0.0,
    6610.0 / 4096.0, -13613.0 / 4096.0, 7003.0 / 4096.0,
    17933.0 / 4096.0, -17390.0 / 4096.0, -543.0 / 4096.0
);
const FROM_TINT = mat3x3f(
    1.0, 0.008609037038, 0.111029625003,
    1.0, -0.008609037038, -0.111029625003,
    1.0, 0.560031335711, -0.320627174987
);

fn from_pq(code: vec3f) -> vec3f {
    let p = pow(saturate(code), vec3f(1.0 / M2));
    return pow(max(p - C1, vec3f(0.0)) / (C2 - C3 * p), vec3f(1.0 / M1));
}

fn to_pq(light: vec3f) -> vec3f {
    let p = pow(saturate(light), vec3f(M1));
    return pow((C1 + C2 * p) / (1.0 + C3 * p), vec3f(M2));
}

fn from_hlg(code: vec3f) -> vec3f {
    let high = (exp((code - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
    let scene = select(high, code * code / 3.0, code <= vec3f(0.5));
    return 0.1 * scene * pow(max(dot(scene, LUMA), 1e-9), 0.2);
}

fn across(one: vec4f, two: vec4f, three: vec4f, light: vec3f) -> vec3f {
    return vec3f(dot(one.xyz, light), dot(two.xyz, light), dot(three.xyz, light));
}

fn outward(light: vec3f) -> vec3f {
    return across(tone.outward[0], tone.outward[1], tone.outward[2], light);
}

fn shine(place: vec2f) -> vec3f {
    let code = signal(place);
    var light: vec3f;
    if (tone.hlg > 0.5) {
        light = from_hlg(code);
    } else {
        light = from_pq(code);
    }
    return max(across(tone.inward[0], tone.inward[1], tone.inward[2], light), vec3f(0.0));
}

fn to_tint(light: vec3f) -> vec3f {
    return to_pq(light * TO_CONES) * TO_TINT;
}

fn from_tint(tint: vec3f) -> vec3f {
    return from_pq(tint * FROM_TINT) * FROM_CONES;
}

var<workgroup> own: array<atomic<u32>, BINS>;

@compute @workgroup_size(SIDE, SIDE, 1)
fn count(@builtin(global_invocation_id) at: vec3u, @builtin(local_invocation_index) one: u32) {
    for (var bin = one; bin < BINS; bin += SIDE * SIDE) {
        atomicStore(&own[bin], 0u);
    }
    workgroupBarrier();
    if (all(at.xy < meter.grid)) {
        let cones = to_pq(shine((vec2f(at.xy) + 0.5) / vec2f(meter.grid)) * TO_CONES);
        atomicAdd(&own[min(u32((cones.x + cones.y) / 2.0 * f32(BINS)), BINS - 1u)], 1u);
    }
    workgroupBarrier();
    for (var bin = one; bin < BINS; bin += SIDE * SIDE) {
        let seen = atomicLoad(&own[bin]);
        if (seen > 0u) {
            atomicAdd(&bins[bin], seen);
        }
    }
}

@compute @workgroup_size(1, 1, 1)
fn judge() {
    var total = 0.0;
    var sum = 0.0;
    for (var bin = 0u; bin < BINS; bin++) {
        let seen = f32(atomicLoad(&bins[bin]));
        total += seen;
        sum += seen * (f32(bin) + 0.5) / f32(BINS);
    }
    var left = total * BLINKS;
    var at = BINS - 1u;
    while (at > 0u) {
        let seen = f32(atomicLoad(&bins[at]));
        if (seen > left) {
            break;
        }
        left -= seen;
        at--;
    }
    let top = min((f32(at) + 1.0 - left / max(f32(atomicLoad(&bins[at])), 1.0)) / f32(BINS), meter.limit);
    let average = sum / max(total, 1.0);
    let old = gauge;
    var cut = 1.0;
    if (meter.fresh <= 0.5) {
        cut = smoothstep(CUT.x, CUT.y, abs(average - old.y));
    }
    let calm = mix(old.x, top, max(cut, select(meter.fall, meter.rise, top > old.x)));
    let quick = mix(old.z, top, max(cut, select(meter.fall, meter.leap, top > old.z)));
    gauge = vec4f(calm, average, max(quick, calm), 0.0);
    for (var bin = 0u; bin < BINS; bin++) {
        atomicStore(&bins[bin], 0u);
    }
}

fn eased(code: f32, calm: f32, top: f32) -> f32 {
    let knee = min(2.0 * tone.most_code - calm, 1.5 * tone.most_code - 0.5 * top);
    if (code <= knee) {
        return code;
    }
    let room = top - knee;
    let x = min((code - knee) / room, 1.0);
    let bend = x * (1.0 - x) * (1.0 - x) + (tone.most_code - knee) / room * x * x * (3.0 - 2.0 * x);
    return max(knee + room * bend, 0.0);
}

fn hull(code: f32) -> f32 {
    return code * (code - 3.0) * (code - 3.0);
}

fn on_screen(tint: vec3f, amount: f32) -> vec3f {
    let light = from_tint(vec3f(tint.x, tint.yz * amount));
    if (tone.bright > 0.5) {
        return light;
    }
    return outward(light);
}

fn highest(light: vec3f) -> f32 {
    return max(light.r, max(light.g, light.b));
}

fn outside(light: vec3f) -> f32 {
    return max(highest(light) / tone.most - GRAZE, -min(light.r, min(light.g, light.b)) / tone.most);
}

fn recoded(tint: vec3f, code: f32) -> vec3f {
    return vec3f(code, tint.yz * hull(code) / max(hull(tint.x), 1e-6));
}

fn dimmed(tint: vec3f) -> vec3f {
    let over = highest(on_screen(tint, 1.0)) / tone.most;
    if (over <= 1.0) {
        return tint;
    }
    return recoded(tint, mix(tint.x, to_pq(from_pq(vec3f(tint.x)) / over).x, DIMMING));
}

fn within(tint: vec3f) -> vec3f {
    var low = 0.0;
    var high = 1.0 / (1.0 - tone.soft);
    var over = outside(on_screen(tint, high));
    if (over <= 0.0) {
        return on_screen(tint, 1.0);
    }
    var under = min(outside(on_screen(tint, 0.0)), 0.0);
    for (var turn = 0; turn < HALVINGS; turn++) {
        let middle = (low + high) / 2.0;
        let there = outside(on_screen(tint, middle));
        if (there > 0.0) {
            high = middle;
            over = there;
        } else {
            low = middle;
            under = there;
        }
    }
    let edge = low + (high - low) * under / (under - over);
    var amount = 1.0;
    if (tone.soft > 0.0) {
        let far = max(1.0 / max(edge, 1e-4) - 1.0 + tone.soft, 0.0);
        amount = 1.0 - tone.soft + tone.soft * far / (tone.soft + far);
    }
    return on_screen(tint, min(amount * edge, 1.0));
}

fn to_page(light: vec3f) -> vec3f {
    if (tone.bright < 0.5) {
        return pow(saturate(light / tone.most), vec3f(1.0 / 2.4));
    }
    let code = outward(light) / tone.white;
    let size = abs(code);
    let high = 1.055 * pow(max(size, vec3f(1e-9)), vec3f(1.0 / 2.4)) - 0.055;
    return sign(code) * select(high, size * 12.92, size <= vec3f(0.0031308));
}

@fragment
fn glow(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let light = shine(at.xy / sizes.source);
    let top = level.z;
    if (tone.bright > 0.5 && top <= tone.most_code && outside(light) <= 0.0) {
        return vec4f(to_page(light), 1.0);
    }
    var tint = to_tint(light);
    if (top > tone.most_code) {
        tint = recoded(tint, eased(tint.x, level.x, top));
    }
    tint.x = min(tint.x, tone.most_code);
    return vec4f(to_page(within(dimmed(tint))), 1.0);
}

fn from_page(at: vec2f) -> vec3f {
    let code = textureLoad(whole, vec2i(at), 0).rgb;
    let size = abs(code);
    let high = pow((size + 0.055) / 1.055, vec3f(2.4));
    let there = sign(code) * select(high, size / 12.92, size <= vec3f(0.04045)) * tone.white;
    return clamp(across(tone.back[0], tone.back[1], tone.back[2], there), vec3f(0.0), vec3f(tone.most));
}

@fragment
fn finish(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(saturate(to_pq(from_page(at.xy)) + (noise(at.xy) - 0.5) / 1023.0), 1.0);
}

@fragment
fn finish_linear(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(outward(from_page(at.xy)) / tone.white, 1.0);
}
