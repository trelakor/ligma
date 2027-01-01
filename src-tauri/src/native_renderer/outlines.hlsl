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
    // The least of a style's lowest 16 bits that's drawn, but 0
    uint narrowest;
    // How long dashes and what's between them are, in pixels, and both of
    // those of strokes' outlines
    float dash;
    float gap;
    float dots;
    // A byte a channel, from red up
    uint4 colors[4];
};

struct Drawn {
    float4 at : SV_Position;
    // How far across it from its middle, and along a line from its middle, in
    // pixels, and half as long as the line is
    noperspective float2 from : FROM;
    nointerpolation float half_length : HALF_LENGTH;
    // How long its dashes are and how far from one to the next, or 0, and how
    // far along them it is, in pixels
    nointerpolation float2 dashes : DASHES;
    noperspective float along : ALONG;
    nointerpolation float4 color : COLOR;
};

float2 on_curve(float2 a, float2 b, float2 c, float2 d, float t) {
    float s = 1 - t;
    return a * (s * s * s) + b * (3 * s * s * t) + c * (3 * s * t * t) + d * (t * t * t);
}

// From a point, with those after it: to the next by a line, or to the third
// by a curve with the two between as its handles. 4 is a line in dashes
Drawn strokes(float2 first : AT0, float2 second : AT1, float2 third : AT2, float2 fourth : AT3, uint style : STYLE, uint corner : SV_VertexID) {
    Drawn o;
    uint kind = style >> 24, width = style & 0xffff;
    if (kind == 0 || (width != 0 && width < narrowest)) {
        o = (Drawn)0;
        // Out of view, as any part of it is
        o.at = float4(-2, -2, 0, 1);
        return o;
    }
    bool is_line = kind != 2;
    o.dashes = kind == 4 ? float2(dash, dash + gap) : width != 0 ? float2(dots, dots * 2) : 0;
    float2 a = first * scale + offset, b = second * scale + offset, c = third * scale + offset, d = fourth * scale + offset;
    if (is_line) d = b;
    float reach = half_width + 0.5;
    float side = (corner & 1) ? 1 : -1;
    float2 at;
    // A line goes past its ends by half its width, for the corners it's part
    // of, and the rest of its strip is at its end
    if (is_line) {
        float far = length(d - a);
        float2 along = far > 1e-4 ? (d - a) / far : float2(1, 0);
        float end = (corner >> 1) ? 1 : -1;
        at = (end > 0 ? d : a) + (along * end + float2(-along.y, along.x) * side) * reach;
        o.from = float2(side * reach, end * (far / 2 + reach));
        o.half_length = far / 2;
        o.along = o.from.y + o.half_length;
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
        // Nearly as long as it is, between its ends' distance and its handles'
        o.along = t * (length(d - a) + length(b - a) + length(c - b) + length(d - c)) / 2;
    }
    o.at = float4(at / size * float2(2, -2) + float2(-1, 1), 0, 1);
    uint color = (style >> 16) & 15;
    o.color = float4((colors[color / 4][color % 4] >> uint4(0, 8, 16, 24)) & 0xff) / 255;
    return o;
}

// How much of what's before `at` is in dashes
float dashed(float at, float2 dashes) {
    return floor(at / dashes.y) * dashes.x + min(at - floor(at / dashes.y) * dashes.y, dashes.x);
}

float4 shown(Drawn i) : SV_Target {
    float solid = half_width + 0.5;
    float shown = clamp(solid - abs(i.from.x), 0, min(1, half_width * 2)) * saturate(solid - (abs(i.from.y) - i.half_length)) * i.color.a;
    // As much of the pixel as is in dashes, which can be many
    if (i.dashes.y > 0) shown *= dashed(i.along + 0.5, i.dashes) - dashed(i.along - 0.5, i.dashes);
    return float4(i.color.rgb * shown, shown);
}
