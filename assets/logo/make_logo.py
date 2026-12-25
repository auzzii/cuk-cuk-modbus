"""Uzzīmē CUK-CUK MODBUS ikonu, logotipu un reklāmkarogu.

Palaišana: python assets/logo/make_logo.py  (vajag Microsoft Edge; citas bibliotēkas nevajag)
"""
import pathlib, struct, subprocess, tempfile, zlib

OUT = pathlib.Path(__file__).resolve().parent
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
RED, LINEN, NIGHT, CYAN = "#B3152C", "#F4ECDD", "#0D131D", "#4FC8E4"

# Jostas raksti rūtiņās kā audumā. Katrs ir simetrisks, tāpēc uzrakstīta kreisā puse ar vidu.
SIGNS = {
    "auseklis": ["....#..", "....##.", "....##.", "....##.", "####.#.", ".####..", "......."],
    "saule": ["......#", ".....##", "....##.", "...##.#", "..##.##", ".##.##.", "##.##.#"],
    "krustu krusts": ["......#", "......#", "....###", "......#", "..#...#", "..#...#", "#######"],
    "rombs ar āķiem": ["##....#", "#.#..##", "...###.", "...##..", "..##..#", ".##..##", "##..##."],
}


def sign(name):
    top = [row + row[-2::-1] for row in SIGNS[name]]
    return top + top[-2::-1]


def rects(rows, x, y, c, fill):
    out = []
    for j, row in enumerate(rows):
        i = 0
        while i < len(row):
            n = i
            while n < len(row) and row[n] == "#":
                n += 1
            if n > i:
                out.append(f"M{x + i * c:g} {y + j * c:g}h{(n - i) * c:g}v{c:g}h{-(n - i) * c:g}z")
            i = max(n, i + 1)
    return f'<path fill="{fill}" d="{"".join(out)}"/>'


def belt(x, y, width, c, first=0):
    """Josta: zīmes starp divām zobiņu malām; augstums ir 19 rūtiņas."""
    names = list(SIGNS)
    out = [f'<rect x="{x}" y="{y}" width="{width}" height="{19 * c}" fill="{LINEN}"/>']
    out.append(f'<path fill="{RED}" d="M{x} {y}h{width}v{c}h{-width}zM{x} {y + 18 * c}h{width}v{c}h{-width}z"/>')
    columns = int(width / c) + 1
    teeth = "".join("#" if i % 2 == 0 else "." for i in range(columns))
    out.append(rects([teeth], x, y + c, c, RED) + rects([teeth], x, y + 17 * c, c, RED))
    k, left = first, x
    while left < x + width:
        out.append(rects(sign(names[k % len(names)]), left + c, y + 3 * c, c, RED))
        divider = ["#" if j % 2 == 0 else "." for j in range(13)]
        out.append(rects(divider, left + 15 * c, y + 3 * c, c, RED))
        left += 16 * c
        k += 1
    return "".join(out)


def star(cx, cy, r, fill, extra=""):
    """Auseklis no astoņiem rombiem."""
    u, parts = r / 3, []
    for sx, sy in ((1, 1), (1, -1), (-1, 1), (-1, -1)):
        for a in (((0, 0), (1, 1), (1, 3), (0, 2)), ((0, 0), (1, 1), (3, 1), (2, 0))):
            mx, my = sum(p[0] for p in a) / 4, sum(p[1] for p in a) / 4
            pts = [(cx + sx * u * (mx + (px - mx) * 0.86), cy + sy * u * (my + (py - my) * 0.86)) for px, py in a]
            parts.append("M" + "L".join(f"{px:.1f} {py:.1f}" for px, py in pts) + "z")
    return f'<path fill="{fill}" {extra} d="{"".join(parts)}"/>'


DEFS = f"""<defs>
<linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1C2A3D"/><stop offset="1" stop-color="{NIGHT}"/></linearGradient>
<linearGradient id="skin" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFB3BF"/><stop offset="1" stop-color="#EE7C93"/></linearGradient>
<linearGradient id="snout" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FF9BAD"/><stop offset="1" stop-color="#DB5F7B"/></linearGradient>
<linearGradient id="steel" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#EDF3F8"/><stop offset=".45" stop-color="#9FB0C1"/><stop offset=".55" stop-color="#7A8C9E"/><stop offset="1" stop-color="#46535F"/></linearGradient>
<linearGradient id="steel2" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#F7FAFC"/><stop offset=".5" stop-color="#A9B8C7"/><stop offset="1" stop-color="#5B6A79"/></linearGradient>
<radialGradient id="eye"><stop offset="0" stop-color="#FFF1EC"/><stop offset=".25" stop-color="#FF6A50"/><stop offset=".7" stop-color="#F01525"/><stop offset="1" stop-color="#8E0613"/></radialGradient>
<radialGradient id="glow"><stop offset="0" stop-color="#FF2A33" stop-opacity=".75"/><stop offset="1" stop-color="#FF2A33" stop-opacity="0"/></radialGradient>
<clipPath id="round"><rect width="1024" height="1024" rx="224"/></clipPath>
<clipPath id="head"><path d="M512 226C392 226 296 268 246 356C200 440 194 556 232 648C274 748 382 806 512 806S750 748 792 648C830 556 824 440 778 356C728 268 632 226 512 226Z"/></clipPath>
<clipPath id="metal"><path d="M512 200h340v640H512v-90h36v-48h-36v-190h36v-48h36v-48h-36v-48h-36v-48h-36v-60h36z"/></clipPath>
</defs>"""

HEAD = "M512 226C392 226 296 268 246 356C200 440 194 556 232 648C274 748 382 806 512 806S750 748 792 648C830 556 824 440 778 356C728 268 632 226 512 226Z"


def head(small=False):
    line = f'stroke="{NIGHT}" stroke-width="{26 if small else 14}" stroke-linejoin="round"'
    thin = f'fill="none" stroke="#2B3743" stroke-width="7" stroke-linecap="round" stroke-linejoin="round"'
    o = []
    # ausis: dzīva un metāla
    o.append(f'<path {line} fill="url(#skin)" d="M250 384C178 306 152 196 184 112C286 122 388 172 440 262Z"/>')
    o.append('<path fill="#D9607C" d="M262 316C226 262 212 206 222 164C286 178 340 208 374 250Z"/>')
    o.append(f'<path {line} fill="url(#steel)" d="M774 384L856 232L840 112L700 148L584 262Z"/>')
    o.append('<path fill="#26313D" d="M764 318L808 226L800 166L714 190L652 252Z"/>')
    if not small:
        o.append(f'<path fill="none" stroke="{CYAN}" stroke-width="8" stroke-linecap="round" d="M700 242L736 206H776M722 262L754 230"/><circle cx="780" cy="206" r="9" fill="{CYAN}"/><circle cx="758" cy="227" r="7" fill="{CYAN}"/>')
    # galva
    o.append(f'<path {line} fill="url(#skin)" d="{HEAD}"/>')
    o.append('<g clip-path="url(#head)"><rect x="452" y="190" width="400" height="640" fill="url(#steel)" clip-path="url(#metal)"/>')
    # ādas mala austa kāpienos
    o.append(f'<path fill="none" stroke="{RED}" stroke-width="12" stroke-linejoin="miter" d="M512 210v50h-36v60h36v48h36v48h36v48h-36v48h-36v190h36v48h-36v60"/>')
    if not small:
        o.append(f'<path {thin} d="M800 400H724L690 366H610M610 366V250M806 560H748L716 592V700M716 700L640 760M716 640H800"/>')
        for x, y in ((634, 290), (752, 350), (776, 480), (770, 600), (690, 742)):
            o.append(f'<circle cx="{x}" cy="{y}" r="12" fill="#D9E2EA" stroke="#2B3743" stroke-width="5"/>')
        # virzuļi vaigā
        o.append('<path stroke="#26313D" stroke-width="30" stroke-linecap="round" d="M744 640L690 706"/><path stroke="#C9D5DF" stroke-width="14" stroke-linecap="round" d="M744 640L690 706"/>')
    o.append("</g>")
    if not small:
        o.append(star(512 - 112, 318, 50, RED))
    # acis
    r = 1.25 if small else 1
    o.append(f'<ellipse cx="366" cy="462" rx="{40 * r}" ry="{50 * r}" fill="{NIGHT}"/><circle cx="380" cy="442" r="{15 * r}" fill="#fff"/>')
    if not small:
        o.append(f'<path fill="none" stroke="{NIGHT}" stroke-width="20" stroke-linecap="round" d="M300 392Q352 356 420 384"/>')
    o.append(f'<path fill="#1A222C" d="M590 {424 - 20 * (r > 1)}L734 396L766 466L724 532H626L584 484Z"/>')
    o.append(f'<circle cx="674" cy="466" r="150" fill="url(#glow)"/><circle cx="674" cy="466" r="{42 * r}" fill="url(#eye)"/>')
    if not small:
        o.append('<circle cx="674" cy="466" r="54" fill="none" stroke="#FF4B4B" stroke-width="5" stroke-dasharray="26 16"/>')
    # šņukurs
    o.append(f'<clipPath id="sl"><rect x="300" y="480" width="212" height="260"/></clipPath><clipPath id="sr"><rect x="512" y="480" width="212" height="260"/></clipPath>')
    o.append(f'<ellipse clip-path="url(#sl)" cx="512" cy="612" rx="154" ry="104" fill="url(#snout)"/><ellipse clip-path="url(#sr)" cx="512" cy="612" rx="154" ry="104" fill="url(#steel2)"/>')
    o.append(f'<ellipse cx="512" cy="612" rx="154" ry="104" fill="none" {line}/>')
    o.append(f'<path stroke="{NIGHT}" stroke-width="8" d="M512 510V714"/>' if not small else "")
    o.append(f'<ellipse cx="450" cy="612" rx="{24 * r}" ry="{38 * r}" fill="#7E2239"/><path fill="#1A222C" d="M574 {612 - 40 * r}l{26 * r} {18 * r}v{44 * r}l{-26 * r} {18 * r}l{-26 * r} {-18 * r}v{-44 * r}z"/>')
    if not small:
        o.append('<circle cx="574" cy="612" r="10" fill="#FF3B3B"/>')
        # smaids: dzīvajā pusē līnija, metāla pusē zobi
        o.append(f'<path fill="none" stroke="{NIGHT}" stroke-width="13" stroke-linecap="round" d="M392 724Q440 764 512 764"/>')
        o.append(f'<path fill="{NIGHT}" d="M512 736H650L626 780H512Z"/>')
        for i in range(5):
            o.append(f'<rect x="{517 + i * 23}" y="741" width="18" height="{33 - (i == 4) * 4}" rx="4" fill="#E6EDF3"/>')
    return "".join(o)


def svg(w, h, body, view=None):
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{view or f"0 0 {w} {h}"}">{DEFS}{body}</svg>'


def icon(small=False):
    if small:
        body = f'<rect width="1024" height="1024" fill="url(#bg)"/><g transform="translate(-72 -4) scale(1.14)">{head(True)}</g>'
        teeth = "".join(f"M{i * 128} 1024v-64h64v64z" for i in range(8))
        body += f'<path fill="{LINEN}" d="M0 950h1024v74H0z"/><path fill="{RED}" d="{teeth}"/>'
    else:
        body = f'<rect width="1024" height="1024" fill="url(#bg)"/>{belt(-60, 840, 1144, 8)}'
        body += f'<rect y="992" width="1024" height="32" fill="{RED}"/><g transform="translate(0 -14)">{head()}</g>'
    return svg(1024, 1024, f'<g clip-path="url(#round)">{body}</g>')


def banner():
    text = 'font-family="Segoe UI, Arial, sans-serif"'
    body = f'<rect width="1280" height="640" fill="url(#bg)"/><g transform="translate(24 8) scale(.5)">{head()}</g>'
    body += f'<text x="560" y="222" {text} font-weight="800" font-size="104" fill="{LINEN}">CUK-CUK</text>'
    body += f'<text x="560" y="322" {text} font-weight="300" font-size="92" fill="{CYAN}" letter-spacing="6">MODBUS</text>'
    body += f'<text x="564" y="382" {text} font-size="30" fill="#A9B8C7">Modbus RTU / ASCII master for Windows</text>'
    return svg(1280, 640, body + belt(-3.5, 640 - 171, 1287, 9))


def render(text, w, h):
    """SVG par RGBA baitiem ar Edge."""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as d:
        d = pathlib.Path(d)
        page, shot = d / "p.html", d / "p.png"
        page.write_text(f'<!doctype html><meta charset="utf-8"><style>*{{margin:0}}svg{{display:block}}html{{overflow:hidden}}</style>{text}', encoding="utf-8")
        subprocess.run([EDGE, "--headless", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
                        "--default-background-color=00000000", f"--user-data-dir={d / 'u'}", f"--window-size={w},{h}",
                        f"--screenshot={shot}", page.as_uri()], check=True, capture_output=True, timeout=60)
        return unpng(shot.read_bytes(), w, h)


def unpng(data, w, h):
    pos, idat = 8, b""
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos:pos + 8])
        if kind == b"IHDR":
            head_ = struct.unpack(">IIBBBBB", data[pos + 8:pos + 21])
        if kind == b"IDAT":
            idat += data[pos + 8:pos + 8 + n]
        pos += n + 12
    assert head_[:4] in ((w, h, 8, 6), (w, h, 8, 2)), head_
    bpp = 4 if head_[3] == 6 else 3
    raw, stride, prev, out = zlib.decompress(idat), w * bpp, bytearray(w * bpp), bytearray()
    for y in range(h):
        f, row = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride if f else 0):
            a, b = row[i - bpp] if i >= bpp else 0, prev[i]
            if f == 1: p = a
            elif f == 2: p = b
            elif f == 3: p = (a + b) // 2
            else:
                c = prev[i - bpp] if i >= bpp else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                p = a if pa <= pb and pa <= pc else b if pb <= pc else c
            row[i] = (row[i] + p) & 255
        out += row
        prev = row
    if bpp == 3:
        out = bytearray(b"".join(bytes(out[i:i + 3]) + b"\xff" for i in range(0, len(out), 3)))
    return bytes(out)


def shrink(px, w, size):
    """Samazina kvadrātu, vidējojot; `w` dalās ar `size`."""
    k, out = w // size, bytearray()
    assert k * size == w
    for y in range(size):
        for x in range(size):
            r = g = b = a = 0
            for yy in range(y * k, y * k + k):
                i = (yy * w + x * k) * 4
                for j in range(i, i + 4 * k, 4):
                    q = px[j + 3]
                    r += px[j] * q; g += px[j + 1] * q; b += px[j + 2] * q; a += q
            out += bytes((r // a, g // a, b // a, round(a / k / k))) if a else bytes(4)
    return bytes(out)


def png(px, w, h):
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    raw = b"".join(b"\0" + px[y * w * 4:(y + 1) * w * 4] for y in range(h))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def ico(images):
    """256 kā PNG, mazākie kā BMP, lai der arī vecākām programmām."""
    parts = []
    for size, px in images:
        if size == 256:
            parts.append(png(px, size, size))
            continue
        rows = b"".join(bytes(v for x in range(size) for v in (px[(y * size + x) * 4 + 2], px[(y * size + x) * 4 + 1], px[(y * size + x) * 4], px[(y * size + x) * 4 + 3])) for y in reversed(range(size)))
        mask = bytes((size + 31) // 32 * 4 * size)
        parts.append(struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(rows) + len(mask), 0, 0, 0, 0) + rows + mask)
    out, pos = struct.pack("<HHH", 0, 1, len(parts)), 6 + 16 * len(parts)
    for (size, _), part in zip(images, parts):
        out += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(part), pos)
        pos += len(part)
    return out + b"".join(parts)


def main():
    pig = svg(1024, 1024, head(), "80 40 864 864")
    strip = svg(1152, 171, belt(0, 0, 1152, 9))
    files = {"icon": (icon(), 1024, 1024), "icon-small": (icon(True), 768, 768), "pig": (pig, 1024, 1024), "belt": (strip, 1152, 171), "banner": (banner(), 1280, 640)}
    px = {}
    for name, (text, w, h) in files.items():
        (OUT / f"{name}.svg").write_text(text, encoding="utf-8")
        if name == "icon-small":
            text = text.replace('width="1024" height="1024" viewBox', 'width="768" height="768" viewBox', 1)
        px[name] = render(text, w, h)
        if name != "icon-small":
            (OUT / f"{name}{'-1024' if w == h else ''}.png").write_bytes(png(px[name], w, h))
    images = []
    for size in (16, 24, 32, 48, 64, 128, 256, 512):
        small = size < 64
        image = shrink(px["icon-small" if small else "icon"], 768 if small else 1024, size)
        (OUT / f"icon-{size}.png").write_bytes(png(image, size, size))
        if size <= 256:
            images.append((size, image))
    (OUT / "icon.ico").write_bytes(ico(images))


main()
