// HDR frames (SessionOptions::frames): the encodings' transfer functions and the analysis view, appended to
// hdr_in.wgsl and to render_tex.wgsl's HDR variants. Linear values are relative to SDR white.
// enc / white: the frames' encoding and SDR white; wdom / wwhite: the render's; rt: the render's is not the frames'
struct HdrPar { enc: u32, wdom: u32, rt: u32, _a: u32, white: f32, wwhite: f32, head: f32, _b: f32 };
@group(0) @binding(13) var<uniform> hp: HdrPar;

const BT2020_TO_709: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(1.6604910, -0.1245505, -0.0181508),
    vec3<f32>(-0.5876411, 1.1328999, -0.1005789),
    vec3<f32>(-0.0728499, -0.0083494, 1.1187297));
const PQ_M1: f32 = 0.1593017578125; const PQ_M2: f32 = 78.84375;
const PQ_C1: f32 = 0.8359375; const PQ_C2: f32 = 18.8515625; const PQ_C3: f32 = 18.6875;

fn srgb_lin(c: vec3<f32>) -> vec3<f32> {
    let a = abs(c);
    return sign(c) * select(pow((a + 0.055) / 1.055, vec3<f32>(2.4)), a / 12.92, a <= vec3<f32>(0.04045));
}
fn lin_srgb(l: vec3<f32>) -> vec3<f32> {
    let a = abs(l);
    return sign(l) * select(1.055 * pow(a, vec3<f32>(1.0 / 2.4)) - 0.055, 12.92 * a, a <= vec3<f32>(0.0031308));
}
// PQ code -> nits / 10000 and back
fn pq_lin(e: vec3<f32>) -> vec3<f32> {
    let p = pow(clamp(e, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / PQ_M2));
    return pow(max(p - PQ_C1, vec3<f32>(0.0)) / (PQ_C2 - PQ_C3 * p), vec3<f32>(1.0 / PQ_M1));
}
fn lin_pq(y: vec3<f32>) -> vec3<f32> {
    let p = pow(clamp(y, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(PQ_M1));
    return pow((PQ_C1 + PQ_C2 * p) / (1.0 + PQ_C3 * p), vec3<f32>(PQ_M2));
}
// a value of encoding `e` (0 sRGB, 1 linear, 2 PQ) <-> linear; `white` is SDR white in its units (PQ: nits); PQ
// mirrored below 0, where a converted scRGB frame keeps its colours outside BT.709
fn dec(e: u32, c: vec3<f32>, white: f32) -> vec3<f32> {
    switch e {
        case 0u: { return srgb_lin(c); }
        case 1u: { return c / white; }
        default: { return sign(c) * pq_lin(abs(c)) * (10000.0 / white); }
    }
}
fn enc(e: u32, l: vec3<f32>, white: f32) -> vec3<f32> {
    switch e {
        case 0u: { return lin_srgb(l); }
        case 1u: { return l * white; }
        default: { return sign(l) * lin_pq(abs(l) * (white / 10000.0)); }
    }
}
// linear (BT.709) -> the analysis view's linear 0..1: the frame's own below KNEE, above it rolled off (extended
// Reinhard, slope 1 at the knee) so that `head` times SDR white reaches 1
const KNEE: f32 = 0.5;
fn tone(l: vec3<f32>) -> vec3<f32> {
    let x = max(l - KNEE, vec3<f32>(0.0)) / (1.0 - KNEE);
    let w = (hp.head - KNEE) / (1.0 - KNEE);
    let y = x * (1.0 + x / (w * w)) / (1.0 + x);
    return min(select(l, KNEE + (1.0 - KNEE) * y, l > vec3<f32>(KNEE)), vec3<f32>(1.0));
}
// linear in the frame's primaries -> the analysis view's sRGB code
fn view(l: vec3<f32>) -> vec3<f32> {
    let m = select(l, BT2020_TO_709 * l, hp.enc == 2u);
    return lin_srgb(clamp(tone(m), vec3<f32>(0.0), vec3<f32>(1.0)));
}
