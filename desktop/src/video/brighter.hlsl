static const int2 SPOTS = int2(48, 27);
static const float MOVED = 0.03;
static const float TELLING = 8;

float4 plain(Corner corner) : SV_Target {
    float3 code = first.Load(int3(corner.at.xy, 0)).rgb;
    return float4(saturate(code + (noise(corner.at.xy) - 0.5) / 255.0), 1);
}

float4 compare(Corner corner) : SV_Target {
    int2 size;
    first.GetDimensions(size.x, size.y);
    float moved = 0;
    float telling = 0;
    for (int y = 0; y < SPOTS.y; y++)
        for (int x = 0; x < SPOTS.x; x++) {
            int3 at = int3((int2(x, y) * 2 + 1) * size / (SPOTS * 2), 0);
            float3 before = second.Load(at).rgb;
            float3 away = abs(first.Load(at).rgb - before);
            float top = highest(before);
            moved += highest(away) > MOVED ? 1 : 0;
            telling += top > 0.55 || (top > 0.03 && top < 0.2) ? 1 : 0;
        }
    return moved > 0 ? 1 : telling >= TELLING ? 0 : 0.5;
}

float4 lift(Corner corner) : SV_Target {
    int3 at = int3(corner.at.xy, 0);
    if (third.Load(int3(0, 0, 0)).r < 0.25)
        return float4(second.Load(at).rgb, 1);
    return float4(to_page(from_pq(first.Load(at).rgb)), 1);
}
