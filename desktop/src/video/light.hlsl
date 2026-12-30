cbuffer Tone : register(b2) {
    float4 inward[3];
    float4 outward[3];
    float4 back[3];
    float white;
    float most;
    float most_code;
    float hlg;
    float soft;
    float bright;
    float2 spare;
};

cbuffer Meter : register(b3) {
    uint2 grid;
    float rise;
    float fall;
    float fresh;
    float limit;
    float leap;
    float idle;
};

StructuredBuffer<float4> level : register(t3);
RWStructuredBuffer<uint> bins : register(u0);
RWStructuredBuffer<float4> gauge : register(u1);

static const uint BINS = 512;
static const uint SIDE = 16;
static const float BLINKS = 0.00005;
static const float2 CUT = float2(0.015, 0.045);
static const int HALVINGS = 8;
static const float DIMMING = 0.7;
static const float GRAZE = 1.01;

static const float M1 = 2610.0 / 16384;
static const float M2 = 2523.0 / 32;
static const float C1 = 3424.0 / 4096;
static const float C2 = 2413.0 / 128;
static const float C3 = 2392.0 / 128;

static const float3 LUMA = float3(0.2627, 0.6780, 0.0593);
static const float3x3 TO_CONES = {
    1688.0 / 4096, 2146.0 / 4096, 262.0 / 4096,
    683.0 / 4096, 2951.0 / 4096, 462.0 / 4096,
    99.0 / 4096, 309.0 / 4096, 3688.0 / 4096
};
static const float3x3 FROM_CONES = {
    3.436606694333, -2.506452118656, 0.069845424323,
    -0.791329555599, 1.983600451793, -0.192270896194,
    -0.025949899691, -0.098913714712, 1.124863614402
};
static const float3x3 TO_TINT = {
    0.5, 0.5, 0,
    6610.0 / 4096, -13613.0 / 4096, 7003.0 / 4096,
    17933.0 / 4096, -17390.0 / 4096, -543.0 / 4096
};
static const float3x3 FROM_TINT = {
    1, 0.008609037038, 0.111029625003,
    1, -0.008609037038, -0.111029625003,
    1, 0.560031335711, -0.320627174987
};

float3 from_pq(float3 code) {
    float3 p = pow(saturate(code), 1 / M2);
    return pow(max(p - C1, 0) / (C2 - C3 * p), 1 / M1);
}

float3 to_pq(float3 light) {
    float3 p = pow(saturate(light), M1);
    return pow((C1 + C2 * p) / (1 + C3 * p), M2);
}

float3 from_hlg(float3 code) {
    float3 scene = code <= 0.5 ? code * code / 3 : (exp((code - 0.55991073) / 0.17883277) + 0.28466892) / 12;
    return 0.1 * scene * pow(max(dot(scene, LUMA), 1e-9), 0.2);
}

float3 across(float4 rows[3], float3 light) {
    return float3(dot(rows[0].xyz, light), dot(rows[1].xyz, light), dot(rows[2].xyz, light));
}

float3 shine(float2 place) {
    float3 code = signal(place);
    return max(across(inward, hlg > 0.5 ? from_hlg(code) : from_pq(code)), 0);
}

float3 to_tint(float3 light) {
    return mul(TO_TINT, to_pq(mul(TO_CONES, light)));
}

float3 from_tint(float3 tint) {
    return mul(FROM_CONES, from_pq(mul(FROM_TINT, tint)));
}

groupshared uint own[BINS];

[numthreads(SIDE, SIDE, 1)]
void count(uint3 at : SV_DispatchThreadID, uint one : SV_GroupIndex) {
    for (uint bin = one; bin < BINS; bin += SIDE * SIDE)
        own[bin] = 0;
    GroupMemoryBarrierWithGroupSync();
    if (all(at.xy < grid)) {
        float3 cones = to_pq(mul(TO_CONES, shine((at.xy + 0.5) / grid)));
        InterlockedAdd(own[min(uint((cones.x + cones.y) / 2 * BINS), BINS - 1)], 1);
    }
    GroupMemoryBarrierWithGroupSync();
    for (uint full = one; full < BINS; full += SIDE * SIDE)
        if (own[full] > 0)
            InterlockedAdd(bins[full], own[full]);
}

[numthreads(1, 1, 1)]
void judge() {
    float all = 0;
    float sum = 0;
    for (uint bin = 0; bin < BINS; bin++) {
        all += bins[bin];
        sum += bins[bin] * (bin + 0.5) / BINS;
    }
    float left = all * BLINKS;
    int at = BINS - 1;
    while (at > 0 && bins[at] <= left)
        left -= bins[at--];
    float top = min((at + 1 - left / max(bins[at], 1)) / BINS, limit);
    float average = sum / max(all, 1);
    float4 old = gauge[0];
    float cut = fresh > 0.5 ? 1 : smoothstep(CUT.x, CUT.y, abs(average - old.y));
    float calm = lerp(old.x, top, max(cut, top > old.x ? rise : fall));
    float quick = lerp(old.z, top, max(cut, top > old.z ? leap : fall));
    gauge[0] = float4(calm, average, max(quick, calm), 0);
    for (uint clear = 0; clear < BINS; clear++)
        bins[clear] = 0;
}

float eased(float code, float calm, float top) {
    float knee = min(2 * most_code - calm, 1.5 * most_code - 0.5 * top);
    if (code <= knee)
        return code;
    float room = top - knee;
    float x = min((code - knee) / room, 1);
    float bend = x * (1 - x) * (1 - x) + (most_code - knee) / room * x * x * (3 - 2 * x);
    return max(knee + room * bend, 0);
}

float hull(float code) {
    return code * (code - 3) * (code - 3);
}

float3 on_screen(float3 tint, float amount) {
    float3 light = from_tint(float3(tint.x, tint.yz * amount));
    return bright > 0.5 ? light : across(outward, light);
}

float highest(float3 light) {
    return max(light.r, max(light.g, light.b));
}

float outside(float3 light) {
    return max(highest(light) / most - GRAZE, -min(light.r, min(light.g, light.b)) / most);
}

float3 recoded(float3 tint, float code) {
    return float3(code, tint.yz * hull(code) / max(hull(tint.x), 1e-6));
}

float3 dimmed(float3 tint) {
    float over = highest(on_screen(tint, 1)) / most;
    if (over <= 1)
        return tint;
    return recoded(tint, lerp(tint.x, to_pq(from_pq(tint.x) / over).x, DIMMING));
}

float3 within(float3 tint) {
    float low = 0;
    float high = 1 / (1 - soft);
    float over = outside(on_screen(tint, high));
    if (over <= 0)
        return on_screen(tint, 1);
    float under = min(outside(on_screen(tint, 0)), 0);
    [loop] for (int turn = 0; turn < HALVINGS; turn++) {
        float middle = (low + high) / 2;
        float there = outside(on_screen(tint, middle));
        if (there > 0) {
            high = middle;
            over = there;
        } else {
            low = middle;
            under = there;
        }
    }
    float edge = low + (high - low) * under / (under - over);
    float far = max(1 / max(edge, 1e-4) - 1 + soft, 0);
    float amount = soft > 0 ? 1 - soft + soft * far / (soft + far) : 1;
    return on_screen(tint, min(amount * edge, 1));
}

float3 to_page(float3 light) {
    if (bright < 0.5)
        return pow(saturate(light / most), 1 / 2.4);
    float3 code = across(outward, light) / white;
    float3 size = abs(code);
    return sign(code) * (size <= 0.0031308 ? size * 12.92 : 1.055 * pow(max(size, 1e-9), 1 / 2.4) - 0.055);
}

float4 glow(Corner corner) : SV_Target {
    float3 light = shine(corner.uv);
    float top = level[0].z;
    if (bright > 0.5 && top <= most_code && outside(light) <= 0)
        return float4(to_page(light), 1);
    float3 tint = to_tint(light);
    if (top > most_code)
        tint = recoded(tint, eased(tint.x, level[0].x, top));
    tint.x = min(tint.x, most_code);
    return float4(to_page(within(dimmed(tint))), 1);
}

float4 wide(Corner corner) : SV_Target {
    return float4(resample(corner.uv), 1);
}

float4 finish(Corner corner) : SV_Target {
    float3 code = first.Load(int3(corner.at.xy, 0)).rgb;
    float3 size = abs(code);
    float3 light = sign(code) * (size <= 0.04045 ? size / 12.92 : pow((size + 0.055) / 1.055, 2.4));
    light = clamp(across(back, light * white), 0, most);
    return float4(saturate(to_pq(light) + (noise(corner.at.xy) - 0.5) / 1023.0), 1);
}
