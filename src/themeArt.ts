// Dynamic SVG artwork, CSS variable synthesis, and browser-side image color
// extraction for the adaptive `wallpaper` theme.

export type WallpaperTheme = {
  source: string;
  wallpaper: string | null;
  canvas: string;
  panel: string;
  raised: string;
  high: string;
  text: string;
  soft: string;
  faint: string;
  primary: string;
  secondary: string;
  tertiary: string;
  primary_container: string;
  secondary_container: string;
  tertiary_container: string;
  error: string;
};

const COMPACT_FIELDS = [
  "canvas",
  "panel",
  "raised",
  "high",
  "text",
  "soft",
  "faint",
  "primary",
  "secondary",
  "tertiary",
  "primary_container",
  "secondary_container",
  "tertiary_container",
  "error",
] as const;

function validHex(raw: string): string | null {
  const clean = raw.trim().replace(/^#/, "");
  return /^[0-9a-fA-F]{6}$/.test(clean) ? `#${clean.toLowerCase()}` : null;
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace(/^#/, "");
  const n = parseInt(clean, 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function rgbToHex(r: number, g: number, b: number): string {
  const to = (v: number) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, "0");
  return `#${to(r)}${to(g)}${to(b)}`;
}

function rgba(hex: string, alpha: number): string {
  const [r, g, b] = hexToRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rf = r / 255;
  const gf = g / 255;
  const bf = b / 255;
  const max = Math.max(rf, gf, bf);
  const min = Math.min(rf, gf, bf);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rf) h = ((gf - bf) / d + (gf < bf ? 6 : 0)) / 6;
  else if (max === gf) h = ((bf - rf) / d + 2) / 6;
  else h = ((rf - gf) / d + 4) / 6;
  return [h * 360, s, l];
}

function hslToHex(hDeg: number, s: number, l: number): string {
  const h = (((hDeg % 360) + 360) % 360) / 360;
  const sc = Math.max(0, Math.min(1, s));
  const lc = Math.max(0, Math.min(1, l));
  if (sc === 0) {
    const v = lc * 255;
    return rgbToHex(v, v, v);
  }
  const q = lc < 0.5 ? lc * (1 + sc) : lc + sc - lc * sc;
  const p = 2 * lc - q;
  const hue = (t: number) => {
    let tc = t;
    if (tc < 0) tc += 1;
    if (tc > 1) tc -= 1;
    if (tc < 1 / 6) return p + (q - p) * 6 * tc;
    if (tc < 1 / 2) return q;
    if (tc < 2 / 3) return p + (q - p) * (2 / 3 - tc) * 6;
    return p;
  };
  return rgbToHex(hue(h + 1 / 3) * 255, hue(h) * 255, hue(h - 1 / 3) * 255);
}

function mixHex(a: string, b: string, t: number): string {
  const [ar, ag, ab] = hexToRgb(a);
  const [br, bg, bb] = hexToRgb(b);
  return rgbToHex(ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t);
}

function clampLuminance(hex: string, minL: number, maxL: number): string {
  const [r, g, b] = hexToRgb(hex);
  const [h, s, l] = rgbToHsl(r, g, b);
  if (l >= minL && l <= maxL) return hex;
  return hslToHex(h, s, Math.max(minL, Math.min(maxL, l)));
}

function toDataUrl(svg: string): string {
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
}

export function wallpaperSilkSvg(p: WallpaperTheme): string {
  const bg = clampLuminance(p.canvas, 0.03, 0.14);
  const p1 = p.primary;
  const p2 = p.secondary;
  const p3 = p.tertiary;
  const c1 = p.primary_container;
  const c2 = p.secondary_container;
  const light = p.text;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1920 900" preserveAspectRatio="xMidYMid slice">
<defs>
  <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="${c2}"/>
    <stop offset="0.55" stop-color="${bg}"/>
    <stop offset="1" stop-color="${c1}"/>
  </linearGradient>
  <linearGradient id="w1" x1="0" y1="0" x2="1" y2="0.6">
    <stop offset="0" stop-color="${p3}" stop-opacity="0.82"/>
    <stop offset="0.45" stop-color="${p2}" stop-opacity="0.9"/>
    <stop offset="1" stop-color="${c2}" stop-opacity="0.95"/>
  </linearGradient>
  <linearGradient id="w2" x1="0.1" y1="0" x2="0.9" y2="1">
    <stop offset="0" stop-color="${light}" stop-opacity="0.92"/>
    <stop offset="0.52" stop-color="${p1}" stop-opacity="0.85"/>
    <stop offset="1" stop-color="${c1}" stop-opacity="0.95"/>
  </linearGradient>
  <linearGradient id="w3" x1="0" y1="0.2" x2="1" y2="0.9">
    <stop offset="0" stop-color="${p1}" stop-opacity="0.92"/>
    <stop offset="0.5" stop-color="${light}" stop-opacity="0.86"/>
    <stop offset="1" stop-color="${p3}" stop-opacity="0.9"/>
  </linearGradient>
  <radialGradient id="sheen" cx="0.28" cy="0.26" r="0.48">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0.55"/>
    <stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
  </radialGradient>
  <radialGradient id="sheen2" cx="0.78" cy="0.54" r="0.42">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0.42"/>
    <stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
  </radialGradient>
</defs>
<rect width="1920" height="900" fill="url(#bg)"/>
<path d="M-80 260 C300 40, 620 420, 1020 180 C1380 -40, 1680 120, 2000 30 L2000 940 L-80 940 Z" fill="url(#w1)"/>
<path d="M-80 430 C260 110, 560 90, 920 340 C1280 580, 1620 160, 2000 320 L2000 940 L-80 940 Z" fill="url(#w2)"/>
<path d="M-80 580 C280 390, 660 660, 1060 450 C1420 260, 1700 380, 2000 520 L2000 940 L-80 940 Z" fill="url(#w3)"/>
<path d="M-80 430 C260 110, 560 90, 920 340 C1280 580, 1620 160, 2000 320 L2000 940 L-80 940 Z" fill="url(#sheen)" opacity="0.75"/>
<path d="M680 920 C980 520, 1340 280, 1680 420 C1830 480, 1920 560, 2000 620 L2000 940 L680 940 Z" fill="${p1}" fill-opacity="0.72"/>
<ellipse cx="1490" cy="480" rx="520" ry="260" fill="url(#sheen2)" opacity="0.7"/>
</svg>`;
}

export function wallpaperRibbonSvg(p: WallpaperTheme): string {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1500 420" fill="none">
<defs>
  <linearGradient id="rb" x1="0" y1="0" x2="1" y2="0">
    <stop offset="0" stop-color="${p.primary_container}"/>
    <stop offset="0.22" stop-color="${p.primary}"/>
    <stop offset="0.5" stop-color="${p.text}"/>
    <stop offset="0.78" stop-color="${p.secondary}"/>
    <stop offset="1" stop-color="${p.tertiary}"/>
  </linearGradient>
</defs>
<path d="M-20 215 C190 70, 360 350, 560 220 C760 90, 920 340, 1140 190 C1300 85, 1410 210, 1520 175" stroke="url(#rb)" stroke-width="46" stroke-linecap="round" opacity="0.88"/>
<path d="M-20 245 C210 105, 390 365, 595 205 C790 55, 960 330, 1185 165 C1330 60, 1425 225, 1520 195" stroke="url(#rb)" stroke-width="20" stroke-linecap="round" opacity="0.58"/>
<path d="M-20 195 C180 50, 340 315, 540 240 C755 155, 910 355, 1125 215 C1285 110, 1400 185, 1520 155" stroke="#ffffff" stroke-width="4" stroke-linecap="round" opacity="0.45"/>
</svg>`;
}

export function wallpaperGemSvg(p: WallpaperTheme, variant: 1 | 2): string {
  if (variant === 1) {
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 320">
<defs>
  <radialGradient id="g1" cx="0.38" cy="0.32" r="0.72">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0.95"/>
    <stop offset="0.32" stop-color="${p.primary}"/>
    <stop offset="0.82" stop-color="${p.primary_container}"/>
    <stop offset="1" stop-color="${p.secondary_container}"/>
  </radialGradient>
  <linearGradient id="p1" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="${p.text}" stop-opacity="0.88"/>
    <stop offset="0.5" stop-color="${p.primary}"/>
    <stop offset="1" stop-color="${p.primary_container}"/>
  </linearGradient>
</defs>
<g transform="translate(160 160)">
  <path d="M0 -138 C64 -92, 118 -24, 128 52 C88 118, -88 118, -128 52 C-118 -24, -64 -92, 0 -138 Z" fill="url(#g1)"/>
  <path d="M0 -122 C54 -60, 108 16, 86 92 C30 124, -30 124, -86 92 C-108 16, -54 -60, 0 -122 Z" fill="url(#p1)" opacity="0.78" transform="rotate(28)"/>
  <path d="M0 -122 C54 -60, 108 16, 86 92 C30 124, -30 124, -86 92 C-108 16, -54 -60, 0 -122 Z" fill="url(#p1)" opacity="0.72" transform="rotate(-28)"/>
  <ellipse cx="0" cy="-28" rx="44" ry="56" fill="#ffffff" fill-opacity="0.3"/>
  <circle cx="0" cy="-10" r="24" fill="${p.secondary}" fill-opacity="0.82"/>
  <circle cx="-8" cy="-18" r="9" fill="#ffffff" fill-opacity="0.75"/>
</g>
</svg>`;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 320">
<defs>
  <radialGradient id="orb" cx="0.34" cy="0.28" r="0.76">
    <stop offset="0" stop-color="#ffffff" stop-opacity="0.92"/>
    <stop offset="0.28" stop-color="${p.secondary}"/>
    <stop offset="0.68" stop-color="${p.tertiary}"/>
    <stop offset="1" stop-color="${p.secondary_container}"/>
  </radialGradient>
  <linearGradient id="rim" x1="0" y1="1" x2="1" y2="0">
    <stop offset="0" stop-color="${p.primary}" stop-opacity="0.72"/>
    <stop offset="0.55" stop-color="${p.primary}" stop-opacity="0"/>
  </linearGradient>
</defs>
<circle cx="160" cy="160" r="142" fill="url(#orb)"/>
<circle cx="160" cy="160" r="142" fill="url(#rim)"/>
<ellipse cx="116" cy="96" rx="44" ry="26" fill="#ffffff" fill-opacity="0.62" transform="rotate(-26 116 96)"/>
<ellipse cx="222" cy="108" rx="18" ry="12" fill="#ffffff" fill-opacity="0.45" transform="rotate(30 222 108)"/>
</svg>`;
}

export function wallpaperCssRules(raw: WallpaperTheme): string {
  // Clamp surface lightness down and text lightness up so readability never breaks.
  const canvas = clampLuminance(raw.canvas, 0.03, 0.10);
  const panel = clampLuminance(raw.panel, 0.06, 0.14);
  const raised = clampLuminance(raw.raised, 0.09, 0.18);
  const high = clampLuminance(raw.high, 0.16, 0.27);
  const text = clampLuminance(raw.text, 0.88, 0.98);
  const soft = clampLuminance(raw.soft, 0.72, 0.86);
  const faint = clampLuminance(raw.faint, 0.56, 0.72);
  const primary = clampLuminance(raw.primary, 0.68, 0.86);
  const secondary = clampLuminance(raw.secondary, 0.68, 0.85);
  const tertiary = clampLuminance(raw.tertiary, 0.68, 0.86);
  const pContainer = clampLuminance(raw.primary_container, 0.18, 0.34);
  const sContainer = clampLuminance(raw.secondary_container, 0.16, 0.32);
  const tContainer = clampLuminance(raw.tertiary_container, 0.18, 0.34);
  const error = clampLuminance(raw.error, 0.68, 0.86);
  const good = mixHex(secondary, "#8fe0bb", 0.45);
  const muse4 = mixHex(primary, secondary, 0.5);
  const muse5 = mixHex(primary, tertiary, 0.45);
  const muse6 = mixHex(secondary, text, 0.35);

  const safe: WallpaperTheme = {
    ...raw,
    canvas,
    panel,
    raised,
    high,
    text,
    soft,
    faint,
    primary,
    secondary,
    tertiary,
    primary_container: pContainer,
    secondary_container: sContainer,
    tertiary_container: tContainer,
    error,
  };

  const silk = toDataUrl(wallpaperSilkSvg(safe));
  const ribbon = toDataUrl(wallpaperRibbonSvg(safe));
  const gem1 = toDataUrl(wallpaperGemSvg(safe, 1));
  const gem2 = toDataUrl(wallpaperGemSvg(safe, 2));

  return `[data-theme="wallpaper"] {
  --canvas: ${canvas}; --panel: ${panel}; --raised: ${raised}; --high: ${high};
  --line: ${rgba(text, 0.09)}; --edge: ${rgba(text, 0.2)};
  --text: ${text}; --soft: ${soft}; --faint: ${faint};
  --wait: ${text}; --bad: ${error}; --good: ${good}; --focus: ${primary};
  --ink-on-hue: ${canvas};
  --muse-1: ${primary}; --muse-2: ${secondary}; --muse-3: ${tertiary};
  --muse-4: ${muse4}; --muse-5: ${muse5}; --muse-6: ${muse6};
  --glass: ${rgba(canvas, 0.82)}; --scrim: ${rgba(canvas, 0.8)};
  --prime-1: ${primary}; --prime-2: ${text}; --prime-3: ${secondary};
  --blend: linear-gradient(90deg, ${pContainer}, ${primary}, ${text}, ${secondary}, ${tertiary}, ${sContainer});
  --bubble: linear-gradient(100deg, ${pContainer}, ${sContainer});
  --sky: linear-gradient(180deg, ${primary}, ${text});
  --veil: linear-gradient(90deg, ${rgba(canvas, 0.86)}, ${rgba(canvas, 0.62)} 36%, ${rgba(canvas, 0)} 78%), linear-gradient(180deg, ${rgba(canvas, 0.14)}, ${rgba(canvas, 0)} 45%, ${rgba(canvas, 0.62)});
  --aura:
    radial-gradient(900px 620px at 4% 0%, ${rgba(pContainer, 0.72)}, transparent 72%),
    radial-gradient(1000px 700px at 100% 6%, ${rgba(sContainer, 0.68)}, transparent 72%),
    radial-gradient(900px 600px at 60% 108%, ${rgba(tContainer, 0.56)}, transparent 72%), ${canvas};
  --silk: ${silk}; --valley: ${silk}; --ribbon: ${ribbon};
  --gem-1: ${gem1}; --gem-2: ${gem2};
  --sans: "Outfit Variable", system-ui, sans-serif;
  --display: "Outfit Variable", system-ui, sans-serif; --display-weight: 300; --track: -0.03em;
  --title: "Outfit Variable", system-ui, sans-serif; --title-weight: 400;
  --r-s: 8px; --r: 14px; --r-l: 16px; --r-xl: 22px;
}`;
}

export function parseCompactWallpaper(c: string | null): WallpaperTheme | null {
  if (!c) return null;
  const parts = c.split(",");
  if (parts.length !== COMPACT_FIELDS.length) return null;
  const hexes = parts.map(validHex);
  if (hexes.some((h) => h === null)) return null;
  const out: Record<string, string | null> = { source: "matugen", wallpaper: null };
  COMPACT_FIELDS.forEach((field, i) => {
    out[field] = hexes[i];
  });
  return out as WallpaperTheme;
}

/** Browser-side dominant-color extraction for manually picked images (works
    even without `matugen` or inside `npm run dev` browser preview). */
export async function extractPaletteFromImageFile(file: File): Promise<WallpaperTheme> {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("Could not decode image"));
      el.src = url;
    });
    const size = 48;
    const canvasEl = document.createElement("canvas");
    canvasEl.width = size;
    canvasEl.height = size;
    const ctx = canvasEl.getContext("2d");
    if (!ctx) throw new Error("Canvas 2D unavailable");
    ctx.drawImage(img, 0, 0, size, size);
    const data = ctx.getImageData(0, 0, size, size).data;

    const bins = new Float64Array(12);
    const satSum = new Float64Array(12);
    const hueX = new Float64Array(12);
    const hueY = new Float64Array(12);
    let total = 0;

    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] < 128) continue;
      const [h, s, l] = rgbToHsl(data[i], data[i + 1], data[i + 2]);
      if (l < 0.06 || l > 0.94 || s < 0.12) continue;
      const weight = s * Math.max(0.15, 1 - Math.abs(l - 0.5) * 1.4);
      const idx = Math.min(11, Math.floor(h / 30));
      bins[idx] += weight;
      satSum[idx] += s * weight;
      const rad = (h * Math.PI) / 180;
      hueX[idx] += Math.cos(rad) * weight;
      hueY[idx] += Math.sin(rad) * weight;
      total += weight;
    }

    let primaryH = 220;
    let primaryS = 0.05;
    let secondaryH = 220;
    let secondaryS = 0.05;

    if (total > 1e-3) {
      let best = 0;
      for (let i = 1; i < 12; i++) {
        if (bins[i] > bins[best]) best = i;
      }
      primaryH = ((Math.atan2(hueY[best], hueX[best]) * 180) / Math.PI + 360) % 360;
      primaryS = Math.max(0.18, Math.min(0.76, satSum[best] / bins[best]));

      let sec = -1;
      let secScore = 0;
      for (let i = 0; i < 12; i++) {
        const diff = Math.min(Math.abs(i - best), 12 - Math.abs(i - best));
        if (diff >= 2 && bins[i] > secScore) {
          secScore = bins[i];
          sec = i;
        }
      }
      if (sec >= 0 && secScore > 0.05 * bins[best]) {
        secondaryH = ((Math.atan2(hueY[sec], hueX[sec]) * 180) / Math.PI + 360) % 360;
        secondaryS = Math.max(0.18, Math.min(0.7, satSum[sec] / bins[sec]));
      } else {
        secondaryH = (primaryH + 155) % 360;
        secondaryS = Math.max(0.16, primaryS * 0.75);
      }
    }

    const surfS = Math.max(0.04, Math.min(0.2, primaryS * 0.22));
    const accentS = Math.max(0.06, Math.min(0.72, primaryS));
    const secS = Math.max(0.06, Math.min(0.62, secondaryS));
    const tertH = (primaryH + 62) % 360;

    return {
      source: "custom",
      wallpaper: file.name,
      canvas: hslToHex(primaryH, surfS, 0.055),
      panel: hslToHex(primaryH, surfS, 0.095),
      raised: hslToHex(primaryH, surfS, 0.135),
      high: hslToHex(primaryH, surfS * 0.85, 0.22),
      text: hslToHex(primaryH, Math.min(0.14, surfS * 0.6), 0.94),
      soft: hslToHex(primaryH, Math.min(0.12, surfS * 0.5), 0.8),
      faint: hslToHex(primaryH, Math.min(0.1, surfS * 0.4), 0.64),
      primary: hslToHex(primaryH, accentS, 0.78),
      secondary: hslToHex(secondaryH, secS, 0.76),
      tertiary: hslToHex(tertH, Math.max(0.06, Math.min(0.66, accentS * 0.85)), 0.78),
      primary_container: hslToHex(primaryH, Math.max(0.06, Math.min(0.48, accentS * 0.68)), 0.24),
      secondary_container: hslToHex(secondaryH, Math.max(0.06, Math.min(0.44, secS * 0.62)), 0.22),
      tertiary_container: hslToHex(tertH, Math.max(0.06, Math.min(0.42, accentS * 0.6)), 0.24),
      error: "#ffb4ab",
    };
  } finally {
    URL.revokeObjectURL(url);
  }
}
