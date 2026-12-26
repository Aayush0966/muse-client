// Voice AI dictation card & particle-to-text waveform visualizer.
// Supports both dot-matrix halftone (Dots) and dense ASCII glyph (ASCII)
// audio-reactive waveforms, with glowing particles arcing off the wave crest
// directly into each newly materializing word.

export type VoicePhase = "idle" | "connecting" | "listening" | "stopping";
export type VoiceStyle = "dots" | "ascii";

const STYLE_KEY = "muse.voice.style";
const ASCII_RAMP = " .:+*$B8MW&%@#";
const BAND_COUNT = 16;

type RGB = [number, number, number];

type Particle = {
  sx: number;
  sy: number;
  cx: number;
  cy: number;
  tx: number;
  ty: number;
  t: number;
  speed: number;
  size: number;
  glyph: string;
  tint: number; // 0 = bright/pearl, 1 = prime1, 2 = prime3/hue
};

export type VoiceUIOptions = {
  card: HTMLElement;
  composer: HTMLElement;
  canvas: HTMLCanvasElement;
  transcript: HTMLElement;
  statusDot: HTMLElement;
  statusText: HTMLElement;
  timer: HTMLElement;
  styleButtons: HTMLButtonElement[];
  cancelButton: HTMLButtonElement;
  sendButton: HTMLButtonElement;
  stopButton: HTMLButtonElement;
  onStop: () => void;
  onCancel: () => void;
  onSend: () => void;
};

export type VoiceUI = {
  open: (beforeText: string) => void;
  close: () => void;
  setPhase: (phase: VoicePhase, label?: string) => void;
  setLevel: (level: number, bands: number[]) => void;
  setText: (spoken: string) => void;
  getPhase: () => VoicePhase;
};

function parseCssColor(raw: string, fallback: RGB): RGB {
  const s = raw.trim();
  if (!s) return fallback;
  if (s.startsWith("#")) {
    const hex = s.slice(1);
    if (hex.length === 3) {
      return [
        parseInt(hex[0] + hex[0], 16),
        parseInt(hex[1] + hex[1], 16),
        parseInt(hex[2] + hex[2], 16),
      ];
    }
    if (hex.length >= 6) {
      return [
        parseInt(hex.slice(0, 2), 16),
        parseInt(hex.slice(2, 4), 16),
        parseInt(hex.slice(4, 6), 16),
      ];
    }
  }
  const m = s.match(/rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)/i);
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
  return fallback;
}

function mixRgb(a: RGB, b: RGB, t: number): RGB {
  const k = Math.max(0, Math.min(1, t));
  return [
    Math.round(a[0] + (b[0] - a[0]) * k),
    Math.round(a[1] + (b[1] - a[1]) * k),
    Math.round(a[2] + (b[2] - a[2]) * k),
  ];
}

function rgba(c: RGB, a: number): string {
  return `rgba(${c[0]},${c[1]},${c[2]},${Math.max(0, Math.min(1, a)).toFixed(3)})`;
}

function formatElapsed(ms: number): string {
  const secs = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function createVoiceUI(opts: VoiceUIOptions): VoiceUI {
  const {
    card,
    composer,
    canvas,
    transcript,
    statusDot,
    statusText,
    timer,
    styleButtons,
    cancelButton,
    sendButton,
    stopButton,
  } = opts;
  const ctx = canvas.getContext("2d");

  let phase: VoicePhase = "idle";
  let statusOverride = "";
  let style: VoiceStyle = localStorage.getItem(STYLE_KEY) === "ascii" ? "ascii" : "dots";
  let beforeText = "";
  let spokenWords: string[] = [];
  let listeningSince: number | null = null;
  let timerHandle = 0;
  let rafHandle = 0;
  let lastFrame = 0;
  let simTime = 0;

  let targetLevel = 0;
  let smoothLevel = 0;
  const targetBands = new Float32Array(BAND_COUNT);
  const smoothBands = new Float32Array(BAND_COUNT);
  let particles: Particle[] = [];
  let particleCooldown = 0;

  // Theme colors resolved from CSS tokens so every Muse theme looks native.
  let palette = {
    bright: [255, 255, 255] as RGB,
    prime1: [255, 159, 182] as RGB,
    prime2: [253, 241, 243] as RGB,
    prime3: [165, 235, 205] as RGB,
    hue: [165, 235, 205] as RGB,
    faint: [179, 178, 177] as RGB,
  };

  let caretEl: HTMLSpanElement | null = null;
  let cardWidth = 0;
  let cardHeight = 0;
  let waveSpaceHeight = 0;
  const waveSpace = card.querySelector<HTMLElement>(".voice-wave-space");

  const reducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  function readPalette() {
    const cs = getComputedStyle(card);
    palette = {
      bright: parseCssColor(cs.getPropertyValue("--bright"), [255, 255, 255]),
      prime1: parseCssColor(cs.getPropertyValue("--prime-1"), [255, 159, 182]),
      prime2: parseCssColor(cs.getPropertyValue("--prime-2"), [253, 241, 243]),
      prime3: parseCssColor(cs.getPropertyValue("--prime-3"), [165, 235, 205]),
      hue: parseCssColor(cs.getPropertyValue("--hue"), [165, 235, 205]),
      faint: parseCssColor(cs.getPropertyValue("--faint"), [179, 178, 177]),
    };
  }

  function applyStyleUI() {
    for (const btn of styleButtons) {
      btn.setAttribute("aria-pressed", String(btn.dataset.voiceStyle === style));
    }
    card.dataset.voiceStyle = style;
  }

  for (const btn of styleButtons) {
    btn.addEventListener("click", (event) => {
      if (!event.isTrusted) return;
      const next = btn.dataset.voiceStyle === "ascii" ? "ascii" : "dots";
      if (next === style) return;
      style = next;
      localStorage.setItem(STYLE_KEY, style);
      applyStyleUI();
    });
  }
  applyStyleUI();

  cancelButton.addEventListener("click", (event) => {
    if (event.isTrusted) opts.onCancel();
  });
  stopButton.addEventListener("click", (event) => {
    if (event.isTrusted) opts.onStop();
  });
  sendButton.addEventListener("click", (event) => {
    if (event.isTrusted) opts.onSend();
  });

  function resizeCanvas() {
    const rect = card.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    cardWidth = rect.width;
    cardHeight = rect.height;
    waveSpaceHeight = waveSpace?.getBoundingClientRect().height ?? 0;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = Math.round(rect.width * dpr);
    const h = Math.round(rect.height * dpr);
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    if (ctx) {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    }
  }

  const ro = new ResizeObserver(() => {
    if (phase !== "idle") resizeCanvas();
  });
  ro.observe(card);
  window.addEventListener("resize", () => {
    if (phase !== "idle") resizeCanvas();
  });

  function waveMetrics(): { bottom: number; height: number } {
    const pad = cardWidth < 340 ? 6 : 10;
    const bottom = Math.max(24, cardHeight - pad);
    const maxFromSpace = waveSpaceHeight > 0 ? waveSpaceHeight + 6 : Math.min(82, cardHeight * 0.44);
    const height = Math.max(34, Math.min(82, maxFromSpace, cardHeight * 0.5));
    return { bottom, height };
  }

  /** Target (x, y) inside the card where newly materialized words appear. */
  function caretTarget(): { x: number; y: number } {
    const cardRect = card.getBoundingClientRect();
    const waveReserve = Math.max(44, waveSpaceHeight + 12);
    if (caretEl && caretEl.isConnected) {
      const r = caretEl.getBoundingClientRect();
      if (r.width >= 0 && r.height > 0 && cardRect.width > 0) {
        const maxX = Math.max(18, cardRect.width - 18);
        const maxY = Math.max(18, cardRect.height - waveReserve);
        return {
          x: Math.max(16, Math.min(maxX, r.left - cardRect.left + 4)),
          y: Math.max(16, Math.min(maxY, r.top - cardRect.top + r.height * 0.55)),
        };
      }
    }
    return { x: Math.min(110, Math.max(24, cardWidth * 0.18)), y: Math.min(34, Math.max(18, cardHeight - waveReserve)) };
  }

  function spawnParticles(count: number, boost = 1) {
    if (reducedMotion() || cardWidth <= 0 || cardHeight <= 0) return;
    const target = caretTarget();
    const { bottom: waveBaseY, height: waveMaxH } = waveMetrics();
    for (let i = 0; i < count; i++) {
      if (particles.length >= 64) particles.shift();
      // Concentrate spawn points around the luminous central mound crest.
      const u = 0.22 + Math.random() * 0.56;
      const sx = u * cardWidth;
      const bandIdx = Math.min(BAND_COUNT - 1, Math.floor(Math.abs(u - 0.5) * 2 * BAND_COUNT));
      const bandEnergy = Math.max(smoothLevel, smoothBands[bandIdx] ?? 0);
      const bell = Math.exp(-Math.pow((u - 0.5) / 0.26, 2));
      const moundH = waveMaxH * bell * (0.35 + bandEnergy * 0.72);
      const sy = waveBaseY - moundH * (0.45 + Math.random() * 0.55);

      const spreadX = (Math.random() - 0.5) * 18;
      const spreadY = (Math.random() - 0.5) * 10;
      const tx = target.x + spreadX;
      const ty = target.y + spreadY;

      // Graceful upward curve leaning toward the transcript caret.
      const cx = (sx * 0.55 + tx * 0.45) + (Math.random() - 0.5) * 48;
      const cy = Math.min(sy, ty) + (sy - ty) * (0.28 + Math.random() * 0.22) - 10;

      const glyphs = "@#%&WM8*$+:.";
      particles.push({
        sx,
        sy,
        cx,
        cy,
        tx,
        ty,
        t: 0,
        speed: (1.25 + Math.random() * 0.85) * boost,
        size: 1.5 + Math.random() * 1.9,
        glyph: glyphs[Math.floor(Math.random() * glyphs.length)],
        tint: Math.random(),
      });
    }
  }

  function renderTranscript(spoken: string) {
    const trimmed = spoken.trim();
    const nextWords = trimmed ? trimmed.split(/\s+/) : [];
    const hasSpoken = nextWords.length > 0;
    const hasAnything = hasSpoken || beforeText.trim().length > 0;
    sendButton.hidden = !hasAnything || phase === "connecting";

    // Preserve already-settled word spans and only animate newly added/changed words.
    let prefix = 0;
    while (prefix < spokenWords.length && prefix < nextWords.length && spokenWords[prefix] === nextWords[prefix]) {
      prefix++;
    }
    const grew = nextWords.length > prefix;
    spokenWords = nextWords;

    const existingPlaceholder = transcript.querySelector(".voice-placeholder");
    if (!hasSpoken && !beforeText.trim()) {
      const label =
        phase === "connecting"
          ? "Connecting mic…"
          : phase === "stopping"
            ? "Finishing…"
            : "Listening…";
      if (existingPlaceholder) {
        existingPlaceholder.textContent = label;
        existingPlaceholder.classList.toggle("connecting", phase === "connecting");
      } else {
        transcript.replaceChildren();
        const ph = document.createElement("span");
        ph.className = `voice-placeholder${phase === "connecting" ? " connecting" : ""}`;
        ph.textContent = label;
        caretEl = document.createElement("span");
        caretEl.className = "voice-caret";
        transcript.append(ph, caretEl);
      }
      return;
    }

    if (existingPlaceholder || !caretEl || !caretEl.isConnected) {
      transcript.replaceChildren();
      if (beforeText.trim()) {
        const pre = document.createElement("span");
        pre.className = "voice-before";
        pre.textContent = beforeText + (/\s$/.test(beforeText) ? "" : " ");
        transcript.append(pre);
      }
      caretEl = document.createElement("span");
      caretEl.className = "voice-caret";
      transcript.append(caretEl);
    }

    const existingWords = [...transcript.querySelectorAll<HTMLSpanElement>(".voice-word")];
    // Trim diverging tail words (when interim ASR refines a trailing word).
    for (let i = existingWords.length - 1; i >= prefix; i--) {
      existingWords[i].remove();
    }
    for (let i = prefix; i < nextWords.length; i++) {
      const span = document.createElement("span");
      span.className = "voice-word fresh";
      span.textContent = (i === 0 ? "" : " ") + nextWords[i];
      transcript.insertBefore(span, caretEl);
    }
    transcript.scrollTop = transcript.scrollHeight;

    if (grew) {
      const added = Math.min(4, nextWords.length - prefix);
      spawnParticles(6 + added * 4, 1.18);
    }
  }

  function updateStatusUI() {
    card.dataset.voicePhase = phase;
    composer.dataset.voicePhase = phase;
    statusDot.className = `voice-dot ${phase}`;
    if (phase === "connecting") {
      statusText.textContent = "Connecting";
      timer.textContent = "";
      timer.hidden = true;
    } else if (phase === "listening") {
      statusText.textContent = "";
      timer.hidden = false;
      timer.textContent = formatElapsed(listeningSince ? Date.now() - listeningSince : 0);
    } else if (phase === "stopping") {
      statusText.textContent = statusOverride || "Finishing";
      timer.hidden = !listeningSince;
    } else {
      statusText.textContent = "";
      timer.textContent = "";
      timer.hidden = true;
    }
    stopButton.disabled = phase === "stopping";
    sendButton.disabled = phase === "stopping";
    if (!spokenWords.length && !beforeText.trim()) {
      renderTranscript("");
    } else {
      sendButton.hidden = phase === "connecting";
    }
  }

  /** Compute mound height ratio (0..1) at horizontal coordinate u in [0, 1]. */
  function waveProfile(u: number, t: number): number {
    // Symmetric center-weighted envelope matching the iconic peaked voice mound.
    const dist = Math.abs(u - 0.5) * 2; // 0 at center, 1 at edges
    const bell = Math.exp(-Math.pow(dist / 0.54, 2.05));
    const flank = Math.exp(-Math.pow((dist - 0.52) / 0.28, 2)) * 0.24;
    const env = Math.min(1, bell + flank);

    if (phase === "connecting") {
      // Calm, unmistakable initialization ripple so it never fakes voice capture.
      const sweep = 0.5 + 0.5 * Math.sin(u * Math.PI * 3.2 - t * 4.2);
      return env * (0.14 + 0.16 * sweep);
    }

    if (phase === "stopping") {
      return env * (0.12 + smoothLevel * 0.35);
    }

    // Map real 16-band speech spectrum symmetrically across the mound (bass/vowels
    // lift the core, upper formants/consonants ripple outward along the flanks).
    const pos = Math.min(BAND_COUNT - 1.001, dist * (BAND_COUNT - 1));
    const idx = Math.floor(pos);
    const frac = pos - idx;
    const band = smoothBands[idx] * (1 - frac) + smoothBands[Math.min(BAND_COUNT - 1, idx + 1)] * frac;

    const idleBreath = 0.10 + 0.055 * Math.sin(u * 9.5 + t * 2.4) * Math.cos(u * 4.2 - t * 1.5);
    const harmonic = 0.5 + 0.5 * Math.sin(u * 18.0 - t * 6.8 + idx * 0.7);
    const voiceDrive = (band * 0.68 + smoothLevel * 0.48) * (0.78 + 0.22 * harmonic);
    return Math.min(1.0, env * (idleBreath + voiceDrive * 0.94));
  }

  function drawFrame(now: number) {
    if (phase === "idle") {
      rafHandle = 0;
      return;
    }
    const dt = lastFrame ? Math.min(0.05, (now - lastFrame) / 1000) : 0.016;
    lastFrame = now;
    simTime += dt;

    // Smooth real audio energy at 60fps for silk-smooth motion.
    const levelRate = targetLevel > smoothLevel ? 14 : 6.5;
    smoothLevel += (targetLevel - smoothLevel) * Math.min(1, dt * levelRate);
    // Gentle decay in case level events pause briefly.
    targetLevel *= Math.pow(0.28, dt);

    for (let i = 0; i < BAND_COUNT; i++) {
      const rate = targetBands[i] > smoothBands[i] ? 16 : 7.0;
      smoothBands[i] += (targetBands[i] - smoothBands[i]) * Math.min(1, dt * rate);
      targetBands[i] *= Math.pow(0.25, dt);
    }

    // Continuously emit subtle rising particles while the user is actively speaking.
    if (phase === "listening" && smoothLevel > 0.11 && !reducedMotion()) {
      particleCooldown -= dt;
      if (particleCooldown <= 0) {
        const burst = smoothLevel > 0.42 ? 3 : smoothLevel > 0.22 ? 2 : 1;
        spawnParticles(burst, 0.85 + smoothLevel * 0.55);
        particleCooldown = Math.max(0.045, 0.15 - smoothLevel * 0.1);
      }
    }

    if (ctx && cardWidth > 0 && cardHeight > 0) {
      ctx.clearRect(0, 0, cardWidth, cardHeight);

      const { bottom: waveBottom, height: waveHeight } = waveMetrics();

      // Subtle atmospheric aura glow under the active mound.
      const glowAlpha = phase === "connecting" ? 0.09 : 0.08 + smoothLevel * 0.22;
      const aura = ctx.createRadialGradient(
        cardWidth * 0.5,
        waveBottom + 8,
        8,
        cardWidth * 0.5,
        waveBottom - waveHeight * 0.22,
        cardWidth * 0.46,
      );
      aura.addColorStop(0, rgba(palette.prime1, glowAlpha));
      aura.addColorStop(0.5, rgba(palette.prime3, glowAlpha * 0.55));
      aura.addColorStop(1, "rgba(0,0,0,0)");
      ctx.fillStyle = aura;
      ctx.fillRect(0, waveBottom - waveHeight - 24, cardWidth, waveHeight + 36);

      if (style === "dots") {
        drawDotMatrix(ctx, cardWidth, waveBottom, waveHeight);
      } else {
        drawAsciiWave(ctx, cardWidth, waveBottom, waveHeight);
      }

      drawParticles(ctx, dt);
    }

    rafHandle = requestAnimationFrame(drawFrame);
  }

  function drawDotMatrix(c: CanvasRenderingContext2D, width: number, bottom: number, maxH: number) {
    const padX = width < 320 ? 10 : 16;
    const stepX = width < 300 ? 6.5 : 7.5;
    const stepY = maxH < 56 ? 6.4 : 7.2;
    const cols = Math.max(10, Math.floor((width - padX * 2) / stepX));
    const rows = Math.max(5, Math.floor(maxH / stepY));
    const startX = (width - (cols - 1) * stepX) * 0.5;

    for (let col = 0; col < cols; col++) {
      const u = cols > 1 ? col / (cols - 1) : 0.5;
      const x = startX + col * stepX;
      const profile = waveProfile(u, simTime);
      const colH = profile * rows;
      // Soft edge fade near left/right margins.
      const edgeFade = Math.sin(u * Math.PI);

      for (let row = 0; row < rows; row++) {
        const y = bottom - row * stepY;
        const distFromTop = colH - row;
        if (distFromTop < -0.35 && row > 0) continue;

        if (row === 0 && distFromTop <= 0.1) {
          // Subtle grounded baseline dots across the full pill width.
          c.fillStyle = rgba(palette.faint, 0.14 * (0.35 + 0.65 * edgeFade));
          c.beginPath();
          c.arc(x, y, 1.05, 0, Math.PI * 2);
          c.fill();
          continue;
        }

        // Intensity peaks near the luminous crest and softens toward the floor.
        const crestProximity = Math.max(0, 1 - Math.abs(distFromTop - 0.4) / 2.6);
        const verticalRatio = rows > 1 ? row / (rows - 1) : 0;
        const strength = Math.min(1, Math.max(0.12, (distFromTop / Math.max(1.2, colH)) * 0.55 + crestProximity * 0.65));

        const baseColor = mixRgb(palette.prime3, palette.prime1, 0.35 + 0.65 * Math.sin(u * Math.PI));
        const dotColor = mixRgb(baseColor, palette.bright, Math.min(1, crestProximity * 0.72 + verticalRatio * 0.4));
        const radius = 1.05 + strength * 1.45 + crestProximity * smoothLevel * 0.55;
        const alpha = (0.18 + strength * 0.78) * (0.35 + 0.65 * edgeFade);

        c.fillStyle = rgba(dotColor, alpha);
        c.beginPath();
        c.arc(x, y, radius, 0, Math.PI * 2);
        c.fill();
      }
    }
  }

  function drawAsciiWave(c: CanvasRenderingContext2D, width: number, bottom: number, maxH: number) {
    const padX = width < 320 ? 10 : 16;
    const stepX = width < 300 ? 7.4 : 8.4;
    const stepY = maxH < 56 ? 9.2 : 10.5;
    const cols = Math.max(10, Math.floor((width - padX * 2) / stepX));
    const rows = Math.max(4, Math.floor(maxH / stepY));
    const startX = (width - (cols - 1) * stepX) * 0.5;

    c.font = `600 10px ui-monospace, "JetBrains Mono", monospace`;
    c.textAlign = "center";
    c.textBaseline = "middle";

    for (let col = 0; col < cols; col++) {
      const u = cols > 1 ? col / (cols - 1) : 0.5;
      const x = startX + col * stepX;
      const profile = waveProfile(u, simTime);
      const colH = profile * rows;
      const edgeFade = Math.sin(u * Math.PI);

      for (let row = 0; row < rows; row++) {
        const y = bottom - row * stepY;
        const distFromTop = colH - row;
        if (distFromTop < -0.15 && row > 0) continue;

        if (row === 0 && distFromTop <= 0.15) {
          c.fillStyle = rgba(palette.faint, 0.18 * (0.35 + 0.65 * edgeFade));
          c.fillText(".", x, y);
          continue;
        }

        const crest = Math.max(0, 1 - Math.abs(distFromTop - 0.4) / 2.2);
        const density = Math.min(1, Math.max(0.08, (distFromTop / Math.max(1.2, colH)) * 0.6 + crest * 0.55 + smoothLevel * 0.2));
        // Subtle deterministic shimmer so ASCII glyphs flicker organically as audio moves.
        const shimmer = 0.08 * Math.sin(col * 3.1 + row * 5.7 + Math.floor(simTime * 14) * 1.9);
        const rampIdx = Math.max(
          1,
          Math.min(ASCII_RAMP.length - 1, Math.floor((density + shimmer) * (ASCII_RAMP.length - 1))),
        );
        const ch = ASCII_RAMP[rampIdx];

        const baseColor = mixRgb(palette.prime3, palette.prime1, 0.35 + 0.65 * Math.sin(u * Math.PI));
        const glyphColor = mixRgb(baseColor, palette.bright, Math.min(1, crest * 0.78 + (row / rows) * 0.35));
        const alpha = (0.22 + density * 0.74) * (0.35 + 0.65 * edgeFade);

        c.fillStyle = rgba(glyphColor, alpha);
        c.fillText(ch, x, y);
      }
    }
  }

  function drawParticles(c: CanvasRenderingContext2D, dt: number) {
    if (!particles.length) return;
    if (style === "ascii") {
      c.font = `600 9.5px ui-monospace, "JetBrains Mono", monospace`;
      c.textAlign = "center";
      c.textBaseline = "middle";
    }

    const alive: Particle[] = [];
    for (const p of particles) {
      p.t += dt * p.speed;
      if (p.t >= 1) continue;
      alive.push(p);

      // Ease-out cubic along quadratic Bezier arc into the materializing word.
      const e = 1 - Math.pow(1 - p.t, 2.2);
      const inv = 1 - e;
      const x = inv * inv * p.sx + 2 * inv * e * p.cx + e * e * p.tx;
      const y = inv * inv * p.sy + 2 * inv * e * p.cy + e * e * p.ty;

      // Fade in crisply as it lifts off the wave, dissolve gently into the text.
      const fadeIn = Math.min(1, p.t / 0.14);
      const fadeOut = p.t > 0.68 ? Math.max(0, 1 - (p.t - 0.68) / 0.32) : 1;
      const alpha = fadeIn * fadeOut * 0.92;

      const color =
        p.tint < 0.45
          ? palette.bright
          : p.tint < 0.75
            ? mixRgb(palette.prime1, palette.bright, 0.45)
            : mixRgb(palette.prime3, palette.bright, 0.45);

      if (style === "dots") {
        // Soft halo + crisp core dot.
        const r = p.size * (1 - e * 0.38);
        c.fillStyle = rgba(color, alpha * 0.28);
        c.beginPath();
        c.arc(x, y, r * 2.1, 0, Math.PI * 2);
        c.fill();

        c.fillStyle = rgba(color, alpha);
        c.beginPath();
        c.arc(x, y, r, 0, Math.PI * 2);
        c.fill();
      } else {
        c.fillStyle = rgba(color, alpha);
        c.fillText(p.glyph, x, y);
      }
    }
    particles = alive;
  }

  function startLoop() {
    if (rafHandle) return;
    lastFrame = 0;
    rafHandle = requestAnimationFrame(drawFrame);
  }

  function stopLoop() {
    if (rafHandle) {
      cancelAnimationFrame(rafHandle);
      rafHandle = 0;
    }
    clearInterval(timerHandle);
    timerHandle = 0;
    particles = [];
    smoothLevel = 0;
    targetLevel = 0;
    smoothBands.fill(0);
    targetBands.fill(0);
    if (ctx && cardWidth > 0 && cardHeight > 0) {
      ctx.clearRect(0, 0, cardWidth, cardHeight);
    }
  }

  return {
    open(before: string) {
      beforeText = before;
      spokenWords = [];
      listeningSince = null;
      phase = "connecting";
      statusOverride = "";
      composer.classList.add("dictating");
      card.hidden = false;
      readPalette();
      applyStyleUI();
      updateStatusUI();
      renderTranscript("");
      requestAnimationFrame(() => {
        resizeCanvas();
        startLoop();
      });
    },

    close() {
      phase = "idle";
      statusOverride = "";
      listeningSince = null;
      beforeText = "";
      spokenWords = [];
      composer.classList.remove("dictating");
      delete composer.dataset.voicePhase;
      card.hidden = true;
      stopLoop();
    },

    setPhase(next: VoicePhase, label?: string) {
      if (next === "idle") {
        this.close();
        return;
      }
      if (phase === "idle") return;
      phase = next;
      statusOverride = label ?? "";
      if (next === "listening" && listeningSince === null) {
        listeningSince = Date.now();
        clearInterval(timerHandle);
        timerHandle = window.setInterval(() => {
          if (phase === "listening" && listeningSince !== null) {
            timer.textContent = formatElapsed(Date.now() - listeningSince);
          }
        }, 250);
      }
      updateStatusUI();
    },

    setLevel(level: number, bands: number[]) {
      if (phase === "idle") return;
      targetLevel = Math.max(0, Math.min(1, level));
      for (let i = 0; i < BAND_COUNT; i++) {
        targetBands[i] = Math.max(0, Math.min(1, bands[i] ?? level));
      }
    },

    setText(spoken: string) {
      if (phase === "idle") return;
      renderTranscript(spoken);
    },

    getPhase() {
      return phase;
    },
  };
}
