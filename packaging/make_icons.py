"""Genera los iconos de Kyfa a partir de la geometria del logo.

Uso (desde la raiz del repo):  python packaging/make_icons.py
Requiere Pillow (pip install pillow). Escribe en assets/:
  kyfa.svg        icono (Linux, .desktop)
  kyfa-mark.svg   solo el simbolo (barras + K)
  kyfa.png        icono 512x512
  kyfa.ico        icono del .exe de Windows (16..256)
  kyfa-64.rgba    icono de la ventana (RGBA crudo 64x64, lo incluye main.rs)

La misma geometria esta en src/ui/widgets.rs (fn logo): si cambias una, cambia la otra.
"""
from PIL import Image, ImageDraw
import os

# --- Geometria del simbolo, en unidades de su alto (alto = 1, ancho = W) ---
W = 1.227
BAR_W = 0.12
BARS = [  # (centro x, y arriba, y abajo)
    (0.060, 0.335, 0.661),
    (0.285, 0.172, 0.824),
    (0.502, 0.000, 1.000),
]
K = [(0.648, 0.335), (0.940, 0.039), (1.227, 0.039), (0.841, 0.494),
     (1.227, 0.944), (0.948, 0.944), (0.648, 0.644)]

BAR_MID = (0x6C, 0x5F, 0xF8)
BAR_END = (0xAB, 0xA3, 0xFE)
K_COLOR = (0xE8, 0xE6, 0xFD)
BG_TOP = (0x22, 0x1E, 0x40)
BG_BOT = (0x0B, 0x0C, 0x17)
BORDER_TOP = (0x8E, 0x80, 0xFF)
BORDER_BOT = (0x3A, 0x34, 0x6A)

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
OUT = os.path.join(ROOT, "assets")


def lerp(a, b, t):
    return tuple(int(round(x + (y - x) * t)) for x, y in zip(a, b))


def vgrad(size, top, bot):
    w, h = size
    g = Image.new("RGBA", size)
    d = ImageDraw.Draw(g)
    for y in range(h):
        d.line([(0, y), (w, y)], fill=lerp(top, bot, y / max(h - 1, 1)) + (255,))
    return g


def bar_gradient(h):
    """Barra: clara en las puntas, mas intensa al centro."""
    g = Image.new("RGBA", (1, h))
    for y in range(h):
        t = abs(y / max(h - 1, 1) - 0.5) * 2  # 0 centro, 1 puntas
        g.putpixel((0, y), lerp(BAR_MID, BAR_END, t ** 1.6) + (255,))
    return g


def draw_mark(img, x0, y0, unit):
    """Dibuja el simbolo con su esquina superior izquierda en (x0, y0)."""
    for cx, top, bot in BARS:
        l, r = x0 + (cx - BAR_W / 2) * unit, x0 + (cx + BAR_W / 2) * unit
        t, b = y0 + top * unit, y0 + bot * unit
        h = int(round(b - t))
        grad = bar_gradient(h).resize((int(round(r - l)), h))
        mask = Image.new("L", grad.size, 0)
        ImageDraw.Draw(mask).rounded_rectangle([0, 0, grad.size[0] - 1, h - 1], radius=grad.size[0] / 2, fill=255)
        img.paste(grad, (int(round(l)), int(round(t))), mask)
    d = ImageDraw.Draw(img)
    d.polygon([(x0 + x * unit, y0 + y * unit) for x, y in K], fill=K_COLOR + (255,))


def render_icon(size):
    s = 4  # supersampling
    n = size * s
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    radius = n * 0.235
    inset = n * 0.02
    box = [inset, inset, n - inset, n - inset]
    # Borde (degradado) y fondo.
    border = vgrad((n, n), BORDER_TOP, BORDER_BOT)
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius=radius, fill=255)
    img.paste(border, (0, 0), mask)
    bw = max(n * 0.009, s * 1.0)
    inner = [box[0] + bw, box[1] + bw, box[2] - bw, box[3] - bw]
    bg = vgrad((n, n), BG_TOP, BG_BOT)
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle(inner, radius=radius - bw, fill=255)
    img.paste(bg, (0, 0), mask)
    # Simbolo centrado (ocupa ~60% del ancho).
    unit = n * 0.56 / W
    draw_mark(img, (n - W * unit) / 2, (n - unit) / 2, unit)
    return img.resize((size, size), Image.LANCZOS)


def svg_mark(unit=100.0, ox=0.0, oy=0.0, ident=""):
    parts = [
        f'<linearGradient id="bar{ident}" x1="0" y1="0" x2="0" y2="1">'
        f'<stop offset="0" stop-color="#{"%02X%02X%02X" % BAR_END}"/>'
        f'<stop offset="0.5" stop-color="#{"%02X%02X%02X" % BAR_MID}"/>'
        f'<stop offset="1" stop-color="#{"%02X%02X%02X" % BAR_END}"/></linearGradient>'
    ]
    shapes = []
    for cx, top, bot in BARS:
        x = ox + (cx - BAR_W / 2) * unit
        shapes.append(
            f'<rect x="{x:.2f}" y="{oy + top * unit:.2f}" width="{BAR_W * unit:.2f}" '
            f'height="{(bot - top) * unit:.2f}" rx="{BAR_W * unit / 2:.2f}" fill="url(#bar{ident})"/>'
        )
    pts = " ".join(f"{ox + x * unit:.2f},{oy + y * unit:.2f}" for x, y in K)
    shapes.append(f'<polygon points="{pts}" fill="#{"%02X%02X%02X" % K_COLOR}"/>')
    return parts, shapes


def hexc(c):
    return "#%02X%02X%02X" % c


def write_svgs():
    # Icono 256x256.
    n = 256
    unit = n * 0.56 / W
    defs, shapes = svg_mark(unit, (n - W * unit) / 2, (n - unit) / 2, "i")
    inset, radius = n * 0.02, n * 0.235
    icon = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n} {n}" width="{n}" height="{n}">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{hexc(BG_TOP)}"/><stop offset="1" stop-color="{hexc(BG_BOT)}"/></linearGradient>
    <linearGradient id="border" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{hexc(BORDER_TOP)}"/><stop offset="1" stop-color="{hexc(BORDER_BOT)}"/></linearGradient>
    {"".join(defs)}
  </defs>
  <rect x="{inset + 1.5:.2f}" y="{inset + 1.5:.2f}" width="{n - 2 * inset - 3:.2f}" height="{n - 2 * inset - 3:.2f}" rx="{radius - 1.5:.2f}" fill="url(#bg)" stroke="url(#border)" stroke-width="3"/>
  {"".join(shapes)}
</svg>
'''
    open(os.path.join(OUT, "kyfa.svg"), "w", encoding="utf-8", newline="\n").write(icon)
    # Solo el simbolo.
    unit = 200.0
    defs, shapes = svg_mark(unit, 0, 0, "m")
    mark = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W * unit:.2f} {unit:.2f}" width="{W * unit:.0f}" height="{unit:.0f}">
  <defs>{"".join(defs)}</defs>
  {"".join(shapes)}
</svg>
'''
    open(os.path.join(OUT, "kyfa-mark.svg"), "w", encoding="utf-8", newline="\n").write(mark)


def main():
    os.makedirs(OUT, exist_ok=True)
    write_svgs()
    big = render_icon(512)
    big.save(os.path.join(OUT, "kyfa.png"))
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    frames = [render_icon(s) for s in sizes]
    frames[-1].save(os.path.join(OUT, "kyfa.ico"), sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    win = render_icon(64)
    open(os.path.join(OUT, "kyfa-64.rgba"), "wb").write(win.tobytes())
    print("iconos escritos en", os.path.normpath(OUT))


if __name__ == "__main__":
    main()
