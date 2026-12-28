const PATHS = {
  moon: "M21 13A9 9 0 0 1 11 3a9 9 0 1 0 10 10Z",
  sun: "M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M5 19l1.5-1.5M17.5 6.5L19 5",
  board: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  now: "M12 3l2.2 6.3L20.500 12l-6.300 2.700L12 21l-2.200-6.300L3.500 12l6.300-2.700z",
  meetings: "M3 8a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM15 11l6-3v8l-6-3",
  mic: "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3zM5 11a7 7 0 0 0 14 0M12 18v3",
  speaker: "M4 9v6h4l5 4V5L8 9zM16.500 9a4 4 0 0 1 0 6M19 6.500a8 8 0 0 1 0 11",
  chat: "M4 6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-7l-5 4v-4a2 2 0 0 1-2-2z",
  back: "M15 5l-7 7 7 7",
  forward: "M9 5l7 7-7 7",
  reload: "M20 11a8 8 0 1 0-2.3 6.3M20 5v6h-6",
  close: "M6 6l12 12M18 6L6 18",
  collapse: "M4 5h16v14H4zM14 5v14M7.500 9.500l2.500 2.500-2.500 2.500",
  plus: "M12 5v14M5 12h14",
  pause: "M9 6v12M15 6v12",
  play: "M8 5l11 7-11 7z",
  hand: "M8 12V6.5a1.5 1.5 0 0 1 3 0V11V4.5a1.5 1.5 0 0 1 3 0V11V6a1.5 1.5 0 0 1 3 0v8a7 7 0 0 1-7 7c-3 0-4.2-1.600-6.5-6-.8-1.6 1.2-2.900 2.500-1.400L8 16",
  skills: "M5 4h11a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3zM5 17a3 3 0 0 1 3-3h11",
  usage: "M5 20v-7M12 20V4M19 20v-10",
  activity: "M3 12h4l3-8 4 16 3-8h4",
  workspace: "M4 4h7v7H4zM13 4h7v4h-7zM13 11h7v9h-7zM4 14h7v6H4z",
  playground: "M9 4v6L4.500 19a1.500 1.500 0 0 0 1.300 2h12.400a1.500 1.500 0 0 0 1.300-2L15 10V4M8 4h8M7.500 15h9",
  settings: "M4 7h10M18 7h2M4 17h2M10 17h10M16 5v4M8 15v4",
  debug: "M9 7a3 3 0 0 1 6 0M7 10h10v5a5 5 0 0 1-10 0zM4 13h3M17 13h3M5 19l2.500-2M19 19l-2.500-2M12 10v10",
  search: "M11 5a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM20 20l-4.5-4.5",
  workflows: "M5 6.500a2 2 0 1 0 0-.01zM19 12a2 2 0 1 0 0-.01zM5 17.500a2 2 0 1 0 0-.01zM7 6.500h3c4 0 3 5.500 7 5.500M7 17.500h3c4 0 3-5.500 7-5.500",
  globe: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3 3.500 6 3.500 9s-.5 6-3.500 9c-3-3-3.500-6-3.500-9S9 6 12 3z",
  pointer: "M6 4l12.500 7.200-5.500 1.500-2.800 5.300z",
  cursor: "M9 4h6M12 4v16M9 20h6",
  list: "M9 6h11M9 12h11M9 18h11M4.500 6h.01M4.500 12h.01M4.500 18h.01",
  key: "M4 7h16v10H4zM8 13.500h8M8 10.500h.01M12 10.500h.01M16 10.500h.01",
  clock: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 8v4l3 2",
  terminal: "M5 7l5 5-5 5M12.500 17H19",
  fork: "M4 12h5c4 0 3-6 7-6h4M9 12c4 0 3 6 7 6h4M17.500 3.500L20 6l-2.500 2.500M17.500 15.500L20 18l-2.500 2.500",
  pen: "M5 19l1-4L16.500 4.500l3 3L9 18zM14 7l3 3",
  person: "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM5 20c.5-4 3-6 7-6s6.500 2 7 6",
  flag: "M6 21V4M6 5h11l-2.500 4L17 13H6",
  check: "M5 12.500l4.500 4.500L19 7.500",
  record: "M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z",
  trash: "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13",
  undo: "M9 7L4 12l5 5M4 12h10a5 5 0 0 1 0 10",
  up: "M12 19V5M6 11l6-6 6 6",
  down: "M12 5v14M6 13l6 6 6-6",
  fit: "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5",
} as const;

export type IconName = keyof typeof PATHS;

export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
