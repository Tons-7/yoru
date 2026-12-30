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

Texture2D<float4> first : register(t0);
Texture2D<float4> second : register(t1);
Texture2D<float4> third : register(t2);
SamplerState even : register(s0);

cbuffer Colors : register(b0) {
    float4 frame;
    float4 red;
    float4 green;
    float4 blue;
    float2 shift;
    float2 edge;
    float gain;
    float planar;
    float2 woven;
};

static const float2 COMBED = float2(0.0004, 0.0016);

float2 row(Texture2D<float4> from, float across, float number, float tall) {
    return from.SampleLevel(even, float2(across, (number + 0.5) * tall), 0).rg;
}

float2 unwoven(Texture2D<float4> from, float across, float number, float tall) {
    float2 own = row(from, across, number, tall);
    if (frac(number * 0.5) < 0.25)
        return own;
    float2 above = row(from, across, number - 1, tall);
    float2 below = number + 1.5 > 1 / tall ? above : row(from, across, number + 1, tall);
    float2 combed = smoothstep(COMBED.x, COMBED.y, (own - above) * (own - below));
    return lerp(own, (above + below) * 0.5, combed);
}

float2 part(Texture2D<float4> from, float2 uv, float tall) {
    if (tall <= 0)
        return from.SampleLevel(even, uv, 0).rg;
    float place = max(uv.y / tall - 0.5, 0);
    float number = floor(place + 0.001);
    float between = saturate(place - number);
    float2 upper = unwoven(from, uv.x, number, tall);
    if (between < 0.002)
        return upper;
    return lerp(upper, unwoven(from, uv.x, min(number + 1, 1 / tall - 1), tall), between);
}

float3 signal(float2 place) {
    float2 uv = frame.xy + place * frame.zw;
    float2 tint = min(uv + shift, edge);
    float3 yuv;
    yuv.x = part(first, uv, woven.x).r;
    if (planar > 0.5) {
        yuv.y = part(second, tint, woven.y).r;
        yuv.z = part(third, tint, woven.y).r;
    } else {
        yuv.yz = part(second, tint, woven.y);
    }
    float4 all = float4(yuv * gain, 1);
    return saturate(float3(dot(red, all), dot(green, all), dot(blue, all)));
}

float4 color(Corner corner) : SV_Target {
    return float4(signal(corner.uv), 1);
}

cbuffer Sizes : register(b1) {
    float2 source;
    float2 taps;
};

float3 sharp(float2 uv) {
    float2 place = uv * source;
    float2 middle = floor(place - 0.5) + 0.5;
    float2 f = place - middle;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 p0 = (middle - 1.0) / source;
    float2 p3 = (middle + 2.0) / source;
    float2 p12 = (middle + w2 / w12) / source;
    float3 sum = 0;
    sum += first.SampleLevel(even, float2(p0.x, p0.y), 0).rgb * w0.x * w0.y;
    sum += first.SampleLevel(even, float2(p12.x, p0.y), 0).rgb * w12.x * w0.y;
    sum += first.SampleLevel(even, float2(p3.x, p0.y), 0).rgb * w3.x * w0.y;
    sum += first.SampleLevel(even, float2(p0.x, p12.y), 0).rgb * w0.x * w12.y;
    sum += first.SampleLevel(even, float2(p12.x, p12.y), 0).rgb * w12.x * w12.y;
    sum += first.SampleLevel(even, float2(p3.x, p12.y), 0).rgb * w3.x * w12.y;
    sum += first.SampleLevel(even, float2(p0.x, p3.y), 0).rgb * w0.x * w3.y;
    sum += first.SampleLevel(even, float2(p12.x, p3.y), 0).rgb * w12.x * w3.y;
    sum += first.SampleLevel(even, float2(p3.x, p3.y), 0).rgb * w3.x * w3.y;
    return sum;
}

float3 resample(float2 uv) {
    float3 sum = 0;
    int2 count = max(int2(taps), 1);
    if (count.x == 1 && count.y == 1) {
        sum = sharp(uv);
    } else {
        float2 across = ddx(uv);
        float2 down = ddy(uv);
        for (int y = 0; y < count.y; y++)
            for (int x = 0; x < count.x; x++)
                sum += first.SampleLevel(even, uv + across * ((x + 0.5) / count.x - 0.5) + down * ((y + 0.5) / count.y - 0.5), 0).rgb;
        sum /= count.x * count.y;
    }
    return sum;
}

float noise(float2 at) {
    return frac(52.9829189 * frac(dot(at, float2(0.06711056, 0.00583715))));
}

float4 fit(Corner corner) : SV_Target {
    return float4(saturate(resample(corner.uv) + (noise(corner.at.xy) - 0.5) / 255.0), 1);
}
