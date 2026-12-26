import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent, type ReactNode } from "react";
import { BEAD, KINDS, layIn, layOut, stepTitle, type Path, type Problem, type Run, type Status, type Visit, type Workflow } from "../workflow";
import { Icon } from "./icons";

/** The theme's blend as SVG stops: a gradient in CSS cannot colour a line. */
function useBlend(): string[] {
  return useMemo(() => getComputedStyle(document.documentElement).getPropertyValue("--blend").match(/#[0-9a-f]{3,8}/gi) ?? ["currentColor"], []);
}

const still = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const ease = (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (-2 * t + 2) ** 3 / 2);
const HOP_MS = 820;
const LEAST = 0.48;
const EDGE = 14;

type Camera = { x: number; y: number; s: number };

/**
 * A workflow as a path of beads. While it runs, the Muse's gem travels along
 * the line from step to step and lights the part it has been over. What the
 * gem has not reached yet is not shown as done, so a fast run can be followed.
 */
export function FlowMap({ flow, run, replay = 0, gem, hue, picked, problems, onPick, ask }: {
  flow: Workflow;
  run: Run | null;
  /** Counts up to show a finished run from its start again. */
  replay?: number;
  gem: ReactNode;
  hue: string;
  picked?: string | null;
  problems?: Problem[];
  onPick?: (step: string | null) => void;
  /** What the run needs from the user, shown at the step that asks. */
  ask?: ReactNode;
}) {
  // Every event brings a new copy of the workflow; only a real change redraws.
  const drawn = JSON.stringify(flow.steps);
  const view = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const path = useMemo(() => layIn(flow, size.w - EDGE * 2, size.h - EDGE * 2), [drawn, size.w, size.h]);
  const blend = useBlend();
  const world = useRef<HTMLDivElement>(null);
  const stone = useRef<HTMLDivElement>(null);
  const lines = useRef(new Map<string, SVGPathElement>());
  const camera = useRef<Camera>({ x: 0, y: 0, s: 1 });
  const loop = useRef(0);
  const trail = run?.trail ?? [];

  // How far along the trail the gem is. A run opened after it ended is shown
  // at its end; one that runs is followed.
  const [at, setAt] = useState(() => trail.length - 1);
  const [follow, setFollow] = useState(true);
  // Told apart from a finished one by where the gem is.
  const watching = !!run && (run.status === "running" || run.status === "waiting" || at < trail.length - 1);
  const live = useRef({ trail, at, follow, asking: false, path });
  live.current = { trail, at, follow, asking: !!ask && at === trail.length - 1, path };

  const place = () => {
    const { x, y, s } = camera.current;
    if (!world.current) return;
    world.current.style.transform = `translate(${x}px, ${y}px) scale(${s})`;
    // From far away the words are set larger.
    world.current.classList.toggle("far", s < 0.72);
  };
  const room = () => ({ w: view.current!.clientWidth, h: view.current!.clientHeight });
  /** The whole path, in the middle. */
  const whole = (p: Path): Camera => {
    const { w, h } = room();
    const s = Math.min(1, Math.max(LEAST, Math.min((w - EDGE * 2) / p.width, (h - EDGE * 2) / p.height)));
    return { s, x: Math.max(EDGE, (w - p.width * s) / 2), y: Math.max(EDGE, (h - p.height * s) / 2) };
  };
  /** The camera that has this point in sight, close enough to read. */
  const on = (px: number, py: number): Camera => {
    const { w, h } = room();
    // Room for the question below the step, whatever the window's height.
    return { s: 1, x: w * 0.5 - px, y: (live.current.asking ? Math.min(h * 0.16, 90) + 20 : h * 0.42) - py };
  };
  const glide = (to: () => Camera, ms: number) => {
    cancelAnimationFrame(loop.current);
    const from = { ...camera.current };
    const began = performance.now();
    const step = (now: number) => {
      const t = ms ? Math.min(1, (now - began) / ms) : 1;
      const [k, goal] = [ease(t), to()];
      camera.current = { x: from.x + (goal.x - from.x) * k, y: from.y + (goal.y - from.y) * k, s: from.s + (goal.s - from.s) * k };
      place();
      if (t < 1) loop.current = requestAnimationFrame(step);
    };
    if (ms) loop.current = requestAnimationFrame(step);
    else step(began);
  };

  const rest = (i: number): { x: number; y: number } | null => {
    const spot = live.current.path.at.get(live.current.trail[i]?.step ?? "");
    return spot ? { x: spot.x, y: spot.y } : null;
  };
  const putStone = (x: number, y: number, turn = 0) => {
    if (stone.current) stone.current.style.transform = `translate(${x}px, ${y}px) rotate(${turn}deg)`;
  };

  // The first look, and again when the drawing or the window changes size.
  const shape = `${path.width}x${path.height}`;
  useEffect(() => {
    const settle = () => {
      const { trail, at, follow } = live.current;
      const spot = trail.length && watching && follow ? rest(Math.max(0, at)) : null;
      glide(() => (spot ? on(spot.x, spot.y) : whole(live.current.path)), 0);
    };
    settle();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [flow.id, shape, size, run?.id]);
  useLayoutEffect(() => {
    const measure = () => setSize((had) => {
      const { w, h } = room();
      return had.w === w && had.h === h ? had : { w, h };
    });
    measure();
    const seen = new ResizeObserver(measure);
    seen.observe(view.current!);
    return () => seen.disconnect();
  }, []);

  // Another run, or this one from its start again.
  const shown = useRef({ run: run?.id, replay });
  useEffect(() => {
    if (shown.current.run === run?.id && shown.current.replay === replay) return;
    const again = shown.current.run === run?.id;
    shown.current = { run: run?.id, replay };
    setFollow(true);
    // Quick ones are over before they are first drawn; show them all the same.
    const fresh = !!run && (!run.ended || Date.now() - run.ended < 4000);
    setAt(again || fresh ? Math.min(0, trail.length - 1) : trail.length - 1);
  });

  // One hop at a time; behind a fast run, the hops get shorter.
  useEffect(() => {
    if (at >= trail.length - 1) return;
    if (at < 0) {
      setAt(0);
      return;
    }
    const [a, b] = [rest(at), rest(at + 1)];
    const way = lines.current.get(`${trail[at].step}>${trail[at + 1].step}`);
    if (!a || !b || still()) {
      if (b && live.current.follow) glide(() => on(b.x, b.y), 0);
      setAt(at + 1);
      return;
    }
    const long = way?.getTotalLength() ?? 0;
    const ms = Math.max(260, HOP_MS / (1 + 0.35 * (trail.length - 2 - at))) * Math.min(1.5, Math.max(1, long / 320));
    const from = { ...camera.current };
    const began = performance.now();
    if (way) {
      way.style.strokeDasharray = `${long}`;
      way.style.strokeDashoffset = `${long}`;
      way.style.opacity = "1";
    }
    cancelAnimationFrame(loop.current);
    const step = (now: number) => {
      const t = Math.min(1, (now - began) / ms);
      const k = ease(t);
      const p = way ? way.getPointAtLength(long * k) : { x: a.x + (b.x - a.x) * k, y: a.y + (b.y - a.y) * k };
      putStone(p.x, p.y, k * 360);
      if (way) way.style.strokeDashoffset = `${long * (1 - k)}`;
      if (live.current.follow) {
        const goal = on(p.x, p.y);
        const pull = Math.min(1, t * 1.6);
        camera.current = { x: from.x + (goal.x - from.x) * pull, y: from.y + (goal.y - from.y) * pull, s: from.s + (goal.s - from.s) * pull };
        place();
      }
      if (t < 1) loop.current = requestAnimationFrame(step);
      else setAt(at + 1);
    };
    loop.current = requestAnimationFrame(step);
    return () => {
      cancelAnimationFrame(loop.current);
      if (way) way.removeAttribute("style");
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [at, trail.length > at + 1, path]);

  // At rest: the gem on its step, and room below it for a question.
  const asking = live.current.asking;
  const here = rest(at);
  useEffect(() => {
    if (!here) return;
    putStone(here.x, here.y);
    if (live.current.follow && watching && at >= trail.length - 1) glide(() => on(here.x, here.y), still() ? 0 : 500);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [here?.x, here?.y, asking, follow, watching]);
  // It is over: step back and look at the whole way.
  const over = !!run && !watching;
  const was = useRef(over);
  useEffect(() => {
    if (over && !was.current && live.current.follow) {
      const timer = window.setTimeout(() => glide(() => whole(live.current.path), still() ? 0 : 1100), 700);
      was.current = over;
      return () => window.clearTimeout(timer);
    }
    was.current = over;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [over]);
  useEffect(() => () => cancelAnimationFrame(loop.current), []);

  // Drag, wheel and pinch look around; that stops the following.
  const grab = useRef<{ x: number; y: number; moved: boolean } | null>(null);
  const look = (change: Partial<Camera>) => {
    if (watching) setFollow(false);
    if (at >= trail.length - 1) cancelAnimationFrame(loop.current);
    camera.current = { ...camera.current, ...change };
    place();
  };
  useEffect(() => {
    const box = view.current!;
    const wheel = (e: WheelEvent) => {
      if ((e.target as Element).closest(".flow-ask")) return;
      e.preventDefault();
      const c = camera.current;
      if (!e.ctrlKey) return look({ x: c.x - (e.shiftKey ? e.deltaY : e.deltaX), y: c.y - (e.shiftKey ? 0 : e.deltaY) });
      const at = box.getBoundingClientRect();
      const s = Math.min(1.4, Math.max(0.3, c.s * Math.exp(-e.deltaY / 400)));
      const [px, py] = [e.clientX - at.left, e.clientY - at.top];
      look({ s, x: px - ((px - c.x) / c.s) * s, y: py - ((py - c.y) / c.s) * s });
    };
    box.addEventListener("wheel", wheel, { passive: false });
    return () => box.removeEventListener("wheel", wheel);
  });
  const drag = (e: PointerEvent) => {
    const g = grab.current;
    if (!g) return;
    if (!g.moved && Math.hypot(e.clientX - g.x, e.clientY - g.y) < 5) return;
    if (!g.moved) e.currentTarget.setPointerCapture(e.pointerId);
    look({ x: camera.current.x + e.clientX - g.x, y: camera.current.y + e.clientY - g.y });
    grab.current = { x: e.clientX, y: e.clientY, moved: true };
  };

  // What the gem has been over.
  const been = trail.slice(0, at + 1);
  const last = new Map<string, Visit>(been.map((v) => [v.step, v]));
  const walked = new Set(been.slice(1).map((v, i) => `${been[i].step}>${v.step}`));
  const next = at < trail.length - 1 ? `${trail[at]?.step}>${trail[at + 1]?.step}` : "";
  const ahead = useMemo(() => reach(path, run && !over ? trail[at]?.step : undefined), [path, run, over, at, trail]);
  const look_of = (id: string): Status | "ahead" | "left" | "plain" => {
    if (!run) return "plain";
    const visit = last.get(id);
    if (visit) return id === trail[at]?.step && watching ? (at < trail.length - 1 ? "running" : visit.status) : visit.status === "running" ? "done" : visit.status;
    return !over && ahead.has(id) ? "ahead" : "left";
  };
  const wrong = new Set((problems ?? []).map((p) => p.step));

  return (
    <div
      ref={view}
      className={`flow${run ? " ran" : ""}${watching ? " live" : ""}${asking ? " asks" : ""}`}
      style={{ "--hue": hue } as CSSProperties}
      onPointerDown={(e) => {
        if (e.button === 0 && !(e.target as Element).closest(".flow-ask")) grab.current = { x: e.clientX, y: e.clientY, moved: false };
      }}
      onPointerMove={drag}
      onPointerUp={(e) => {
        if (grab.current && !grab.current.moved && !(e.target as Element).closest("button")) onPick?.(null);
        grab.current = null;
      }}
      onPointerCancel={() => (grab.current = null)}
    >
      <div ref={world} className="flow-world" style={{ width: path.width, height: path.height }}>
        <svg width={path.width} height={path.height} aria-hidden="true">
          <defs>
            <linearGradient id="flow-blend" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2={path.width} y2="0">
              {blend.map((color, i) => <stop key={i} offset={i / Math.max(1, blend.length - 1)} stopColor={color} />)}
            </linearGradient>
          </defs>
          {path.ways.map((w) => {
            const key = `${w.from}>${w.to}`;
            const open = !run || walked.has(key) || (!over && ahead.has(w.from) && ahead.has(w.to));
            return (
              <g key={key}>
                <path d={w.d} className={`way${open ? "" : " off"}`} />
                {walked.has(key) && <path d={w.d} className="way-glow" />}
                <path d={w.d} className={`way-lit${walked.has(key) ? " on" : ""}`} ref={(el) => void (el ? lines.current.set(key, el) : lines.current.delete(key))} />
              </g>
            );
          })}
        </svg>
        {path.ways.filter((w) => w.label).map((w) => {
          const key = `${w.from}>${w.to}`;
          const off = run && !walked.has(key) && key !== next && (over || !ahead.has(w.from));
          return (
            <span key={key} className={`way-label${off ? " off" : ""}${walked.has(key) ? " on" : ""}`} style={{ left: w.lx, top: w.ly }}>
              {w.label}
            </span>
          );
        })}
        {path.spots.map((s) => {
          const place = { left: s.x, top: s.y } as CSSProperties;
          if (!s.step) return <span key={s.id} className={`bead-end ${look_of(s.id)}`} style={place} aria-hidden="true" />;
          const step = s.step;
          const state = look_of(s.id);
          const visit = last.get(s.id);
          const now = watching && at === trail.length - 1 && s.id === trail[at]?.step;
          return (
            <button
              key={s.id}
              type="button"
              className={`bead ${state}${now ? " here" : ""}${picked === s.id ? " picked" : ""}${wrong.has(s.id) ? " wrong" : ""}${step.kind === "finish" ? " last" : ""}`}
              style={place}
              aria-pressed={picked === s.id}
              title={KINDS[step.kind].name}
              onClick={() => onPick?.(s.id)}
            >
              <span className="bead-stone" style={{ width: BEAD, height: BEAD }}>
                <Icon name={state === "failed" ? "close" : step.kind === "finish" && step.failed ? "close" : KINDS[step.kind].icon} size={22} />
              </span>
              <span className="bead-text">
                <strong>{stepTitle(step)}</strong>
                {visit?.note && !(now && ask) && <small>{visit.note}</small>}
              </span>
            </button>
          );
        })}
        {run && here && (
          <div ref={stone} className={`flow-gem${watching ? "" : " rest"}${asking ? " asking" : ""}`} aria-hidden="true">
            {gem}
          </div>
        )}
        {asking && here && (
          <div className="flow-ask" style={{ left: here.x, top: here.y + BEAD / 2 + 22 }}>
            {ask}
          </div>
        )}
      </div>
      <div className="flow-tools pill">
        {watching && !follow && (
          <button className="button small" onClick={() => setFollow(true)}>
            Follow
          </button>
        )}
        <button
          className="icon-button"
          title="See all of it"
          aria-label="See all of it"
          onClick={() => {
            if (watching) setFollow(false);
            glide(() => whole(path), still() ? 0 : 500);
          }}
        >
          <Icon name="fit" />
        </button>
      </div>
    </div>
  );
}

/** What can still be reached from a step. */
function reach(path: Path, from: string | undefined): Set<string> {
  const seen = new Set<string>();
  const queue = from ? [from] : [];
  while (queue.length) {
    const id = queue.pop()!;
    if (seen.has(id)) continue;
    seen.add(id);
    for (const w of path.ways) if (w.from === id) queue.push(w.to);
  }
  return seen;
}

/** The whole path, small: every workflow has its own outline. */
export function FlowLine({ flow }: { flow: Workflow }) {
  const path = useMemo(() => layOut(flow), [flow]);
  const blend = useBlend();
  const id = `line-${flow.id}`;
  return (
    <svg className="flow-line" viewBox={`0 0 ${path.width} ${path.height}`} style={{ width: path.width * 0.136 }} preserveAspectRatio="xMinYMid meet" aria-hidden="true">
      <defs>
        <linearGradient id={id} gradientUnits="userSpaceOnUse" x1="0" y1="0" x2={path.width} y2="0">
          {blend.map((color, i) => <stop key={i} offset={i / Math.max(1, blend.length - 1)} stopColor={color} />)}
        </linearGradient>
      </defs>
      {path.ways.map((w) => <path key={`${w.from}>${w.to}`} d={w.d} stroke={`url(#${id})`} />)}
      {path.spots.map((s) => (
        <circle key={s.id} cx={s.x} cy={s.y} r={s.step ? 25 : 12} className={s.step?.kind === "approve" ? "asks" : ""} stroke={`url(#${id})`} />
      ))}
    </svg>
  );
}
