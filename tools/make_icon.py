#!/usr/bin/env python3
"""Draws the app's icon: {bm} on a tile of liquid glass.

Writes assets/bobamanager.ico (built into the exe), assets/mark-96.bgra (the
picture the examples use) and docs/icon.png (for the README).

Needs numpy, opencv-python, Pillow, zopfli, and the Geist fonts (SIL OFL):

    npm pack geist && tar xzf geist-*.tgz
    python3 tools/make_icon.py package/dist/fonts/geist-sans

Large sizes are drawn from the font and shrunk. Sizes up to 36 pixels get
letters built to their own pixel grid, so they stay sharp on the taskbar.
"""
import io, pathlib, struct, sys, zlib

import cv2
import numpy as np
import zopfli.zlib
from PIL import Image, ImageDraw, ImageFont

ROOT = pathlib.Path(__file__).resolve().parent.parent
FONTS = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".")
S = 1024                    # everything large is drawn at this size
RADIUS = 0.225              # corner radius, as a share of the side
yy, xx = np.mgrid[0:S, 0:S].astype(np.float32) + 0.5


def rgb(h):
    return np.array([(h >> 16) & 255, (h >> 8) & 255, h & 255], np.float32) / 255


# Brown Sugar, the app's own colours: espresso glass with amber pooled in it.
TOP, BOTTOM, LIGHT, SHADOW = rgb(0x3A2B20), rgb(0x140E0B), rgb(0xFFF1DC), rgb(0x1A0C02)
BLOBS = [  # centre x, y, spread x, y, colour, strength
    (0.22, 1.02, 0.55, 0.42, 0xF0AE58, 0.95),
    (0.93, 0.80, 0.36, 0.44, 0xC9712C, 0.85),
    (0.86, -0.02, 0.42, 0.30, 0x8A6A52, 0.55),
]
TOWARD_LIGHT = np.array([-0.55, -0.83], np.float32) / np.hypot(0.55, 0.83)


def screen(under, amount, colour=1.0):
    return under + (colour - under) * np.clip(amount, 0, 1)[..., None]


def bent(img, dx, dy):
    return cv2.remap(img, (xx - 0.5 + dx).astype(np.float32), (yy - 0.5 + dy).astype(np.float32),
                     cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT)


def rounded_square():
    """Distance outside the tile's edge, and the direction that points out."""
    r = RADIUS * S
    px, py = xx - S / 2, yy - S / 2
    qx, qy = np.abs(px) - (S / 2 - r), np.abs(py) - (S / 2 - r)
    cx, cy = np.maximum(qx, 0), np.maximum(qy, 0)
    n = np.hypot(cx, cy)
    d = n + np.minimum(np.maximum(qx, qy), 0) - r
    nx = np.where(n > 0, cx / np.maximum(n, 1e-6), (qx >= qy).astype(np.float32))
    ny = np.where(n > 0, cy / np.maximum(n, 1e-6), (qy > qx).astype(np.float32))
    return d, (nx * np.sign(px)).astype(np.float32), (ny * np.sign(py)).astype(np.float32)


def tile(detail=1.0, bevel=0.085):
    """The slab of glass without letters, as colour and coverage."""
    down = (yy / S)[..., None]
    back = TOP * (1 - down) + BOTTOM * down
    for cx, cy, rx, ry, colour, strength in BLOBS:
        g = np.exp(-(((xx - cx * S) / (rx * S)) ** 2 + ((yy - cy * S) / (ry * S)) ** 2))
        g = (g * strength)[..., None]
        back = back * (1 - g) + rgb(colour) * g
    back = back.astype(np.float32)

    d, nx, ny = rounded_square()
    depth = -d
    wide = bevel * S
    t = np.clip(depth / wide, 0, 1)
    bend = (1 - t) ** 2.2
    # The curved rim bends what's behind it, each colour a little differently.
    c = np.dstack([bent(back[..., i], -nx * bend * wide * 1.25 * k, -ny * bend * wide * 1.25 * k)
                   for i, k in enumerate((1.00, 1.09, 1.18))]).astype(np.float32)
    facing = nx * TOWARD_LIGHT[0] + ny * TOWARD_LIGHT[1]
    toward, away = np.clip(facing, 0, 1), np.clip(-facing, 0, 1)
    # Light catches the rim: most on the side it comes from, again opposite.
    line = np.exp(-(((depth - 4.5 * detail) / (4.2 * detail)) ** 2))
    c = screen(c, (1 - t) ** 2.6 * (0.04 + 0.34 * toward + 0.20 * away) * 0.95, LIGHT)
    # A shaded band just inside the far rim gives the slab its thickness.
    shade = np.exp(-(((t - 0.55) / 0.24) ** 2)) * np.clip((1 - t) * 3, 0, 1) * away * 0.22
    c = c * (1 - shade[..., None])
    c = screen(c, line * (0.10 + 0.95 * toward ** 1.6 + 0.62 * away ** 2.2) * 0.95, LIGHT)
    sheen = np.clip(1 - np.hypot((xx - S * 0.36) / (S * 0.95), (yy + S * 0.30) / (S * 0.78)), 0, 1)
    c = screen(c, sheen ** 1.5 * 0.34 * t ** 0.5 * 0.55)
    return np.clip(c, 0, 1), np.clip(0.5 - d, 0, 1)


def picture(colour, cover):
    return Image.fromarray((np.dstack([np.clip(colour, 0, 1), cover]) * 255 + 0.5).astype(np.uint8), "RGBA")


# ---------------------------------------------------------- large sizes

def lettering(weight, width, track):
    """{bm} as coverage, `width` of the tile across and centred."""
    font = ImageFont.truetype(str(FONTS / f"Geist-{weight}.ttf"), 900)
    im = Image.new("L", (3600, 1800), 0)
    draw = ImageDraw.Draw(im)
    x = 200.0
    for i, ch in enumerate("{bm}"):
        draw.text((x, 1200), ch, 255, font=font, anchor="ls")
        x += font.getlength(ch) + (track[i] if i < len(track) else 0)
    im = im.crop(im.getbbox())
    w = int(round(width * S * 2))
    h = int(round(im.height * w / im.width))
    full = Image.new("L", (S * 2, S * 2), 0)
    full.paste(im.resize((w, h), Image.LANCZOS), ((S * 2 - w) // 2, (S * 2 - h) // 2))
    return np.asarray(full.resize((S, S), Image.BOX), np.float32) / 255


def large(weight="Bold", width=0.76, track=(-10, 6, -4), detail=1.0):
    c, cover = tile(detail)
    m = lettering(weight, width, track)
    # The letters stand a little above the slab and throw a warm shadow.
    lower = cv2.warpAffine(m, np.float32([[1, 0, 0], [0, 1, 0.020 * S]]), (S, S))
    lower = cv2.GaussianBlur(lower, (0, 0), 0.022 * S)
    c = c * (1 - (lower * 0.55)[..., None] * (1 - SHADOW))
    # A rounded height field lets light slide around the strokes.
    soft = cv2.GaussianBlur(m, (0, 0), 0.010 * S)
    height = np.clip((soft - 0.5) * 2, 0, 1) ** 0.7
    hx = cv2.Sobel(soft, cv2.CV_32F, 1, 0, ksize=3)
    hy = cv2.Sobel(soft, cv2.CV_32F, 0, 1, ksize=3)
    norm = np.hypot(hx, hy) + 1e-6
    lx, ly = -hx / norm, -hy / norm
    facing = lx * TOWARD_LIGHT[0] + ly * TOWARD_LIGHT[1]
    edge = (1 - height) * np.clip(m, 0, 1)
    seen = bent(cv2.GaussianBlur(c, (0, 0), 0.018 * S), -lx * edge * 0.05 * S, -ly * edge * 0.05 * S)
    down = (yy / S)[..., None]
    ink = rgb(0xFFFCF7) * (1 - down) + rgb(0xF3E2C9) * down
    # More of the slab shows through near the edges than in the middle.
    solid = (0.95 - 0.22 * edge ** 1.5)[..., None]
    letter = seen * (1 - solid) + ink * solid
    inside = cv2.distanceTransform((m > 0.5).astype(np.uint8), cv2.DIST_L2, 5)
    inside = cv2.GaussianBlur(inside, (0, 0), 1.6)
    line = np.exp(-(((inside - 3.2 * detail) / (2.6 * detail)) ** 2))
    glint = line * (0.18 + 0.82 * np.clip(facing, 0, 1) ** 1.2 + 0.70 * np.clip(-facing, 0, 1) ** 2)
    letter = screen(letter, glint, LIGHT)
    dim = edge * np.clip(-facing, 0, 1) * 0.20
    letter = letter * (1 - dim[..., None] * (1 - SHADOW))
    return picture(c * (1 - m[..., None]) + letter * m[..., None], cover)


# ---------------------------------------------------------- small sizes

#    left/right: brace x and width; b, m: x and width; w: stem; hw: flat stroke
SMALL = {
    16: dict(left=(1.0, 2.2), right=(13.4, 2.2), braces=(3, 12), brace_w=1.0, b=(4, 3.4), m=(8, 5), w=1, hw=1, asc=4, x=6, base=10),
    20: dict(left=(1.0, 2.8), right=(16.4, 2.8), braces=(5, 15), brace_w=1.2, b=(5, 4.2), m=(10, 5.5), w=1.5, hw=1.1, asc=5, x=7, base=12),
    24: dict(left=(1.3, 3.0), right=(19.7, 3.0), braces=(6, 18), brace_w=1.4, b=(5, 5.3), m=(11, 7.5), w=1.5, hw=1.25, asc=7, x=9, base=15),
    30: dict(left=(1.4, 3.8), right=(25.0, 3.8), braces=(8, 22), brace_w=1.7, b=(7, 6), m=(14, 10), w=2, hw=1.6, asc=10, x=12, base=19),
    32: dict(left=(1.8, 4.0), right=(26.4, 4.0), braces=(9, 23), brace_w=1.8, b=(7, 7), m=(15, 10), w=2, hw=1.75, asc=10, x=12, base=20),
    36: dict(left=(2.2, 4.5), right=(29.3, 4.5), braces=(10, 26), brace_w=2.0, b=(8, 7.8), m=(17, 10.5), w=2.5, hw=2, asc=11, x=14, base=23),
}


def fitted(n, g, k=16):
    """{bm} drawn for one small size, with the upright strokes on whole pixels."""
    im = Image.new("L", (n * k, n * k), 0)
    d = ImageDraw.Draw(im)

    def box(x0, y0, x1, y1):
        return [x0 * k, y0 * k, x1 * k, y1 * k]

    def stroke(points, w):
        points = [(x * k, y * k) for x, y in points]
        d.line(points, 255, int(round(w * k)), joint="curve")
        for x, y in (points[0], points[-1]):
            d.ellipse([x - w * k / 2, y - w * k / 2, x + w * k / 2, y + w * k / 2], fill=255)

    y0, y1 = g["braces"]
    ym, sw = (y0 + y1) / 2, g["brace_w"]
    for (x, bw), mirrored in ((g["left"], False), (g["right"], True)):
        def at(u):
            return x + bw - u if mirrored else x + u
        stroke([(at(bw - sw / 2), y0 + sw / 2), (at(bw * .62), y0 + sw * .7), (at(bw * .52), y0 + sw * 1.5),
                (at(bw * .52), ym - sw * 1.1), (at(bw * .38), ym - sw * .35), (at(sw / 2), ym),
                (at(bw * .38), ym + sw * .35), (at(bw * .52), ym + sw * 1.1), (at(bw * .52), y1 - sw * 1.5),
                (at(bw * .62), y1 - sw * .7), (at(bw - sw / 2), y1 - sw / 2)], sw)
    w, hw, asc, xt, base = g["w"], g["hw"], g["asc"], g["x"], g["base"]
    x, bw = g["b"]
    d.ellipse(box(x, xt, x + bw, base), fill=255)
    d.rectangle(box(x, asc, x + w, base), fill=255)
    d.ellipse(box(x + w, xt + hw, x + bw - w, base - hw), fill=0)
    x, mw = g["m"]
    step = (mw - w) / 2
    for i in (0, 1):
        left, right = x + i * step, x + i * step + step + w
        r = (right - left) / 2
        d.pieslice(box(left, xt, right, xt + 2 * r), 180, 360, fill=255)
        d.rectangle(box(left, xt + r, right, base), fill=255)
    for i in (0, 1):
        left, right = x + i * step + w, x + (i + 1) * step
        r = (right - left) / 2
        d.pieslice(box(left, xt + hw, right, xt + hw + 2 * r), 180, 360, fill=0)
        d.rectangle(box(left, xt + hw + r, right, base), fill=0)
    d.rectangle(box(x, xt + hw * .4, x + w, base), fill=255)
    return np.asarray(im.resize((n, n), Image.BOX), np.float32) / 255


def small(n, plate):
    a = np.asarray(plate.resize((n, n), Image.BOX), np.float32) / 255
    c, cover = a[..., :3], a[..., 3]
    m = fitted(n, SMALL[n])
    lower = cv2.warpAffine(m, np.float32([[1, 0, 0], [0, 1, max(n / 36, 0.6)]]), (n, n))
    c = c * (1 - 0.55 * cv2.GaussianBlur(lower, (0, 0), n / 48)[..., None])
    down = (np.mgrid[0:n, 0:n][0].astype(np.float32) / n)[..., None]
    ink = rgb(0xFFFCF6) * (1 - down) + rgb(0xF6E7D0) * down
    return picture(c * (1 - m[..., None]) + ink * m[..., None], cover)


# ---------------------------------------------------------- writing it out

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def png(img):
    """The smallest lossless PNG of a picture: every row filter is tried."""
    img = img.convert("RGBA")
    a = np.asarray(img).copy()
    a[a[..., 3] == 0] = 0                       # unseen pixels need no colour
    h, w = a.shape[:2]
    cur = a.reshape(h, w * 4).astype(np.int16)
    left = np.zeros_like(cur)
    left[:, 4:] = cur[:, :-4]
    up = np.zeros_like(cur)
    up[1:] = cur[:-1]
    upleft = np.zeros_like(cur)
    upleft[1:, 4:] = cur[:-1, :-4]
    p = left + up - upleft
    pa, pb, pc = np.abs(p - left), np.abs(p - up), np.abs(p - upleft)
    paeth = np.where((pa <= pb) & (pa <= pc), left, np.where(pb <= pc, up, upleft))
    rows = np.stack([(cur - guess) & 255 for guess in (0, left, up, (left + up) // 2, paeth)]).astype(np.uint8)
    cost = np.minimum(rows, 256 - rows.astype(np.int16)).sum(axis=2)

    def stream(pick):
        return b"".join(bytes([f]) + rows[f, y].tobytes() for y, f in enumerate(pick))

    tries = [stream(cost.argmin(axis=0))] + [stream([f] * h) for f in range(5)]
    data = min((zopfli.zlib.compress(t, numiterations=40) for t in tries), key=len)
    head = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", data) + chunk(b"IEND", b"")
    assert np.array_equal(np.asarray(Image.open(io.BytesIO(out)).convert("RGBA")), a)
    return out


def ico(pictures):
    at = 6 + 16 * len(pictures)
    head, body = struct.pack("<HHH", 0, 1, len(pictures)), b""
    for size, data in pictures:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), at + len(body))
        body += data
    return head + body


def main():
    if not (FONTS / "Geist-Bold.ttf").exists():
        sys.exit(__doc__)
    master = large()
    plate = picture(*tile(detail=2.4, bevel=0.10))
    sizes = {n: small(n, plate) for n in SMALL}
    for n, how in ((40, dict(weight="Black", width=0.85, track=(-24, 0, -18), detail=1.9)),
                   (48, dict(weight="Black", width=0.83, track=(-18, 2, -12), detail=1.7)),
                   (60, dict(weight="Bold", width=0.81, track=(-16, 3, -10), detail=1.5)),
                   (64, dict(weight="Bold", width=0.80, track=(-14, 4, -8), detail=1.4))):
        sizes[n] = large(**how).resize((n, n), Image.BOX)
    sizes[256] = master.resize((256, 256), Image.BOX)
    data = ico([(n, png(sizes[n])) for n in sorted(sizes)])
    (ROOT / "assets/bobamanager.ico").write_bytes(data)
    mark = large(weight="Black", width=0.82, track=(-18, 2, -12), detail=1.7).resize((96, 96), Image.BOX)
    r, g, b, a = mark.split()
    (ROOT / "assets/mark-96.bgra").write_bytes(Image.merge("RGBA", (b, g, r, a)).tobytes())
    (ROOT / "docs").mkdir(exist_ok=True)
    (ROOT / "docs/icon.png").write_bytes(png(master.resize((512, 512), Image.LANCZOS)))
    print("icon:", len(data), "bytes,", len(sizes), "sizes")


main()
