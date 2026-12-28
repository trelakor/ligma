# The charts of the `formats` scene: the same few colors in each of the kinds
# of files people bring to Figma, made up here for capture.py to put in the
# page as `CHARTS`
import base64, colorsys, io, struct, zlib
import numpy as np
from PIL import Image

TEXELS = 6  # a side of each color

def colors():
    chart = np.zeros((6 * TEXELS, 8 * TEXELS, 3), np.uint8)
    pure = [(1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 0), (0, 1, 1), (1, 0, 1), (.9, .7, .6), (.35, .25, .2)]
    for y in range(6):
        for x in range(8):
            if y < 4: color = colorsys.hsv_to_rgb(x / 8, [1, .75, .5, .25][y], [1, .9, .8, .6][y])
            else: color = (x / 7,) * 3 if y == 4 else pure[x]
            chart[y * TEXELS:(y + 1) * TEXELS, x * TEXELS:(x + 1) * TEXELS] = [round(value * 255) for value in color]
    return chart

# A profile of colors as a camera or a screen has them, by where its red, green
# and blue are, with sRGB's curve or a plain `gamma`
def profile(primaries, gamma, name):
    fixed = lambda value: struct.pack(">i", round(value * 65536))
    place = lambda at: b"XYZ \0\0\0\0" + b"".join(map(fixed, at))
    if gamma: curve = b"curv\0\0\0\0" + struct.pack(">IH", 1, round(gamma * 256)) + b"\0\0"
    else: curve = b"para\0\0\0\0" + struct.pack(">HH", 3, 0) + b"".join(map(fixed, (2.4, 1 / 1.055, .055 / 1.055, 1 / 12.92, .04045)))
    text = name.encode("utf-16-be")
    named = b"mluc\0\0\0\0" + struct.pack(">II", 1, 12) + b"enUS" + struct.pack(">II", len(text), 28) + text
    named += b"\0" * (-len(named) % 4)
    tags = [(b"desc", named), (b"cprt", named), (b"wtpt", place((.9642, 1, .8249))), *zip((b"rXYZ", b"gXYZ", b"bXYZ"), map(place, primaries)), (b"rTRC", curve), (b"gTRC", curve), (b"bTRC", curve)]
    start, table, data, at = 128 + 4 + 12 * len(tags), struct.pack(">I", len(tags)), b"", {}
    for tag, value in tags:
        if value not in at:
            at[value] = start + len(data)
            data += value
        table += tag + struct.pack(">II", at[value], len(value))
    head = struct.pack(">I", start + len(data)) + b"\0\0\0\0" + struct.pack(">I", 0x04300000) + b"mntrRGB XYZ " + struct.pack(">6H", 2024, 1, 1, 0, 0, 0)
    head += b"acsp" + b"\0" * 28 + b"".join(map(fixed, (.9642, 1, .8249)))
    return head.ljust(128, b"\0") + table + data

P3 = [(.515102, .241182, -.001050), (.291965, .692236, .041882), (.157153, .066582, .784378)]
ADOBE = [(.60974, .31111, .01947), (.20528, .62567, .06087), (.14919, .06322, .74457)]
SRGB = [(.43607, .22249, .01392), (.38515, .71687, .09708), (.14307, .06061, .71410)]

def png(chunks):
    whole = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + b"".join(whole(*chunk) for chunk in chunks)

def plain(chart, bits=8, interlaced=0, more=()):
    height, width, _ = chart.shape
    texels = chart if bits == 8 else (chart.astype(">u2") * 257).astype(">u2")
    passes = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)] if interlaced else [(0, 0, 1, 1)]
    rows = b"".join(b"\0" + row.tobytes() for x, y, across, down in passes for row in texels[y::down, x::across])
    return png([(b"IHDR", struct.pack(">IIBBBBB", width, height, bits, 2, 0, 0, interlaced)), *more, (b"IDAT", zlib.compress(rows, 9)), (b"IEND", b"")])

# Two colors by turns at every texel, many times as big as it's shown, which
# comes out another color by whether it's made smaller or put in sRGB first
def fine():
    chart = np.zeros((768, 1024, 3), np.uint8)
    y, x = np.mgrid[:768, :1024]
    turn = ((x + y) % 2).astype(bool)
    for nth, (one, other) in enumerate([((230, 40, 30), (40, 150, 220)), ((250, 200, 40), (120, 30, 160)), ((30, 170, 80), (240, 90, 150)), ((200, 80, 60), (60, 160, 90))]):
        band = x // 256 == nth
        chart[band & turn] = one
        chart[band & ~turn] = other
    return Image.fromarray(chart)

def made():
    chart = colors()
    image = Image.fromarray(chart)
    p3, adobe, srgb, screen = profile(P3, 0, "Display P3"), profile(ADOBE, 2.19921875, "Adobe RGB (1998)"), profile(SRGB, 0, "sRGB IEC61966-2.1"), profile(P3, 0, "Color LCD")
    few = image.quantize(48)
    fading = np.dstack([chart, np.tile(np.linspace(40, 255, chart.shape[1]).astype(np.uint8), (chart.shape[0], 1))])

    def file(image, kind, **how):
        bytes = io.BytesIO()
        image.save(bytes, kind, **how)
        return bytes.getvalue()

    def photo(image=image, **how):
        return file(image, "JPEG", **{"quality": 95, "subsampling": 0, "optimize": True, **how})

    def turned(by):
        exif = Image.Exif()
        exif[0x112] = by
        return exif.tobytes()

    files = {
        "a PNG": plain(chart),
        "a PNG in Display P3": file(image, "PNG", icc_profile=p3, optimize=True),
        "a PNG of a screen": file(image, "PNG", icc_profile=screen, optimize=True),
        "a PNG in Adobe RGB": file(image, "PNG", icc_profile=adobe, optimize=True),
        "a PNG in sRGB": file(image, "PNG", icc_profile=srgb, optimize=True),
        "a photo": photo(),
        "a photo in Display P3": photo(icc_profile=p3),
        "a photo in Adobe RGB": photo(icc_profile=adobe),
        "a photo on its side": photo(exif=turned(6)),
        "a photo upside down": photo(exif=turned(3)),
        "a photo mirrored": photo(exif=turned(2)),
        "a progressive photo": photo(progressive=True),
        "a gray photo": file(image.convert("L"), "JPEG", quality=95, optimize=True),
        "a photo for print": file(image.convert("CMYK"), "JPEG", quality=95, optimize=True),
        "a photo of half the colors": photo(subsampling=2),
        "a PNG of 16 bits": plain(chart, bits=16),
        "a gray PNG": file(image.convert("L"), "PNG", optimize=True),
        "a PNG of a palette": file(few, "PNG", optimize=True),
        "a palette with a clear color": file(few, "PNG", transparency=few.getpixel((2, 2)), optimize=True),
        "an interlaced PNG": plain(chart, interlaced=1),
        "a PNG with a gamma": plain(chart, more=[(b"gAMA", struct.pack(">I", 100000))]),
        "a see-through PNG in Display P3": file(Image.fromarray(fading), "PNG", icc_profile=p3, optimize=True),
        "a GIF": file(few, "GIF"),
        "a GIF that moves": file(image, "GIF", save_all=True, append_images=[Image.fromarray(255 - chart)], duration=200, loop=0),
        "a PNG on its side": file(image, "PNG", exif=turned(6), optimize=True),
        "a PNG many times bigger, in Display P3": file(fine(), "PNG", icc_profile=p3, optimize=True),
        "a PNG many times bigger": file(fine(), "PNG", optimize=True),
        "a photo many times bigger, in Display P3": photo(fine(), icc_profile=p3),
    }
    return {name: base64.b64encode(bytes).decode() for name, bytes in files.items()}
