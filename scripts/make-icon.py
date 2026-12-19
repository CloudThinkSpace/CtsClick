#!/usr/bin/env python3
"""Generate CtsClick's app icon (.icns).

Concept: a macOS-style rounded square with a blue → indigo gradient, a white
context-menu card and a pointer clicking it — the product's core gesture.

Shape-only (no text), so it needs no font and reads at every size.

Usage:
    python3 scripts/make-icon.py                 # writes bundle/AppIcon.icns
    python3 scripts/make-icon.py --png           # also dumps a 1024 PNG preview
    python3 scripts/make-icon.py --size 1024      # set master resolution
    python3 scripts/make-icon.py --symbol cursorarrow.click.2
        # use an SF Symbol (the menu-bar icon) instead of the drawn pointer
"""

import argparse
import os
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw, ImageFilter

# --- palette -----------------------------------------------------------------

GRAD_TOP_LEFT = (72, 148, 255)        # #4894FF
GRAD_BOTTOM_RIGHT = (129, 96, 255)     # #8160FF
WHITE = (255, 255, 255)
ROW_MUTED = (206, 212, 226)          # #CED4E2
DOT_MUTED = (228, 232, 241)          # #E4E8F1
ACCENT = (0, 122, 255)               # #007AFF
CARD_SHADOW = (20, 30, 70, 150)
POINTER_EDGE = (56, 70, 100)

# Icons are drawn at a fixed supersample size, then downscaled, so that the
# geometry (which is expressed in fractions of the canvas) is identical at
# every output size.
CANVAS = 2048


def diagonal_gradient(size):
    """A diagonal linear gradient between the two brand colours.

    Implemented with integer arithmetic — no numpy needed.
    """
    xs = [i / (size - 1) for i in range(size)]
    rows = []
    for y in range(size):
        ty = y / (size - 1)
        row = bytearray()
        for tx in xs:
            t = (tx + ty) / 2.0
            r = int(GRAD_TOP_LEFT[0] * (1 - t) + GRAD_BOTTOM_RIGHT[0] * t)
            g = int(GRAD_TOP_LEFT[1] * (1 - t) + GRAD_BOTTOM_RIGHT[1] * t)
            b = int(GRAD_TOP_LEFT[2] * (1 - t) + GRAD_BOTTOM_RIGHT[2] * t)
            row += bytes((r, g, b))
        rows.append(bytes(row))
    img = Image.new("RGB", (size, size))
    img.putdata(
        [tuple(rows[y][x * 3:x * 3 + 3]) for y in range(size) for x in range(size)]
    )
    return img


def squircle_mask(size, inset, radius_ratio):
    """Anti-aliased rounded-square mask; 1.0 = fully inside the shape."""
    side = size - 2 * inset
    r = side * radius_ratio
    box = (inset, size - inset - side, inset + side, size - inset)

    scale = 2  # draw bigger, then smooth
    big = Image.new("L", (size * scale, size * scale), 0)
    ImageDraw.Draw(big).rounded_rectangle(
        tuple(v * scale for v in box), radius=r * scale, fill=255
    )
    return big.resize((size, size), Image.LANCZOS)


def draw_content(size, mask):
    """The white menu card, its rows and the clicking pointer."""
    s = size
    card_w, card_h = int(s * 0.545), int(s * 0.40)
    cx, cy = int(s * 0.115), int(s * 0.10)
    card_r = int(s * 0.042)

    layer = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)

    # Card shadow.
    shadow = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    off = int(s * 0.012)
    ImageDraw.Draw(shadow).rounded_rectangle(
        (cx + off * 0.4, cy + off, cx + card_w + off * 0.4, cy + card_h + off),
        radius=card_r,
        fill=CARD_SHADOW,
    )
    layer.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(s * 0.016)))

    # Card body.
    d.rounded_rectangle((cx, cy, cx + card_w, cy + card_h), radius=card_r, fill=WHITE)

    # Rows.
    pad = int(card_w * 0.055)
    row_h = int(card_h * 0.165)
    gap = int(card_h * 0.052)
    top = cy + int(card_h * 0.135)

    for i in range(4):
        y = top + i * (row_h + gap)
        highlighted = i == 0
        fill = ACCENT if highlighted else ROW_MUTED
        muted = WHITE if highlighted else DOT_MUTED
        d.rounded_rectangle(
            (cx + pad, y, cx + card_w - pad, y + row_h),
            radius=int(row_h * 0.34),
            fill=fill,
        )

        dot = int(row_h * 0.30)
        dcx = cx + pad + int(row_h * 0.42)
        dcy = y + row_h // 2
        d.ellipse((dcx - dot, dcy - dot, dcx + dot, dcy + dot), fill=muted)

        bar_h = int(row_h * 0.19)
        bx0 = cx + pad + int(row_h * 0.95)
        bx1 = cx + card_w - pad - int(row_h * (0.72 if i % 2 else 1.05))
        d.rounded_rectangle(
            (bx0, dcy - bar_h // 2, bx1, dcy + bar_h // 2),
            radius=bar_h // 2,
            fill=muted,
        )

    # Pointer: a classic macOS cursor, tip at the upper-left of its own bbox,
    # sitting on the card's lower-right corner as if it just clicked.
    # These are the canonical X11/Mac arrow proportions (no tail crossing, so
    # the polygon never self-intersects and fills correctly).
    arrow = [
        (0.000, 0.000),   # tip
        (0.000, 0.707),   # down the left edge
        (0.177, 0.530),   # notch in
        (0.265, 0.745),   # tail out
        (0.333, 0.715),   # tail bottom
        (0.245, 0.500),   # back up
        (0.442, 0.500),   # right point
    ]
    k = s * 0.205
    ox, oy = cx + card_w - int(s * 0.010), cy + card_h - int(s * 0.045)
    pts = [(ox + x * k, oy + y * k) for x, y in arrow]

    pshadow = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(pshadow).polygon(pts, fill=(20, 30, 70, 110))
    layer.alpha_composite(pshadow.filter(ImageFilter.GaussianBlur(s * 0.010)))

    d.polygon(pts, fill=WHITE)
    lw = max(2, int(s * 0.0060))
    d.line([pts[6], pts[0]], fill=POINTER_EDGE, width=lw)  # upper edge
    d.line([pts[0], pts[1]], fill=POINTER_EDGE, width=lw)  # left edge

    # Click sparkles at the tip, radiating up and to the left.
    for x1, y1, x2, y2 in [
        (0.10, -0.26, 0.30, -0.66),
        (-0.14, 0.00, -0.50, 0.06),
        (-0.02, -0.24, 0.04, -0.62),
    ]:
        d.line(
            [(ox + x1 * k, oy + y1 * k), (ox + x2 * k, oy + y2 * k)],
            fill=(255, 255, 255, 235),
            width=max(3, int(s * 0.0075)),
            joint="curve",
        )

    out = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    out.paste(layer, (0, 0), mask)
    return out


def symbol_glyph(name, canvas):
    """Render an SF Symbol to a white RGBA image at `canvas` px.

    Uses scripts/render-symbol.swift, so the icon matches the menu-bar icon
    exactly. Returns None if rendering fails.
    """
    import subprocess
    import tempfile

    script = os.path.join(
        os.path.dirname(os.path.abspath(__file__)), "render-symbol.swift"
    )
    with tempfile.TemporaryDirectory() as tmp:
        out = os.path.join(tmp, "symbol.png")
        try:
            subprocess.run(
                ["swift", script, name, out, str(canvas), "255,255,255"],
                check=True,
                capture_output=True,
            )
        except (subprocess.CalledProcessError, FileNotFoundError) as e:
            print(f"warning: could not render symbol {name}: {e}", file=sys.stderr)
            return None
        glyph = Image.open(out).convert("RGBA")
    # render-symbol.swift may overshoot on Retina; normalise to `canvas`.
    if glyph.size != (canvas, canvas):
        glyph = glyph.resize((canvas, canvas), Image.LANCZOS)
    return glyph


def make_icon(size=1024, symbol=None):
    if symbol:
        return make_symbol_icon(size, symbol)
    grad = diagonal_gradient(CANVAS)
    mask = squircle_mask(CANVAS, inset=int(CANVAS * 0.085), radius_ratio=0.224)

    icon = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    icon.paste(grad, (0, 0), mask)
    icon.alpha_composite(draw_content(CANVAS, mask))
    return icon.resize((size, size), Image.LANCZOS)


def make_symbol_icon(size, symbol):
    """A rounded square in the brand gradient with the SF Symbol centred."""
    grad = diagonal_gradient(CANVAS)
    mask = squircle_mask(CANVAS, inset=int(CANVAS * 0.085), radius_ratio=0.224)

    icon = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    icon.paste(grad, (0, 0), mask)

    glyph = symbol_glyph(symbol, CANVAS)
    if glyph is None:
        return icon.resize((size, size), Image.LANCZOS)

    # Scale the glyph so it fills ~58% of the squircle, centred.
    side = int(CANVAS * 0.58)
    glyph = glyph.crop(glyph.getbbox() or (0, 0, CANVAS, CANVAS))
    ratio = side / max(glyph.size)
    glyph = glyph.resize(
        (max(1, round(glyph.width * ratio)), max(1, round(glyph.height * ratio))),
        Image.LANCZOS,
    )
    layer = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    layer.paste(
        glyph,
        ((CANVAS - glyph.width) // 2, (CANVAS - glyph.height) // 2),
        glyph,
    )
    # Soft shadow under the glyph so it reads on the gradient.
    shadow = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    off = int(CANVAS * 0.012)
    shadow.paste(
        Image.new("RGBA", glyph.size, (20, 30, 70, 120)),
        ((CANVAS - glyph.width) // 2, (CANVAS - glyph.height) // 2 + off),
        glyph,
    )
    icon.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(CANVAS * 0.012)))
    icon.alpha_composite(layer)
    return icon.resize((size, size), Image.LANCZOS)


def build_icns(icon, out_path):
    """Assemble the sizes macOS expects and hand them to `iconutil`."""
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "AppIcon.iconset")
        os.makedirs(iconset)

        # (pixel size, macos filename) — standard .iconset layout.
        sizes = [
            (16, "icon_16x16.png"),
            (32, "icon_16x16@2x.png"),
            (32, "icon_32x32.png"),
            (64, "icon_32x32@2x.png"),
            (128, "icon_128x128.png"),
            (256, "icon_128x128@2x.png"),
            (256, "icon_256x256.png"),
            (512, "icon_256x256@2x.png"),
            (512, "icon_512x512.png"),
            (1024, "icon_512x512@2x.png"),
        ]
        for px, name in sizes:
            icon.resize((px, px), Image.LANCZOS).save(os.path.join(iconset, name))

        subprocess.run(["iconutil", "-c", "icns", "-o", out_path, iconset], check=True)
    return out_path


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    ap = argparse.ArgumentParser()
    ap.add_argument("--icns", default=os.path.join(root, "bundle", "AppIcon.icns"))
    ap.add_argument("--png", action="store_true", help="also save a 1024 PNG preview")
    ap.add_argument("--size", type=int, default=1024, help="master resolution")
    ap.add_argument(
        "--symbol",
        default=None,
        help="SF Symbol name to use as the glyph (default: drawn pointer)",
    )
    args = ap.parse_args()

    icon = make_icon(args.size, symbol=args.symbol)

    if args.png:
        preview = args.icns.replace(".icns", "-preview1024.png")
        icon.resize((1024, 1024), Image.LANCZOS).save(preview)
        print(f"preview: {preview}")

    build_icns(icon, args.icns)
    print(f"icns: {args.icns}")


if __name__ == "__main__":
    sys.exit(main())
