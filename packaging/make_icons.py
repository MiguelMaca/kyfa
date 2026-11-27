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
# Contorno de la K: sin fondo, la K clara se perderia sobre fondos claros.
K_EDGE = (0x6C, 0x5F, 0xF8)
K_EDGE_W = 0.03  # en unidades del alto del simbolo
# Ancho del simbolo respecto al lado del icono (sin fondo, casi a tope).
MARK_FILL = 0.94

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
OUT = os.path.join(ROOT, "assets")


def lerp(a, b, t):
    return tuple(int(round(x + (y - x) * t)) for x, y in zip(a, b))


def bar_gradient(h):
    """Barra: clara en las puntas, mas intensa al centro."""
    g = Image.new("RGBA", (1, h))
    for y in range(h):
        t = abs(y / max(h - 1, 1) - 0.5) * 2  # 0 centro, 1 puntas
        g.putpixel((0, y), lerp(BAR_MID, BAR_END, t ** 1.6) + (255,))
    return g


def inset_polygon(pts, d):
    """Encoge un poligono (sentido horario en pantalla) una distancia d."""
    import math
    n = len(pts)
    # Sentido: area con signo (y hacia abajo).
    area = sum(pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1] for i in range(n))
    sgn = 1 if area > 0 else -1
    lines = []
    for i in range(n):
        (ax, ay), (bx, by) = pts[i], pts[(i + 1) % n]
        dx, dy = bx - ax, by - ay
        ln = math.hypot(dx, dy)
        nx, ny = -dy / ln * sgn, dx / ln * sgn  # normal hacia adentro
        lines.append(((ax + nx * d, ay + ny * d), (dx, dy)))
    out = []
    for i in range(n):
        (p1, d1), (p2, d2) = lines[i - 1], lines[i]
        den = d1[0] * d2[1] - d1[1] * d2[0]
        t = ((p2[0] - p1[0]) * d2[1] - (p2[1] - p1[1]) * d2[0]) / den
        out.append((p1[0] + d1[0] * t, p1[1] + d1[1] * t))
    return out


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
    pts = [(x0 + x * unit, y0 + y * unit) for x, y in K]
    # Contorno hacia adentro: se dibuja el borde y encima la K encogida.
    d.polygon(pts, fill=K_EDGE + (255,))
    d.polygon(inset_polygon(pts, K_EDGE_W * unit), fill=K_COLOR + (255,))


def render_icon(size):
    """Icono sin fondo: solo las barras y la K, centradas y casi a todo lo ancho."""
    s = 4  # supersampling
    n = size * s
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    unit = n * MARK_FILL / W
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
    sw = K_EDGE_W * unit
    shapes.append(
        f'<polygon points="{pts}" fill="#{"%02X%02X%02X" % K_COLOR}" stroke="#{"%02X%02X%02X" % K_EDGE}" '
        f'stroke-width="{2 * sw:.2f}" stroke-linejoin="miter" paint-order="fill" clip-path="url(#kclip{ident})"/>'
    )
    parts.append(f'<clipPath id="kclip{ident}"><polygon points="{pts}"/></clipPath>')
    return parts, shapes


def hexc(c):
    return "#%02X%02X%02X" % c


def write_svgs():
    # Icono 256x256, sin fondo.
    n = 256
    unit = n * MARK_FILL / W
    defs, shapes = svg_mark(unit, (n - W * unit) / 2, (n - unit) / 2, "i")
    icon = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n} {n}" width="{n}" height="{n}">
  <defs>{"".join(defs)}</defs>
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
