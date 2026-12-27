"""GTK4 spring-animated building blocks for the top-of-screen pill.

Import only after `pill.bindings()` has loaded `libgtk4-layer-shell`.
"""
import math
import time

import cairo
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Gsk", "4.0")
gi.require_version("Graphene", "1.0")
gi.require_foreign("cairo")
from gi.repository import Gdk, GLib, Graphene, Gsk, Gtk  # noqa: E402

from island import HEAD, HEIGHT, TOP, Spring  # noqa: E402
from theme import COAL, EMBER, GOLD, INK, IVORY, LIGHT, rgb  # noqa: E402

FAST = [False]


def rect(x, y, w, h):
    return Graphene.Rect().init(x, y, w, h)


def rounded(x, y, w, h, r):
    out = Gsk.RoundedRect()
    out.init_from_rect(rect(x, y, w, h), min(r, w / 2, h / 2))
    return out


def ink(code, a=1.0):
    c = Gdk.RGBA()
    c.red, c.green, c.blue, c.alpha = rgb(code, a)
    return c


def shade(*stops):
    picture = cairo.ImageSurface(cairo.FORMAT_ARGB32, 4, 256)
    c = cairo.Context(picture)
    fade = cairo.LinearGradient(0, 0, 0, 256)
    for at, color, *solid in stops:
        fade.add_color_stop_rgba(at, *rgb(color, *solid))
    c.set_source(fade)
    c.paint()
    picture.flush()
    return Gdk.MemoryTexture.new(
        4, 256, Gdk.MemoryFormat.B8G8R8A8_PREMULTIPLIED,
        GLib.Bytes.new(bytes(picture.get_data())), picture.get_stride(),
    )


def label(text="", *classes, wrap=True, width=0, x=0.0, lines=0, select=False):
    w = Gtk.Label(label=text, xalign=x, wrap=wrap, selectable=select, css_classes=list(classes))
    if wrap:
        w.set_wrap_mode(2)
    if width:
        w.set_max_width_chars(width)
    if lines:
        w.set_lines(lines)
        w.set_ellipsize(3)
    if select:
        w.set_focusable(False)
    return w


def box(vertical=True, gap=0, *children, css=(), **place):
    b = Gtk.Box(
        orientation=Gtk.Orientation.VERTICAL if vertical else Gtk.Orientation.HORIZONTAL,
        spacing=gap, css_classes=list(css),
    )
    for child in children:
        b.append(child)
    for name, value in place.items():
        b.set_property(name, value)
    return b


def button(text, act, *classes, tip="", child=None):
    b = Gtk.Button(css_classes=list(classes), valign=Gtk.Align.CENTER)
    b.set_child(child or Gtk.Label(label=text))
    b.set_cursor_from_name("pointer")
    if tip:
        b.set_tooltip_text(tip)
        b.update_property([Gtk.AccessibleProperty.LABEL], [tip])
    b.connect("clicked", lambda *_: act())
    return b


class Glyph(Gtk.DrawingArea):
    """Minimal crisp Cairo vector icons so the pill has zero external icon dependencies."""
    __gtype_name__ = "MusePillGlyph"

    def __init__(self, kind, size=18):
        super().__init__(content_width=size, content_height=size)
        self.kind = kind
        self.set_draw_func(self.draw)

    def set_kind(self, kind):
        if kind != self.kind:
            self.kind = kind
            self.queue_draw()

    def draw(self, area, c, w, h):
        color = self.get_color()
        c.set_source_rgba(color.red, color.green, color.blue, color.alpha)
        c.scale(w / 18, h / 18)
        c.set_line_width(1.6)
        c.set_line_cap(cairo.LINE_CAP_ROUND)
        c.set_line_join(cairo.LINE_JOIN_ROUND)
        if self.kind in ("mic", "mic-off"):
            # Capsule
            c.move_to(7, 5)
            c.arc(9, 5, 2, math.pi, 0)
            c.line_to(11, 9)
            c.arc(9, 9, 2, 0, math.pi)
            c.close_path()
            c.stroke()
            # Stand arc
            c.arc(9, 9, 4.5, 0.15 * math.pi, 0.85 * math.pi)
            c.stroke()
            c.move_to(9, 13.5)
            c.line_to(9, 16)
            c.move_to(6.5, 16)
            c.line_to(11.5, 16)
            c.stroke()
            if self.kind == "mic-off":
                c.move_to(3.2, 3.2)
                c.line_to(14.8, 14.8)
                c.stroke()
            return
        if self.kind == "external":
            # Open-in-Muse box + diagonal arrow
            c.move_to(10.5, 4)
            c.line_to(14.5, 4)
            c.line_to(14.5, 8)
            c.stroke()
            c.move_to(8.5, 10)
            c.line_to(14.5, 4)
            c.stroke()
            c.move_to(8.5, 5.5)
            c.line_to(5, 5.5)
            c.line_to(5, 13.5)
            c.line_to(13, 13.5)
            c.line_to(13, 10)
            c.stroke()
            return
        paths = {
            "close": (((4, 4), (14, 14)), ((14, 4), (4, 14))),
            "up": (((9, 15), (9, 3.4)), ((4.2, 8), (9, 3.2), (13.8, 8))),
            "stop": (((5, 5), (13, 5), (13, 13), (5, 13), (5, 5)),),
        }
        for path in paths.get(self.kind, ()):
            c.move_to(*path[0])
            for point in path[1:]:
                c.line_to(*point)
            c.stroke()


def tool(kind, act, tip, *classes, size=18):
    return button("", act, *(classes or ("icon",)), tip=tip, child=Glyph(kind, size=size))


def animate(widget, step):
    if (old := getattr(widget, "ticking", 0)):
        widget.remove_tick_callback(old)
    last = [time.monotonic()]

    def tick(*_):
        now = time.monotonic()
        go = step(min(0.05, now - last[0]))
        last[0] = now
        if not go:
            widget.ticking = 0
        return bool(go)

    widget.ticking = widget.add_tick_callback(tick)


class Rows(Gtk.Box):
    """Vertical column whose rows arrive with a gentle spring rise and fade."""
    __gtype_name__ = "MusePillRows"
    RISE, LAST, GAP = 10, 0.34, 0.035

    def __init__(self, gap=0, *children, css=()):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=gap, css_classes=list(css))
        self.born = {}
        for child in children:
            self.append(child)

    def arrive(self, *children, wait=0.0):
        if FAST[0]:
            return
        now = time.monotonic() + wait
        for i, child in enumerate(children or list(self)):
            self.born[child] = now + i * self.GAP
        animate(self, lambda dt: (self.queue_draw(), self.young())[-1])

    def young(self):
        now = time.monotonic()
        self.born = {c: t for c, t in self.born.items() if now < t + self.LAST}
        return bool(self.born)

    def do_snapshot(self, s):
        now = time.monotonic()
        for child in list(self):
            p = max(0, min(1, (now - self.born[child]) / self.LAST)) if child in self.born else 1
            if p >= 1:
                self.snapshot_child(child, s)
            elif p > 0:
                ease = 1 - (1 - p) ** 3
                s.save()
                s.translate(Graphene.Point().init(0, self.RISE * (1 - ease)))
                s.push_opacity(ease)
                self.snapshot_child(child, s)
                s.pop()
                s.restore()


class Scroll(Gtk.ScrolledWindow):
    """Auto-grows up to `room`, then scrolls with soft fade edges."""
    __gtype_name__ = "MusePillScroll"

    def __init__(self, child, room, least=-1):
        super().__init__(
            hscrollbar_policy=Gtk.PolicyType.NEVER, propagate_natural_height=True,
            max_content_height=room, min_content_height=least, child=child, css_classes=["scroll"],
        )
        child.set_margin_end(16)
        self.below = shade((0, INK, 0), (1, INK, 0.96))
        self.above = shade((0, "#1c1710", 0.96), (1, "#1c1710", 0))
        self.get_vadjustment().connect("value-changed", lambda *_: self.queue_draw())

    def do_snapshot(self, s):
        Gtk.ScrolledWindow.do_snapshot(self, s)
        a, w, h = self.get_vadjustment(), self.get_width(), self.get_height()
        for picture, y, more in (
            (self.below, h - 34, a.get_upper() - a.get_page_size() - a.get_value()),
            (self.above, 0, a.get_value()),
        ):
            if more > 1:
                s.push_opacity(min(1, more / 24))
                s.append_texture(picture, rect(0, y, w, 34))
                s.pop()


class View:
    def __init__(self, widget, width):
        self.widget = widget
        self.width = width
        self.height = 0
        self.seen = Spring(0)
        self.after = 0.0


class Island(Gtk.Widget):
    """Dynamic-island surface that morphs between the compact pill and expanded views."""
    __gtype_name__ = "MusePillIsland"

    def __init__(self, face, width, height):
        super().__init__(overflow=Gtk.Overflow.HIDDEN)
        self.face = face
        self.size = (width, height)
        self.views = {}
        self.at = None
        self.w = Spring(78)
        self.h = Spring(HEIGHT)
        self.open = Spring(0)
        self.pull = Spring(0)
        self.alpha = Spring(1)
        self.alpha_target = 1.0
        self.hover = False
        self.mode = "idle"
        self.danger = False
        self.body = shade((0, "#241d14"), (0.35, COAL), (1, INK))

    def add(self, name, widget, width):
        widget.set_parent(self)
        widget.set_child_visible(False)
        self.views[name] = View(widget, width)

    def clear(self):
        for view in self.views.values():
            view.widget.unparent()
        self.views = {}

    def show(self, name):
        if name == self.at:
            return False
        now = time.monotonic()
        if name:
            view = self.views[name]
            view.after = now + (0 if FAST[0] else 0.1 if self.at else 0.07)
            view.widget.set_child_visible(True)
            self.queue_allocate()
        for key, view in self.views.items():
            view.widget.set_can_target(key == name)
        self.at = name
        return True

    def bounds(self):
        w = self.w.x + 6 * self.pull.x
        return (self.size[0] - w) / 2, TOP, w, self.h.x

    def goal(self):
        if self.at:
            return self.views[self.at].width, self.views[self.at].height or self.h.x
        return self.face.want, HEIGHT

    @property
    def moving(self):
        return bool(
            self.w.v
            or self.h.v
            or self.open.v
            or self.pull.v
            or self.alpha.v
            or abs(self.alpha.x - self.alpha_target) > 0.005
            or any(v.seen.v for v in self.views.values())
        )

    def advance(self, dt):
        still, now = FAST[0], time.monotonic()
        w, h = self.goal()
        # Silky critically-damped springs: smooth glide without harsh bounce or jitter.
        bounce = 0.92 if self.at else 0.98
        self.w.step(w, dt, 16, still, bounce)
        self.h.step(h, dt, 16, still, bounce)
        self.open.step(float(bool(self.at)), dt, 15, still)
        self.pull.step(float(self.hover and not self.at), dt, 18, still, 0.88)
        self.alpha.step(self.alpha_target, dt, 18 if self.alpha_target > 0.5 else 24, still, 1.0)
        for name, view in self.views.items():
            on = name == self.at and now >= view.after
            if name == self.at and not on:
                view.seen.v = view.seen.v or 0.001
            else:
                view.seen.step(float(on), dt, 16 if on else 48, still)
            if name != self.at and view.seen.x < 0.01 and view.widget.get_child_visible():
                view.widget.set_child_visible(False)

    def do_measure(self, orientation, for_size):
        size = self.size[orientation == Gtk.Orientation.VERTICAL]
        return size, size, -1, -1

    def do_size_allocate(self, width, height, baseline):
        for view in self.views.values():
            if view.widget.get_child_visible():
                least, natural = view.widget.measure(Gtk.Orientation.VERTICAL, view.width)[:2]
                view.height = max(least, min(natural, self.size[1] - TOP - 46))
                spot = Graphene.Point().init(round((width - view.width) / 2), TOP)
                view.widget.allocate(view.width, view.height, -1, Gsk.Transform().translate(spot))

    def do_snapshot(self, s):
        vis = max(0.0, min(1.0, self.alpha.x))
        if vis <= 0.004:
            return
        s.push_opacity(vis)
        x, y, w, h = self.bounds()
        opened = max(0, min(1, self.open.x))
        shape = rounded(x, y, w, h, 19 + 7 * opened)
        s.append_outset_shadow(shape, ink("#000000", 0.3 + 0.14 * opened), 0, 4 + 10 * opened, 0, 14 + 22 * opened)
        s.append_outset_shadow(shape, ink("#000000", 0.32), 0, 1, 0, 3)
        s.push_rounded_clip(shape)
        s.append_texture(self.body, rect(x, y, w, h))
        for view in self.views.values():
            seen = max(0, min(1, view.seen.x))
            if seen > 0.004 and view.widget.get_child_visible():
                s.save()
                k = 0.97 + 0.03 * seen
                mid = self.size[0] / 2
                s.translate(Graphene.Point().init(mid * (1 - k), TOP * (1 - k) - 5 * (1 - seen)))
                s.scale(k, k)
                s.push_opacity(seen)
                self.snapshot_child(view.widget, s)
                s.pop()
                s.restore()
        c = s.append_cairo(rect(x, y, w, min(h, HEAD + 6)))
        self.face.draw(c, x, y, w, min(h, HEIGHT + (HEAD - HEIGHT) * opened), self.mode, opened, danger=self.danger)
        del c
        s.pop()
        if self.danger and self.mode == "review":
            accent, strong = EMBER, 0.85
        else:
            accent, strong = {
                "error": (EMBER, 0.6),
                "offline": (EMBER, 0.4),
                "review": (GOLD, 0.75),
                "idle": (LIGHT, 0.17),
                "boot": (LIGHT, 0.17),
                "paused": (LIGHT, 0.22),
            }.get(self.mode, (GOLD, 0.5))
            if self.at not in (None, "ask"):
                strong = min(strong, 0.2)
        s.append_inset_shadow(shape, ink(accent, strong), 0, 0, 1, 0)
        s.append_inset_shadow(shape, ink(LIGHT, 0.1), 0, 1, 0, 1)
        s.pop()
