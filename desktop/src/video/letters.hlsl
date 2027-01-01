struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};

Corner cover(uint id : SV_VertexID) {
    Corner corner;
    corner.uv = float2((id << 1) & 2, id & 2);
    corner.at = float4(corner.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return corner;
}

Texture2D<float4> one : register(t0);
Texture2D<float4> two : register(t1);
Texture2D<float4> three : register(t2);
SamplerState even : register(s0);

static const float EDGE = 100.0 / 255;
static const float SAME = 24.5 / 255;
static const float CLOSE = 64.5 / 255;
static const float ALIKE = 32.5 / 255;
static const float STEP = 1.0 / 255;
static const float OLD = 2.5 / 255;
static const float DENSE = 0.15;
static const int CELL = 16;

int2 size_of(Texture2D<float4> sheet) {
    uint width, height;
    sheet.GetDimensions(width, height);
    return int2(width, height);
}

float light(float4 color) {
    return dot(color.rgb, float3(0.2126, 0.7152, 0.0722));
}

bool inside(int2 at, int2 size) {
    return all(at >= 0) && all(at < size);
}

float4 shrink(Corner corner) : SV_Target {
    uint width, height;
    one.GetDimensions(width, height);
    float2 wide = float2(ddx(corner.uv.x), ddy(corner.uv.y));
    float2 from = corner.uv - wide / 2;
    int2 count = int2(clamp(ceil(wide * float2(width, height) / 2 - 0.01), 1, 8));
    float3 sum = 0;
    for (int y = 0; y < count.y; y++)
        for (int x = 0; x < count.x; x++)
            sum += one.SampleLevel(even, from + (float2(x, y) + 0.5) / count * wide, 0).rgb;
    return float4(sum / (count.x * count.y), 1);
}

float4 blank(Corner corner) : SV_Target {
    return 0;
}

float4 copy(Corner corner) : SV_Target {
    return one.Load(int3(corner.at.xy, 0));
}

float4 look(Corner corner) : SV_Target {
    int2 at = int2(corner.at.xy), size = size_of(one);
    float a = light(one.Load(int3(at, 0))), b = light(two.Load(int3(at, 0)));
    float4 past = three.Load(int3(at, 0));
    bool same = abs(a - b) <= SAME, found = false;
    static const int2 AROUND[4] = { int2(-2, 0), int2(2, 0), int2(0, -2), int2(0, 2) };
    for (int i = 0; i < 4; i++) {
        int2 next = at + AROUND[i];
        if (!inside(next, size))
            continue;
        float p = light(one.Load(int3(next, 0))), q = light(two.Load(int3(next, 0)));
        float s = p - a, t = q - b;
        found = found || (same && abs(p - q) <= SAME && abs(s) > EDGE && abs(t) > EDGE && s * t > 0);
    }
    float had = past.g > 0.5 ? 1 : 0;
    float held = same && past.g > 0.5 ? max(past.r - STEP, 0) : 0;
    return float4(found ? min(past.r + STEP, 1) : held, had, same ? 0 : had, same ? 1 : 0);
}

float4 count(Corner corner) : SV_Target {
    int2 from = int2(corner.at.xy) * CELL, size = size_of(one);
    float3 sum = 0;
    for (int y = 0; y < CELL; y++)
        for (int x = 0; x < CELL; x++) {
            int2 at = from + int2(x, y);
            if (!inside(at, size))
                continue;
            float4 seen = one.Load(int3(at, 0));
            sum += float3(seen.r > OLD ? 1 : 0, seen.gb);
        }
    return float4(sum / (CELL * CELL), 1);
}

float4 keep(Corner corner) : SV_Target {
    int2 at = int2(corner.at.xy), size = size_of(one), grid = size_of(two), cell = at / CELL;
    float4 seen = one.Load(int3(at, 0));
    if (seen.a < 0.5)
        return 0;
    float seeds = 0, had = 0, lost = 0;
    for (int y = -1; y <= 1; y++)
        for (int x = -4; x <= 4; x++) {
            int2 next = cell + int2(x, y);
            if (!inside(next, grid))
                continue;
            float4 held = two.Load(int3(next, 0));
            had += held.g;
            lost += held.b;
            seeds += y == 0 && abs(x) <= 1 ? held.r : 0;
        }
    if (had > 0 && lost * 4 > had)
        return float4(seen.r, 0, seen.g, 1);
    bool kept = seen.r > OLD && seeds / 3 > DENSE;
    if (!kept && seen.g > 0.5)
        for (int v = -3; v <= 3; v++)
            for (int u = -3; u <= 3; u++) {
                int2 next = at + int2(u, v);
                kept = kept || (inside(next, size) && one.Load(int3(next, 0)).r > 0);
            }
    return float4(seen.r, kept ? 1 : 0, seen.g, 1);
}

float4 spread(Corner corner) : SV_Target {
    int2 at = int2(corner.at.xy), size = size_of(one);
    bool near = false, wide = false, hole = false;
    for (int y = -3; y <= 3; y++)
        for (int x = -3; x <= 3; x++) {
            int2 next = at + int2(x, y);
            if (!inside(next, size))
                continue;
            float4 kept = three.Load(int3(next, 0));
            bool held = max(kept.g, kept.b) > 0.5;
            hole = hole || kept.g > 0.5;
            wide = wide || held;
            near = near || (held && abs(x) <= 2 && abs(y) <= 2);
        }
    float off = abs(light(one.Load(int3(at, 0))) - light(two.Load(int3(at, 0))));
    bool back = (near && off <= CLOSE) || (wide && off <= ALIKE);
    return float4(back ? 1 : 0, hole ? 1 : 0, 0, 1);
}

float4 cut(Corner corner) : SV_Target {
    int3 at = int3(corner.at.xy, 0);
    return float4(one.Load(at).rgb, 1) * (two.Load(at).g > 0.5 ? 0 : 1);
}

float4 halve(Corner corner) : SV_Target {
    int2 from = int2(corner.at.xy) * 2, size = size_of(one);
    float4 sum = 0;
    for (int y = 0; y < 2; y++)
        for (int x = 0; x < 2; x++) {
            int2 at = from + int2(x, y);
            if (inside(at, size))
                sum += one.Load(int3(at, 0));
        }
    return sum / max(sum.a, 1);
}

float4 heal(Corner corner) : SV_Target {
    float4 own = one.Load(int3(corner.at.xy, 0));
    return own + two.SampleLevel(even, corner.uv, 0) * (1 - saturate(own.a));
}

float4 lift(Corner corner) : SV_Target {
    float4 own = one.Load(int3(corner.at.xy, 0));
    float hole = saturate(three.SampleLevel(even, corner.uv, 0).g * 2);
    float4 healed = two.SampleLevel(even, corner.uv, 0);
    return float4(healed.a > 0.01 ? lerp(own.rgb, healed.rgb / max(healed.a, 0.01), hole) : own.rgb, 1);
}

float4 put(Corner corner) : SV_Target {
    int3 at = int3(corner.at.xy, 0);
    float back = three.SampleLevel(even, corner.uv, 0).r;
    clip(back - 0.004);
    return float4((one.Load(at).rgb + two.Load(at).rgb) / 2, back);
}
