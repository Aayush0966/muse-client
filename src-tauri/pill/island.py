"""The pill face: eyes, sound waves, and status text beside them. Pure Cairo + Spring physics."""
import math

from theme import EMBER, GOLD, INK, IVORY, LIGHT, MUTED, SANS, SERIF, rgb

TOP, HEIGHT, HEAD = 12, 38, 56
WIDTH = {
    "idle": 78,
    "boot": 78,
    "listening": 156,
    "speaking": 156,
    "working": 96,
    "review": 96,
    "paused": 96,
    "success": 88,
    "error": 88,
    "offline": 78,
}

BLINKS = (2.1, 5.2, 5.45)


class Spring:
    """Closed-form damped harmonic spring, exact at any frame rate."""

    def __init__(self, x):
        self.x, self.v = float(x), 0.0

    def step(self, target, dt, frequency=20, instant=False, damping=1.0):
        if instant:
            self.x, self.v = float(target), 0.0
            return self.x
        dx = self.x - target
        if damping < 1:
            f, k = frequency * math.sqrt(1 - damping * damping), damping * frequency
            a, b = dx, (self.v + k * dx) / f
            decay, cos, sin = math.exp(-k * dt), math.cos(f * dt), math.sin(f * dt)
            self.x = target + decay * (a * cos + b * sin)
            self.v = decay * ((b * f - k * a) * cos - (a * f + k * b) * sin)
        else:
            b = self.v + frequency * dx
            decay = math.exp(-dt * frequency)
            self.x = target + (dx + b * dt) * decay
            self.v = (self.v - frequency * b * dt) * decay
        size = max(1, abs(target)) * 0.002
        if abs(self.x - target) < size and abs(self.v) < size * 12:
            self.x, self.v = float(target), 0.0
        return self.x


def glow(c, x, y, r, color, alpha):
    import cairo
    g = cairo.RadialGradient(x, y, 0, x, y, r)
    g.add_color_stop_rgba(0, *rgb(color, alpha))
    g.add_color_stop_rgba(1, *rgb(color, 0))
    c.set_source(g)
    c.arc(x, y, r, 0, math.tau)
    c.fill()


def words(c, text, width, size=12.5, family=SANS):
    """Create a Pango layout with graceful system font fallback. None if Pango is missing."""
    try:
        import gi
        gi.require_version("Pango", "1.0")
        gi.require_version("PangoCairo", "1.0")
        from gi.repository import Pango, PangoCairo
    except (ImportError, ValueError):
        return None
    layout = PangoCairo.create_layout(c)
    fallback = ", Inter, Cantarell, Noto Sans, DejaVu Sans, sans-serif" if family == SANS else ", Noto Serif, DejaVu Serif, serif"
    font = Pango.FontDescription(family + fallback)
    font.set_absolute_size(size * Pango.SCALE)
    layout.set_font_description(font)
    layout.set_single_paragraph_mode(True)
    layout.set_text(text, -1)
    if width:
        layout.set_ellipsize(Pango.EllipsizeMode.END)
        layout.set_width(int(width * Pango.SCALE))
    return layout


class Face:
    """Everything animated inside the pill head: eyes, live audio waves, and status title."""

    def __init__(self):
        self.want = 78
        self.t = 0.0
        self.level = 0.0
        self.lean = Spring(0)
        self.turn = Spring(1)
        self.said = ("", False)
        self.before = ("", False)
        self.sizes = {}

    def advance(self, dt, mode, text="", level=0.0, still=False, title=False):
        self.t += 0.0 if still else dt
        said = (text, title) if text else ("", False)
        if said != self.said:
            self.before, self.said = self.said, said
            self.turn.x, self.turn.v = 0.0, 0.0
        self.turn.step(1, dt, 12, still)
        self.lean.step(float(bool(text)), dt, 15, still)
        self.want = 77 + min(340, self.measure(*said)) if text else WIDTH.get(mode, 78)
        if mode == "speaking" and not still:
            level = 0.45 + 0.18 * math.sin(self.t * 8.5) + 0.12 * math.sin(self.t * 13.1)
        elif mode != "listening":
            level = 0.0
        self.level += (level - self.level) * (1 - math.exp(-dt * 11))

    @staticmethod
    def style(title):
        return (23.5, SERIF) if title else (12.8, SANS)

    def measure(self, text, title):
        if (text, title) not in self.sizes:
            if len(self.sizes) > 60:
                self.sizes.clear()
            try:
                import cairo
                layout = words(cairo.Context(cairo.ImageSurface(cairo.FORMAT_A8, 1, 1)), text, 0, *self.style(title))
                self.sizes[text, title] = layout.get_pixel_size()[0] if layout else len(text) * 6.8
            except ImportError:
                self.sizes[text, title] = len(text) * 6.8
        return self.sizes[text, title]

    @property
    def moving(self):
        return bool(self.lean.v or self.turn.v or self.level > 0.01)

    @property
    def blinks(self):
        return any(-0.16 < self.t % 5.9 - at < 0.12 for at in BLINKS)

    def draw(self, c, x, y, w, h, mode, opened=0.0, danger=False):
        t, mid = self.t, x + w / 2
        accent = EMBER if danger else {"error": EMBER, "offline": EMBER, "idle": MUTED, "boot": MUTED, "paused": MUTED}.get(mode, GOLD)
        if mode not in ("idle", "boot", "offline"):
            glow(c, mid, y + h + 6, max(40, min(w, 260) * 0.42), accent, (0.13 + 0.1 * self.level) * (1 - opened))
        if mode in ("working", "boot") and opened < 1:
            import cairo
            # Calm, unmistakable golden shimmer traveling along the lower edge while working.
            p = (t * 0.45) % 1.45 - 0.22
            g = cairo.LinearGradient(x + w * (p - 0.24), 0, x + w * (p + 0.24), 0)
            for at, a in ((0, 0), (0.5, 0.92 * (1 - opened)), (1, 0)):
                g.add_color_stop_rgba(at, *rgb(LIGHT, a))
            c.set_source(g)
            c.rectangle(x, y + h - 2.0, w, 2.0)
            c.fill()
        self.waves(c, mid, y + h / 2, mode, w if opened < 0.05 else 0)
        self.eyes(c, mid + (x + 33 + 3 * opened - mid) * self.lean.x, y + h / 2 + 2 * opened, mode, danger=danger)
        left, room = x + 56 + 5 * opened, w - 74 - 84 * opened
        for (text, title), seen, shift in (
            (self.before, max(0, 1 - 3.4 * self.turn.x), -14 * self.turn.x),
            (self.said, max(0, 1.4 * self.turn.x - 0.4) * self.lean.x ** 3, 9 * (1 - self.turn.x)),
        ):
            if text and seen > 0.02 and room > 12 and (layout := words(c, text, room, *self.style(title))):
                from gi.repository import PangoCairo
                text_color = EMBER if danger and title else (MUTED if mode == "paused" or (opened > 0.5 and not title) else IVORY)
                c.set_source_rgba(*rgb(text_color, seen ** 2))
                c.move_to(left, y + 2 * opened + (h - layout.get_pixel_size()[1]) / 2 + shift)
                PangoCairo.show_layout(c, layout)

    def waves(self, c, mid, y, mode, w):
        import cairo
        if mode not in ("listening", "speaking"):
            return
        t, open_ = self.t, min(1, max(0, (w - 84) / 64))
        c.set_line_cap(cairo.LINE_CAP_ROUND)
        c.set_line_width(1.7)
        for side in (-1, 1):
            for i in range(9):
                fall = math.sin(math.pi * (i + 1.2) / 10.4) ** 0.8
                beat = 0.5 + 0.5 * math.sin(t * 5.4 - i * 0.65 + side * 0.4 + 0.45 * math.sin(t * 2.2))
                tall = 1 + fall * (1.4 + self.level * (3.5 + 6.5 * beat))
                x = mid + side * (25 + i * 5.1 * open_)
                c.set_source_rgba(*rgb(LIGHT if mode == "speaking" else GOLD, open_ * (0.35 + 0.6 * fall)))
                c.move_to(x, y - tall)
                c.line_to(x, y + tall)
                c.stroke()

    def eyes(self, c, mid, y, mode, danger=False):
        import cairo
        t = self.t
        beat = t % 5.9
        shut = max(0, *(1 - abs(beat - at) / 0.1 for at in BLINKS))
        look = 1.2 * (math.tanh(4 * math.sin(0.65 * t)) - 0.1) if mode == "idle" else 0
        if mode == "working":
            # Calm gentle drift while working (no frantic darting/juggling).
            look, shut = 0.65 * math.sin(1.1 * t), shut * 0.25
        if mode in ("offline", "boot"):
            shut = 1
        if mode == "paused":
            shut = max(shut, 0.55)
        color = EMBER if (mode in ("error", "offline") or danger) else IVORY
        for side in (-1, 1):
            x, ey = mid + side * 7 + look, y + 0.4 * math.sin(t * 2)
            if mode == "review" and side > 0:
                ey -= 1.8
            glow(c, x, ey, 12, GOLD if color == IVORY else color, 0.16 + 0.12 * self.level)
            c.set_source_rgba(*rgb(color))
            if mode == "success":
                c.set_line_width(2.8)
                c.set_line_cap(cairo.LINE_CAP_ROUND)
                c.arc(x, ey + 2.4, 3.6, math.pi * 1.12, math.pi * 1.88)
                c.stroke()
                continue
            tall = (12.4 + 0.5 * math.sin(t * 1.9) + self.level * 1.6) * (1 - shut) + 2.6 * shut
            wide = 5.2 + shut * 1.9
            r = min(wide, tall) / 2
            c.new_sub_path()
            for cx, cy, start in (
                (x + wide / 2 - r, ey - tall / 2 + r, -0.5),
                (x + wide / 2 - r, ey + tall / 2 - r, 0),
                (x - wide / 2 + r, ey + tall / 2 - r, 0.5),
                (x - wide / 2 + r, ey - tall / 2 + r, 1),
            ):
                c.arc(cx, cy, r, start * math.pi, (start + 0.5) * math.pi)
            c.close_path()
            c.fill()
