# Writes the brushes test scene, whose brushes are made up here, as those
# there are to record are Figma's own pictures.
#
#     python scripts/visual/brushes.py
#
# On the left are strokes of stamps scattered along them as Figma sends them, a
# shape and where each stamp of it is. On the right the same as one shape, laid
# out here, which they're to look like.
import hashlib, math, os, random, struct, zipfile, zlib

DATA = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../src-tauri/tests/visual")
SCHEMA = "0cad4b32"
APART = 200
PRIMITIVES = ["bool", "byte", "int", "uint", "float", "string", "int64", "uint64"]

def schema(data):
    # Its kinds by name: what each is, and its fields as (name, type, whether
    # there are many, number)
    at, kinds = 0, []

    def number():
        nonlocal at
        value = shift = 0
        while True:
            byte = data[at]
            at += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128: return value

    def text():
        nonlocal at
        end = data.index(0, at)
        value, at = data[at:end].decode(), end + 1
        return value

    def byte():
        nonlocal at
        at += 1
        return data[at - 1]

    for _ in range(number()):
        name, kind, fields = text(), byte(), []
        for _ in range(number()):
            field, of = text(), number()
            fields.append((field, ~(of >> 1) if of & 1 else of >> 1, byte() & 1, number()))
        kinds.append((name, ["enum", "struct", "message"][kind], fields))
    named = lambda of: PRIMITIVES[~of] if of < 0 else kinds[of][0]
    return {name: (kind, [(field, kind != "enum" and named(of), many, number) for field, of, many, number in fields]) for name, kind, fields in kinds}

def varint(value):
    out = bytearray()
    while value > 127:
        out.append(value & 127 | 128)
        value >>= 7
    return bytes(out + bytes([value]))

def encoded(kinds, kind, value):
    if kind == "float":
        bits = struct.unpack("<I", struct.pack("<f", value))[0]
        # Its exponent first, so one of 0 takes a byte
        bits = (bits >> 23 | bits << 9) & 0xFFFFFFFF
        return struct.pack("<I", bits) if bits & 255 else b"\0"
    if kind in ("bool", "byte"): return bytes([value])
    if kind == "int": return varint(value << 1 if value >= 0 else ~(value << 1))
    if kind in ("uint", "int64", "uint64"): return varint(value)
    if kind == "string": return value.encode() + b"\0"
    is_a, fields = kinds[kind]
    if is_a == "enum": return varint(next(number for name, _, _, number in fields if name == value))
    out = b""
    for name, of, many, number in fields:
        if is_a == "message":
            if name not in value: continue
            out += varint(number)
        it = value[name]
        if not many: out += encoded(kinds, of, it)
        elif of == "byte": out += varint(len(it)) + bytes(it)
        else: out += varint(len(it)) + b"".join(encoded(kinds, of, one) for one in it)
    return out + (b"\0" if is_a == "message" else b"")

def matrix(a, b, c, d, e, f):
    return {"m00": a, "m01": b, "m02": c, "m10": d, "m11": e, "m12": f}

def path(contours):
    commands = b""
    for contour in contours:
        for index, point in enumerate(contour): commands += struct.pack("<B2f", 2 if index else 1, *point)
        commands += b"\0"
    return {"windingRule": "NONZERO", "commands": commands, "contentHash": zlib.crc32(commands)}

def specks(count, size, seed):
    # A round stamp 400 wide of so many triangles
    rng, out = random.Random(seed), []
    for _ in range(count):
        turn, far = rng.uniform(0, math.tau), 200 * math.sqrt(rng.random())
        x, y, way = far * math.cos(turn), far * math.sin(turn), rng.uniform(0, math.tau)
        out.append([(x + size * math.cos(way + third), y + size * math.sin(way + third)) for third in (0, 2.1, 4.2)])
    return out

def wave(stamps, wide):
    # Where stamps so wide go along a wave 150 long, each turned some more
    out = []
    for index in range(stamps):
        t, turn = index / (stamps - 1), index * 0.7
        c, s = math.cos(turn) * wide / 400, math.sin(turn) * wide / 400
        out.append(matrix(c, -s, 150 * t, s, c, 20 + 16 * math.sin(t * 6.5)))
    return out

def color(r, g, b, a=1.0):
    return {"r": r, "g": g, "b": b, "a": a}

def solid(r, g, b, opacity=1.0, mode="NORMAL"):
    return {"type": "SOLID", "blendMode": mode, "opacity": opacity, "color": color(r, g, b)}

def gradient(kind):
    stops = [{"color": of, "position": at} for of, at in [(color(1, 0.3, 0.2), 0.0), (color(1, 0.8, 0.2), 0.35), (color(0.2, 0.7, 0.5), 0.65), (color(0.25, 0.3, 0.95), 1.0)]]
    return {"type": "GRADIENT_" + kind, "blendMode": "NORMAL", "opacity": 1.0, "transform": matrix(1, 0, 0, 0, 1, 0), "gradient": {"type": "CLAMP", "stops": stops},
            "interpolationColorSpace": "DEFAULT", "interpolationHueMethod": "INCREASING", "gradientColorProfile": "SRGB"}

def picture(wide, high):
    # Squares, as a PNG
    rows = b"".join(b"\0" + b"".join(bytes([255 * (x // 10) * 10 // wide, 90 + 130 * ((x // 10 + y // 10) % 2), 255 - 255 * y // high]) for x in range(wide)) for y in range(high))
    part = lambda name, data: struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">2I5B", wide, high, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows, 9)) + part(b"IEND", b"")

def image(data, wide, high):
    key = {"hash": hashlib.sha1(data).digest()}
    return {"type": "IMAGE", "blendMode": "NORMAL", "opacity": 1.0, "transform": matrix(1, 0, 0, 0, 1, 0), "thumbnail": key, "image": key, "imageScaleMode": "STRETCH",
            "imageRotationDeg": 0.0, "imageScalingFactor": 1.0, "originalImageWidth": wide, "originalImageHeight": high, "colorspaceConversion": "NO_CONVERSION"}

def main():
    paths, resources, shown = [], [], []
    ids = iter(range(100, 1000))
    png = picture(150, 40)

    def placed(shape):
        if shape not in paths: paths.append(shape)
        return paths.index(shape)

    def drawn(op, x, y, more):
        resources.append({"node": {"op": op, "transform": matrix(1, 0, x, 0, 1, y), "paintSize": {"x": 150.0, "y": 40.0}, "nodeId": next(ids), **more}})
        shown.append(resources[-1]["node"]["nodeId"])

    fine, coarse = specks(320, 6, 1), specks(120, 16, 2)
    strokes = [
        (fine, wave(11, 14), solid(0.15, 0.3, 0.7)),
        # Each speck of these under a tenth of a pixel
        (fine, wave(48, 4), solid(0.1, 0.1, 0.1)),
        (coarse, wave(11, 14), gradient("LINEAR")),
        (coarse, wave(11, 14), gradient("RADIAL")),
        (coarse, wave(11, 14), gradient("DIAMOND")),
        (coarse, wave(11, 14), image(png, 150, 40)),
        (coarse, wave(11, 14), solid(0.8, 0.1, 0.3, 0.7)),
        (coarse, wave(11, 14), solid(0.8, 0.5, 0.3, 1.0, "MULTIPLY")),
    ]
    for row, (stamp, places, paint) in enumerate(strokes):
        x, y = 20, 16 + row * 60
        resources.append({"paint": paint})
        if row == len(strokes) - 1:
            resources.append({"paint": solid(0.6, 0.8, 0.9)})
            under = placed(path([[(0, 0), (150, 0), (150, 40), (0, 40)]]))
            for beside in (0, APART): drawn("FILL", x + beside, y, {"geometry": {"pathIndex": under, "paintIndices": [row + 1]}})
        drawn("SCATTER_BRUSH_FILL", x, y, {"fillGeometries": [{"pathIndex": placed(path(stamp)), "paintIndices": [row]}], "instanceTransforms": places})
        # Those that show through each other one by one, as they do in stamps
        apart = paint["opacity"] < 1 or paint["blendMode"] != "NORMAL"
        moved = [[[(m["m00"] * px + m["m01"] * py + m["m02"], m["m10"] * px + m["m11"] * py + m["m12"]) for px, py in contour] for contour in stamp] for m in places]
        for contours in moved if apart else [sum(moved, [])]:
            drawn("FILL", x + APART, y, {"geometry": {"pathIndex": placed(path(contours)), "paintIndices": [row]}})
    resources.append({"node": {"op": "GROUP", "childIndices": shown, "nodeId": next(ids)}})
    with open(os.path.join(DATA, "schemas", SCHEMA + ".bkiwi"), "rb") as f: kinds = schema(f.read())
    header = ('{"session":"visual","seq":1,"mode":0,"root":%d,"released":[],"ox":0,"oy":0,"scale":1,"dpr":1.2,"bg":[0.93,0.93,0.95,1],"checker":3,"grid":true,"preview":0,"outline":-1,'
              '"cx":0,"cy":0,"cw":400,"ch":500,"visible":true,"at":0,"ui":0}' % resources[-1]["node"]["nodeId"]).encode()
    body = struct.pack("<I", len(header)) + header + encoded(kinds, "Resources", {"paths": paths, "resources": resources})
    with zipfile.ZipFile(os.path.join(DATA, "scenes/brushes.zip"), "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name, data in [("meta.json", b'{"schema": "%s"}' % SCHEMA.encode()), ("frames", struct.pack("<I", len(body)) + body), ("images/" + hashlib.sha1(png).hexdigest(), png)]:
            z.writestr(zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)

if __name__ == "__main__": main()
