// Outline mode's strokes, each a strip along a curve or a quad around a line,
// see outlines.rs. Solid as far as half its width from the middle, less half
// a pixel, then faded out over a pixel, as Skia's strokes are

cbuffer View : register(b0) {
    // The strokes' units to pixels, and how big the target is in those
    float2 scale;
    float2 offset;
    float2 size;
    // Half a stroke's width in pixels, and how many parts a curve's drawn in
    float half_width;
    float parts;
};

struct Drawn {
    float4 at : SV_Position;
    // How far across it from its middle, and along a line from its middle, in
    // pixels, and half as long as the line is
    noperspective float2 from : FROM;
    nointerpolation float half_length : HALF_LENGTH;
    nointerpolation float4 color : COLOR;
};

float2 on_curve(float2 a, float2 b, float2 c, float2 d, float t) {
    float s = 1 - t;
    return a * (s * s * s) + b * (3 * s * s * t) + c * (3 * s * t * t) + d * (t * t * t);
}

Drawn strokes(float4 first : FIRST, float4 last : LAST, float4 color : COLOR, uint corner : SV_VertexID) {
    float2 a = first.xy * scale + offset, b = first.zw * scale + offset, c = last.xy * scale + offset, d = last.zw * scale + offset;
    float reach = half_width + 0.5;
    float side = (corner & 1) ? 1 : -1;
    float2 at;
    Drawn o;
    // A line's handles are at its ends. It goes past each by half its width,
    // for the corners it's part of, and the rest of its strip is at its end
    if (all(first.xy == first.zw) && all(last.xy == last.zw)) {
        float far = length(d - a);
        float2 along = far > 1e-4 ? (d - a) / far : float2(1, 0);
        float end = (corner >> 1) ? 1 : -1;
        at = (end > 0 ? d : a) + (along * end + float2(-along.y, along.x) * side) * reach;
        o.from = float2(side * reach, end * (far / 2 + reach));
        o.half_length = far / 2;
    } else {
        float t = (corner >> 1) / parts, s = 1 - t;
        float2 way = (b - a) * (s * s) + (c - b) * (2 * s * t) + (d - c) * (t * t);
        // Nowhere, where a handle's at its end
        if (dot(way, way) < 1e-6) way = on_curve(a, b, c, d, min(t + 0.01, 1)) - on_curve(a, b, c, d, max(t - 0.01, 0));
        float far = length(way);
        way = far > 1e-6 ? way / far : float2(1, 0);
        at = on_curve(a, b, c, d, t) + float2(-way.y, way.x) * side * reach;
        o.from = float2(side * reach, 0);
        o.half_length = 1;
    }
    o.at = float4(at / size * float2(2, -2) + float2(-1, 1), 0, 1);
    o.color = color;
    return o;
}

float4 shown(Drawn i) : SV_Target {
    float solid = half_width + 0.5;
    float shown = clamp(solid - abs(i.from.x), 0, min(1, half_width * 2)) * saturate(solid - (abs(i.from.y) - i.half_length)) * i.color.a;
    return float4(i.color.rgb * shown, shown);
}
