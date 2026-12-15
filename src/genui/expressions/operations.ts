// The only functions an expression can call. Each takes plain values, returns
// a plain value, and is bounded: no loops over more than a few hundred items,
// no powers that explode, no strings that grow without end.

const MAX_LIST = 2_000;
const num = (v: unknown): number => (typeof v === "number" ? v : typeof v === "string" && v.trim() !== "" ? Number(v) : typeof v === "boolean" ? Number(v) : NaN);
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v.slice(0, MAX_LIST) : []);
const nums = (args: unknown[]): number[] => (args.length === 1 && Array.isArray(args[0]) ? list(args[0]) : args).map(num).filter((n) => Number.isFinite(n));
const digits = (v: unknown, fallback = 0) => Math.max(0, Math.min(8, Math.trunc(Number.isFinite(num(v)) ? num(v) : fallback)));
const safe = (n: number) => (Number.isFinite(n) ? n : NaN);

/** 12345.6 -> "12,345.60" in the user's own locale. */
export function format(value: unknown, places?: number): string {
  const n = num(value);
  if (!Number.isFinite(n)) return "—";
  const d = places ?? (Number.isInteger(n) ? 0 : 2);
  return n.toLocaleString(undefined, { minimumFractionDigits: d, maximumFractionDigits: d });
}

export type Fn = (args: unknown[]) => unknown;

export const FUNCTIONS: Record<string, Fn> = {
  round: ([x, d]) => {
    const p = 10 ** digits(d);
    return safe(Math.round(num(x) * p) / p);
  },
  floor: ([x]) => Math.floor(num(x)),
  ceil: ([x]) => Math.ceil(num(x)),
  trunc: ([x]) => Math.trunc(num(x)),
  abs: ([x]) => Math.abs(num(x)),
  sign: ([x]) => Math.sign(num(x)),
  sqrt: ([x]) => safe(Math.sqrt(num(x))),
  log: ([x]) => safe(Math.log10(num(x))),
  ln: ([x]) => safe(Math.log(num(x))),
  exp: ([x]) => safe(Math.exp(Math.min(num(x), 700))),
  sin: ([x]) => Math.sin(num(x)),
  cos: ([x]) => Math.cos(num(x)),
  tan: ([x]) => safe(Math.tan(num(x))),
  atan: ([x]) => Math.atan(num(x)),
  // A power that would overflow is NaN, never Infinity.
  pow: ([a, b]) => (Math.abs(num(b)) > 400 ? NaN : safe(num(a) ** num(b))),
  min: (args) => { const v = nums(args); return v.length ? Math.min(...v) : NaN; },
  max: (args) => { const v = nums(args); return v.length ? Math.max(...v) : NaN; },
  sum: (args) => nums(args).reduce((a, b) => a + b, 0),
  avg: (args) => { const v = nums(args); return v.length ? v.reduce((a, b) => a + b, 0) / v.length : NaN; },
  median: (args) => {
    const v = nums(args).sort((a, b) => a - b);
    if (!v.length) return NaN;
    const m = v.length >> 1;
    return v.length % 2 ? v[m] : (v[m - 1] + v[m]) / 2;
  },
  count: ([x]) => (Array.isArray(x) ? Math.min(x.length, MAX_LIST) : x === undefined || x === null ? 0 : 1),
  len: ([x]) => (typeof x === "string" || Array.isArray(x) ? x.length : 0),
  clamp: ([x, lo, hi]) => Math.min(Math.max(num(x), num(lo)), num(hi)),
  /** part as a percent of total; 0 when total is 0. */
  pct: ([part, total]) => (num(total) === 0 ? 0 : (num(part) / num(total)) * 100),
  /** p percent of x. */
  of: ([p, x]) => (num(p) / 100) * num(x),
  /** Change from a to b, in percent. */
  change: ([a, b]) => (num(a) === 0 ? 0 : ((num(b) - num(a)) / Math.abs(num(a))) * 100),
  if: ([c, a, b]) => (c ? a : b),
  // Loan payment per period: rate in percent per year, term in years.
  pmt: ([rate, years, principal, perYear]) => {
    const n = Math.max(1, num(years) * (num(perYear) || 12));
    const r = num(rate) / 100 / (num(perYear) || 12);
    const p = num(principal);
    return r === 0 ? p / n : safe((p * r) / (1 - (1 + r) ** -n));
  },
  // Savings after `years` of monthly deposits at a yearly percent.
  grow: ([start, monthly, rate, years]) => {
    const r = num(rate) / 100 / 12;
    const n = Math.min(Math.max(0, num(years)) * 12, 1200);
    const s = num(start);
    const m = num(monthly);
    return r === 0 ? s + m * n : safe(s * (1 + r) ** n + (m * ((1 + r) ** n - 1)) / r);
  },
  // [[year, balance]] of monthly saving, for charts.
  growth: ([start, monthly, rate, years]) => {
    const n = Math.min(50, Math.max(1, Math.trunc(num(years))));
    const f = FUNCTIONS.grow;
    return Array.from({ length: n + 1 }, (_, y) => [y, Math.round(num(f([start, monthly, rate, y])))]);
  },
  // [[year, balance left]] of a loan paid monthly.
  amortize: ([rate, years, principal]) => {
    const n = Math.min(50, Math.max(1, Math.trunc(num(years))));
    const r = num(rate) / 100 / 12;
    const p = num(principal);
    const pay = num(FUNCTIONS.pmt([rate, years, principal, 12]));
    return Array.from({ length: n + 1 }, (_, y) => {
      const k = y * 12;
      const left = r === 0 ? p - pay * k : p * (1 + r) ** k - (pay * ((1 + r) ** k - 1)) / r;
      return [y, Math.max(0, Math.round(left))];
    });
  },
  fmt: ([x, d]) => format(x, d === undefined ? undefined : digits(d)),
  money: ([x, code]) => `${typeof code === "string" ? `${code.slice(0, 6)} ` : ""}${format(x, Number.isInteger(num(x)) ? 0 : 2)}`,
  percent: ([x, d]) => `${format(x, digits(d, 1))}%`,
  text: ([x]) => (x === undefined || x === null ? "" : String(x).slice(0, 400)),
  upper: ([x]) => String(x ?? "").toUpperCase().slice(0, 400),
  lower: ([x]) => String(x ?? "").toLowerCase().slice(0, 400),
  concat: (args) => args.map((a) => (a === undefined || a === null ? "" : String(a))).join("").slice(0, 800),
  pad: ([x, n]) => String(x ?? "").padStart(Math.min(20, Math.max(0, Math.trunc(num(n)))), "0"),
  range: ([a, b]) => {
    const [from, to] = b === undefined ? [0, num(a)] : [num(a), num(b)];
    if (!Number.isFinite(from) || !Number.isFinite(to)) return [];
    return Array.from({ length: Math.max(0, Math.min(200, Math.trunc(to - from))) }, (_, i) => from + i);
  },
  at: ([xs, i]) => list(xs)[Math.trunc(num(i))],
  pluck: ([xs, key]) =>
    list(xs).map((x) => (x && typeof x === "object" && typeof key === "string" && Object.prototype.hasOwnProperty.call(x, key) ? (x as Record<string, unknown>)[key] : undefined)),
  has: ([xs, x]) => list(xs).includes(x),
  join: ([xs, sep]) => list(xs).map(String).join(typeof sep === "string" ? sep.slice(0, 8) : ", ").slice(0, 800),
  isnum: ([x]) => Number.isFinite(num(x)),
  num: ([x]) => num(x),
  // Days between two ISO dates.
  days: ([a, b]) => safe(Math.round((Date.parse(String(b)) - Date.parse(String(a))) / 86_400_000)),
};

export const CONSTANTS: Record<string, number> = { pi: Math.PI, e: Math.E, tau: Math.PI * 2 };
export { num as toNumber };
