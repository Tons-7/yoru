cbuffer Place : register(b0) {
    float2 area;
    float2 origin;
    float2 canvas;
    float2 ratio;
    float2 corner;
    float2 size;
};

struct Stamp {
    int2 at;
    uint2 size;
    uint2 from;
    uint page;
    uint color;
};

StructuredBuffer<Stamp> stamps : register(t0);
Texture2D<float> first : register(t0);
Texture2D<float> second : register(t1);
Texture2D<float> third : register(t2);
Texture2D<float> fourth : register(t3);
Texture2D<float4> sheet : register(t0);

struct Dab {
    float4 at : SV_Position;
    nointerpolation float4 color : COLOR;
    nointerpolation int3 from : FROM;
};

float4 spot(float2 pixels) {
    return float4(pixels / area * float2(2, -2) + float2(-1, 1), 0, 1);
}

float2 side(uint id) {
    return float2(id & 1, id >> 1);
}

Dab stamp(uint id : SV_VertexID, uint which : SV_InstanceID) {
    Stamp now = stamps[which];
    Dab dab;
    dab.at = spot(now.at + side(id) * now.size);
    dab.color = (now.color >> uint4(0, 8, 16, 24) & 255) / 255.0;
    dab.from = int3(int2(now.from) - now.at - int2(origin), now.page);
    return dab;
}

float4 ink(Dab dab) : SV_Target {
    int3 place = int3(int2(dab.at.xy) + dab.from.xy, 0);
    float cover;
    [branch] switch (dab.from.z) {
        case 0: cover = first.Load(place); break;
        case 1: cover = second.Load(place); break;
        case 2: cover = third.Load(place); break;
        default: cover = fourth.Load(place); break;
    }
    return float4(dab.color.rgb, dab.color.a * cover);
}

static const float MOST_SCALE = 16;

float2 widen() {
    return clamp(ratio, 1, MOST_SCALE);
}

float4 lay(uint id : SV_VertexID) : SV_Position {
    float2 margin = 2 * max(ratio, 1);
    return spot((corner - margin + side(id) * (size + 2 * margin)) / ratio);
}

float weight(float far) {
    far = abs(far);
    if (far < 1)
        return 1 + far * far * (1.5 * far - 2.5);
    if (far < 2)
        return 2 + far * (-4 + far * (2.5 - 0.5 * far));
    return 0;
}

float total(float place, float scale, int low, int high) {
    float sum = 0;
    [loop] for (int at = low; at <= high; at++)
        sum += weight((at - place) / scale);
    return sum;
}

float4 stretch(float4 at : SV_Position) : SV_Target {
    float2 scale = widen();
    float2 place = (at.xy - origin) * ratio - corner - 0.5;
    int2 low = max(int2(ceil(place - 2 * scale)), -int2(corner));
    int2 high = min(int2(floor(place + 2 * scale)), int2(canvas - corner) - 1);
    float all = total(place.x, scale.x, low.x, high.x) * total(place.y, scale.y, low.y, high.y);
    low = max(low, 0);
    high = min(high, int2(size) - 1);
    float4 sum = 0;
    [loop] for (int y = low.y; y <= high.y; y++) {
        float4 row = 0;
        [loop] for (int x = low.x; x <= high.x; x++)
            row += sheet.Load(int3(x, y, 0)) * weight((x - place.x) / scale.x);
        sum += row * weight((y - place.y) / scale.y);
    }
    sum /= all;
    float alpha = saturate(sum.a);
    return float4(clamp(sum.rgb, 0, alpha), alpha);
}
