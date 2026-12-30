const BLUR = array<f32, 5>(0.06136, 0.24477, 0.38774, 0.24477, 0.06136);

fn light_at(at: vec2i) -> f32 {
    let last = vec2i(textureDimensions(picture)) - 1;
    return dot(textureLoad(picture, clamp(at, vec2i(0), last), 0).rgb, LUMA);
}

fn row_at(at: vec2i) -> vec3f {
    let last = vec2i(textureDimensions(layer0)) - 1;
    return textureLoad(layer0, clamp(at, vec2i(0), last), 0).rgb;
}

@compute @workgroup_size(8, 8)
fn resize(@builtin(global_invocation_id) id: vec3u) {
    textureStore(into0, id.xy, vec4f(smoothed((vec2f(id.xy) + 0.5) * frame.made), 1.0));
}

@compute @workgroup_size(8, 8)
fn shrink(@builtin(global_invocation_id) id: vec3u) {
    var sum = vec3f(0.0);
    for (var y = 0u; y < frame.taps.y; y++) {
        for (var x = 0u; x < frame.taps.x; x++) {
            let part = (vec2f(f32(x), f32(y)) + 0.5) / vec2f(frame.taps);
            sum += smoothed((vec2f(id.xy) + part) * frame.made);
        }
    }
    textureStore(into0, id.xy, vec4f(sum / f32(frame.taps.x * frame.taps.y), 1.0));
}

@compute @workgroup_size(8, 8)
fn brightest_across(@builtin(global_invocation_id) id: vec3u) {
    var most = 0.0;
    for (var x = -2; x <= 2; x++) {
        most = max(most, light_at(vec2i(id.xy) + vec2i(x, 0)));
    }
    textureStore(into0, id.xy, vec4f(most));
}

@compute @workgroup_size(8, 8)
fn brightest_down(@builtin(global_invocation_id) id: vec3u) {
    var most = 0.0;
    for (var y = -2; y <= 2; y++) {
        most = max(most, row_at(vec2i(id.xy) + vec2i(0, y)).r);
    }
    textureStore(into0, id.xy, vec4f(most));
}

@compute @workgroup_size(8, 8)
fn lines_across(@builtin(global_invocation_id) id: vec3u) {
    var share = BLUR;
    var blur = 0.0;
    var least = 1e9;
    var most = -1e9;
    for (var x = -2; x <= 2; x++) {
        let light = light_at(vec2i(id.xy) + vec2i(x, 0));
        blur += light * share[x + 2];
        if (abs(x) < 2) {
            least = min(least, light);
            most = max(most, light);
        }
    }
    textureStore(into0, id.xy, vec4f(blur, least, most, 0.0));
}

@compute @workgroup_size(8, 8)
fn lines_down(@builtin(global_invocation_id) id: vec3u) {
    var share = BLUR;
    var blur = 0.0;
    var least = 1e9;
    var most = -1e9;
    for (var y = -2; y <= 2; y++) {
        let row = row_at(vec2i(id.xy) + vec2i(0, y));
        blur += row.x * share[y + 2];
        if (abs(y) < 2) {
            least = min(least, row.y);
            most = max(most, row.z);
        }
    }
    let last = vec2i(textureDimensions(picture)) - 1;
    let color = textureLoad(picture, min(vec2i(id.xy), last), 0).rgb;
    let light = dot(color, LUMA);
    var edge = (light - blur) * 0.6;
    let size = abs(edge);
    if (size > 0.001) {
        edge = sign(edge) * (pow((size - 0.001) / 0.099, 0.6) * 0.099 + 0.001);
    }
    textureStore(into0, id.xy, vec4f(color + clamp(light + edge, least, most) - light, 1.0));
}
