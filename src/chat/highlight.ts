import hljs from "highlight.js/lib/common";

type Highlight = { value: string; language?: string } | null;

// Limit both entry count and retained source + markup size. Large blocks
// still get highlighted but never displace the cache with a single entry.
const cache = new Map<string, Highlight>();
const MAX_ENTRIES = 32;
const MAX_ENTRY_CHARS = 32_768;

export function colorize(code: string, language: string): Highlight {
  const key = `${language}\0${code}`;
  const cached = cache.get(key);
  if (cached !== undefined) return cached;
  let result: Highlight = null;
  if (language && hljs.getLanguage(language)) {
    const { value } = hljs.highlight(code, { language });
    result = { value, language };
  } else if (!language) {
    const guess = hljs.highlightAuto(code);
    if (guess.language && guess.relevance >= 5) result = { value: guess.value, language: guess.language };
  }
  if (key.length + (result?.value.length ?? 0) <= MAX_ENTRY_CHARS) {
    cache.set(key, result);
    if (cache.size > MAX_ENTRIES) cache.delete(cache.keys().next().value!);
  }
  return result;
}
