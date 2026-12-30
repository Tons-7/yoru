struct Frame {
    source: vec2f,
    made: vec2f,
    taps: vec2u,
    unused: vec2u,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<uniform> weight: array<vec4f, WEIGHTS>;
@group(0) @binding(2) var picture: texture_2d<f32>;
@group(0) @binding(3) var peaks: texture_2d<f32>;
@group(0) @binding(4) var even: sampler;
@group(0) @binding(5) var into0: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var into1: texture_storage_2d<rgba16float, write>;

const LUMA = vec3f(0.299, 0.587, 0.114);

fn weigh(value: vec4f, at: u32) -> vec4f {
    let size = abs(value);
    return value.x * weight[at] + value.y * weight[at + 1] + value.z * weight[at + 2] + value.w * weight[at + 3]
        + size.x * weight[at + 4] + size.y * weight[at + 5] + size.z * weight[at + 6] + size.w * weight[at + 7];
}

fn tint(color: vec3f, at: u32) -> vec4f {
    return color.r * weight[at] + color.g * weight[at + 1] + color.b * weight[at + 2];
}

fn calm(color: vec3f, uv: vec2f) -> vec3f {
    return color - max(dot(color, LUMA) - textureSampleLevel(peaks, even, uv, 0.0).r, 0.0);
}

fn smoothed(uv: vec2f) -> vec3f {
    return textureSampleLevel(picture, even, uv, 0.0).rgb;
}
