Texture2D<float4> picture : register(t0);
Texture2D<float> peaks : register(t1);
Texture2D<float4> layer[LAYERS] : register(t2);
RWTexture2D<float4> into[2] : register(u0);
SamplerState near : register(s0);
SamplerState smooth : register(s1);

cbuffer Frame : register(b0) {
    float2 source;
    float2 made;
    uint2 taps;
    uint2 unused;
};

cbuffer Weights : register(b1) {
    float4 weight[WEIGHTS];
};

static const float4 LUMA = float4(0.299, 0.587, 0.114, 0);

float4 mix(float4 from, uint at) {
    float4 size = abs(from);
    return from.x * weight[at] + from.y * weight[at + 1] + from.z * weight[at + 2] + from.w * weight[at + 3]
        + size.x * weight[at + 4] + size.y * weight[at + 5] + size.z * weight[at + 6] + size.w * weight[at + 7];
}

float3 calm(float3 color, float2 uv) {
#if CALM
    return color - max(dot(color, LUMA.rgb) - peaks.SampleLevel(smooth, uv, 0), 0);
#else
    return color;
#endif
}

[numthreads(8, 8, 1)]
void begin(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float4 sum[WIDE];
    uint o;
    [unroll] for (o = 0; o < WIDE; o++)
        sum[o] = weight[27 * WIDE + o];
    [unroll] for (int t = 0; t < 9; t++) {
        float3 color = picture.SampleLevel(near, uv, 0, int2(t / 3 - 1, t % 3 - 1)).rgb;
        [unroll] for (o = 0; o < WIDE; o++) {
            uint at = (t * WIDE + o) * 3;
            sum[o] += color.r * weight[at] + color.g * weight[at + 1] + color.b * weight[at + 2];
        }
    }
    [unroll] for (o = 0; o < WIDE; o++)
        into[o][id] = sum[o];
}

[numthreads(8, 8, 1)]
void think(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float4 sum[WIDE];
    uint o;
    [unroll] for (o = 0; o < WIDE; o++)
        sum[o] = weight[72 * WIDE * WIDE + o];
    [unroll] for (int t = 0; t < 9; t++) {
        [unroll] for (uint i = 0; i < WIDE; i++) {
            float4 from = layer[i].SampleLevel(near, uv, 0, int2(t / 3 - 1, t % 3 - 1));
            [unroll] for (o = 0; o < WIDE; o++)
                sum[o] += mix(from, ((t * WIDE + i) * WIDE + o) * 8);
        }
    }
    [unroll] for (o = 0; o < WIDE; o++)
        into[o][id] = sum[o];
}

[numthreads(8, 8, 1)]
void restore(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float4 sum = weight[LAYERS * 8];
    [unroll] for (uint i = 0; i < LAYERS; i++)
        sum += mix(layer[i].SampleLevel(near, uv, 0), i * 8);
    into[0][id] = float4(calm(picture.SampleLevel(near, uv, 0).rgb + sum.rgb, uv), 1);
}

[numthreads(8, 8, 1)]
void grow(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float4 sum[COLORS];
    uint o;
    [unroll] for (o = 0; o < COLORS; o++)
        sum[o] = weight[LAYERS * COLORS * 8 + o];
    [unroll] for (uint i = 0; i < LAYERS; i++) {
        float4 from = layer[i].SampleLevel(near, uv, 0);
        [unroll] for (o = 0; o < COLORS; o++)
            sum[o] += mix(from, (i * COLORS + o) * 8);
    }
    [unroll] for (uint part = 0; part < 4; part++) {
        uint2 at = id * 2 + uint2(part & 1, part >> 1);
        float2 place = (at + 0.5) * made;
        float3 more = float3(sum[0][part], sum[COLORS / 2][part], sum[COLORS - 1][part]);
        into[0][at] = float4(calm(picture.SampleLevel(smooth, place, 0).rgb + more, place), 1);
    }
}

[numthreads(8, 8, 1)]
void resize(uint2 id : SV_DispatchThreadID) {
    into[0][id] = float4(picture.SampleLevel(smooth, (id + 0.5) * made, 0).rgb, 1);
}

[numthreads(8, 8, 1)]
void shrink(uint2 id : SV_DispatchThreadID) {
    float3 sum = 0;
    for (uint y = 0; y < taps.y; y++)
        for (uint x = 0; x < taps.x; x++)
            sum += picture.SampleLevel(smooth, (id + (float2(x, y) + 0.5) / taps) * made, 0).rgb;
    into[0][id] = float4(sum / (taps.x * taps.y), 1);
}

[numthreads(8, 8, 1)]
void brightest_across(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float most = 0;
    [unroll] for (int x = -2; x <= 2; x++)
        most = max(most, dot(picture.SampleLevel(near, uv, 0, int2(x, 0)), LUMA));
    into[0][id] = most;
}

[numthreads(8, 8, 1)]
void brightest_down(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float most = 0;
    [unroll] for (int y = -2; y <= 2; y++)
        most = max(most, layer[0].SampleLevel(near, uv, 0, int2(0, y)).r);
    into[0][id] = most;
}

static const float BLUR[5] = { 0.06136, 0.24477, 0.38774, 0.24477, 0.06136 };

[numthreads(8, 8, 1)]
void lines_across(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float blur = 0;
    float2 range = float2(1e9, -1e9);
    [unroll] for (int x = -2; x <= 2; x++) {
        float light = dot(picture.SampleLevel(near, uv, 0, int2(x, 0)), LUMA);
        blur += light * BLUR[x + 2];
        if (abs(x) < 2)
            range = float2(min(range.x, light), max(range.y, light));
    }
    into[0][id] = float4(blur, range, 0);
}

[numthreads(8, 8, 1)]
void lines_down(uint2 id : SV_DispatchThreadID) {
    float2 uv = (id + 0.5) * source;
    float blur = 0;
    float2 range = float2(1e9, -1e9);
    [unroll] for (int y = -2; y <= 2; y++) {
        float3 row = layer[0].SampleLevel(near, uv, 0, int2(0, y)).rgb;
        blur += row.x * BLUR[y + 2];
        if (abs(y) < 2)
            range = float2(min(range.x, row.y), max(range.y, row.z));
    }
    float3 color = picture.SampleLevel(near, uv, 0).rgb;
    float light = dot(color, LUMA.rgb);
    float edge = (light - blur) * 0.6;
    float size = abs(edge);
    if (size > 0.001)
        edge = sign(edge) * (pow((size - 0.001) / 0.099, 0.6) * 0.099 + 0.001);
    into[0][id] = float4(color + clamp(light + edge, range.x, range.y) - light, 1);
}
