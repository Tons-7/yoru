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

Texture2D<float4> now : register(t0);
Texture2D<float4> before : register(t1);
SamplerState even : register(s0);

cbuffer Recipe : register(b0) {
    float2 size;
    float share;
    float unused;
};

static const float GRID = 8;
static const float2 MOST = 128;

float4 average(Corner corner) : SV_Target {
    float2 cell = floor(corner.at.xy);
    float2 from = floor(cell * size / GRID);
    float2 wide = max(floor((cell + 1) * size / GRID) - from, 1);
    int2 count = int2(clamp(ceil(wide / 2), 1, MOST));
    float3 sum = 0;
    for (int y = 0; y < count.y; y++)
        for (int x = 0; x < count.x; x++)
            sum += saturate(now.SampleLevel(even, (from + (float2(x, y) + 0.5) / count * wide) / size, 0).rgb);
    return float4(sum / (count.x * count.y), 1);
}

float4 blend(Corner corner) : SV_Target {
    int3 at = int3(corner.at.xy, 0);
    return lerp(before.Load(at), now.Load(at), share);
}
