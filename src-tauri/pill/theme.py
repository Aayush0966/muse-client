"""Visual theme for the Muse top-of-screen pill: warm near-black, ivory, gold, and ember."""
import ctypes
from pathlib import Path

FONTS = Path(__file__).resolve().parent / "fonts"
INK, COAL, IVORY, MUTED, FAINT = "#100d09", "#19150f", "#f5eee1", "#aba08c", "#756c5c"
GOLD, LIGHT, EMBER, DANGER = "#d9b26a", "#f3d9a2", "#e58a68", "#d95b4e"
SERIF, SANS = "Instrument Serif", "Instrument Sans"


def fonts():
    """Register optional bundled fonts if present; fall back cleanly to system fonts otherwise."""
    if not FONTS.is_dir():
        return False
    try:
        fc = ctypes.CDLL("libfontconfig.so.1")
        fc.FcConfigAppFontAddDir.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        fc.FcConfigAppFontAddDir(None, str(FONTS).encode())
        return True
    except (OSError, AttributeError):
        return False


def rgb(code, a=1.0):
    return (*(int(code[i:i + 2], 16) / 255 for i in (1, 3, 5)), a)


CSS = f"""
* {{ font-family: "{SANS}", "Inter", "Cantarell", "Noto Sans", "DejaVu Sans", sans-serif; outline-color: alpha({GOLD}, .7); }}
.serif {{ font-family: "{SERIF}", "Noto Serif", "DejaVu Serif", serif; font-weight: 400; }}
.muted {{ color: {MUTED}; }}
.faint {{ color: {FAINT}; }}
.gold {{ color: {GOLD}; }}
.ember {{ color: {EMBER}; }}
button {{ background: none; border: none; box-shadow: none; text-shadow: none; color: {IVORY}; min-height: 0; min-width: 0;
  border-radius: 99px; padding: 8px 16px; font-size: 13.5px; font-weight: 500; transition: background 160ms, color 160ms; }}
button:hover {{ background: alpha({IVORY}, .07); }}
button:active {{ background: alpha({IVORY}, .11); }}
button:focus-visible {{ outline: 2px solid alpha({GOLD}, .7); outline-offset: 2px; }}
button.primary {{ background: {GOLD}; color: {INK}; font-weight: 600; }}
button.primary:hover {{ background: {LIGHT}; }}
button.danger {{ background: {DANGER}; color: {IVORY}; font-weight: 600; }}
button.danger:hover {{ background: {EMBER}; color: {INK}; }}
button.quiet {{ background: alpha({IVORY}, .07); }}
button.quiet:hover {{ background: alpha({IVORY}, .12); }}
button.icon {{ padding: 7px; color: {MUTED}; }}
button.icon:hover {{ color: {IVORY}; }}
button.icon.muted-on {{ color: {EMBER}; }}
button.primary.icon, button.primary.icon:hover {{ color: {INK}; }}
button.chip {{ padding: 4px 11px; font-size: 12px; color: {MUTED}; background: alpha({IVORY}, .055);
  border: 1px solid alpha({IVORY}, .08); border-radius: 99px; }}
button.chip:hover {{ color: {IVORY}; background: alpha({IVORY}, .10); }}
button.chip.active {{ color: {INK}; background: {GOLD}; border-color: {GOLD}; font-weight: 600; }}
button.open-muse {{ padding: 5px 12px; font-size: 12.5px; color: {LIGHT}; background: alpha({GOLD}, .14);
  border: 1px solid alpha({GOLD}, .35); border-radius: 99px; }}
button.open-muse:hover {{ background: alpha({GOLD}, .24); }}
entry, text {{ caret-color: {GOLD}; }}
entry {{ background: alpha({IVORY}, .055); color: {IVORY}; border: 1px solid alpha({IVORY}, .09); border-radius: 14px;
  box-shadow: none; padding: 9px 14px; font-size: 14px; min-height: 22px; }}
entry:focus-within {{ border-color: alpha({GOLD}, .55); outline: none; }}
entry > text > placeholder {{ color: {FAINT}; }}
selection {{ background: alpha({GOLD}, .35); color: {IVORY}; }}
scrollbar {{ background: none; border: none; }}
scrollbar slider {{ background: alpha({IVORY}, .2); min-width: 3px; min-height: 30px; border-radius: 9px; border: none; margin: 4px 2px; }}
scrollbar.vertical:hover slider {{ background: alpha({IVORY}, .34); }}
.scroll {{ margin-right: -16px; }}
"""


OVERLAY = CSS + f"""
window.nova, window.nova > * {{ background: none; box-shadow: none; border: none; }}
.sheet {{ color: {IVORY}; padding: 0 24px 22px 24px; }}
.head button.icon {{ padding: 8px; }}
.muse-says {{ font-size: 17.5px; line-height: 1.12; color: {IVORY}; }}
.you-say {{ font-size: 13.5px; color: {MUTED}; background: alpha({IVORY}, .06); border-radius: 15px 15px 4px 15px; padding: 7px 13px; }}
.went-wrong {{ font-size: 14px; color: {EMBER}; }}
.question {{ font-size: 22px; line-height: 1.08; color: {IVORY}; }}
.words {{ font-size: 14.5px; line-height: 1.24; color: {IVORY}; }}
.hint {{ font-size: 12px; color: {FAINT}; }}
.badge {{ font-size: 11.5px; font-weight: 600; color: {LIGHT}; background: alpha({GOLD}, .18);
  border-radius: 99px; padding: 2px 9px; }}
.danger-banner {{ background: alpha({DANGER}, .18); border: 1px solid alpha({EMBER}, .48);
  border-radius: 12px; padding: 8px 12px; color: {EMBER}; font-size: 12.5px; font-weight: 600; }}
.detail-box {{ background: alpha(black, .34); border: 1px solid alpha({IVORY}, .08); border-radius: 12px; padding: 10px 13px; }}
.mono {{ font-family: "JetBrains Mono", "Noto Sans Mono", "DejaVu Sans Mono", monospace; font-size: 12.5px; line-height: 1.28; color: {IVORY}; }}
.token-pill {{ font-family: "JetBrains Mono", "Noto Sans Mono", "DejaVu Sans Mono", monospace; font-size: 11.5px;
  color: {MUTED}; background: alpha({IVORY}, .055); border: 1px solid alpha({IVORY}, .08);
  border-radius: 99px; padding: 3px 10px; }}
.chips {{ padding: 2px 0; }}
"""


def apply(Gtk, display, css):
    provider = Gtk.CssProvider()
    if hasattr(provider, "load_from_string"):
        provider.load_from_string(css)
    else:
        provider.load_from_data(css.encode())
    Gtk.StyleContext.add_provider_for_display(display, provider, Gtk.STYLE_PROVIDER_PRIORITY_USER + 1)
