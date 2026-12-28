// Shape of /api/data (built by the Rust core, see core/src/model.rs).

export interface Point { x: string; y: number; label?: string }

export interface Metric {
  value?: number | null;
  target?: number | null;
  start?: number | null;
  pct?: number | null;
  text?: string;
  label?: string;
  context?: string;
  series?: Point[];
  error?: string;
  parts?: Part[];
  totals?: Point[];
  names?: string[];
}

/** One measure inside a composite metric. */
export interface Part {
  name: string;
  weight: number;
  pct: number | null;
  text: string | null;
  context: string | null;
  series?: Point[] | null;
  totals?: Point[] | null;
  target?: number | null;
  error?: string | null;
}

/** Plan, log and checks of one day (home day navigation). */
export interface DayView {
  date: string;
  label: string;
  plan: PlanEntry[];
  log: { time: string; text: string; source: string }[];
  checks: Check[];
}

/** date → node id → [pct, value, part pcts?]. A missing day is a gap, not 0. */
export type History = Record<string, Record<string, [number | null, number | null, Record<string, number>?]>>;

export interface LogItem { date: string; time: string; text: string; source?: string }
export interface NextItem { date: string; text: string; source?: string | null }

export interface Node {
  id: string;
  parent: string | null;
  title: string;
  note?: string | null;
  anchor?: string | null;
  summary?: string | null;
  leaf?: boolean;
  done?: boolean | null;
  date?: string | null;
  details?: string[];
  metric?: Metric | null;
  /** its own source (note, heading, pattern) was not found */
  lost?: boolean;
  /** [parts with data, all parts], only when `pct` leaves some out */
  measured?: [number, number];
  children: string[];
  keywords: string[];
  happened: LogItem[];
  next: NextItem[];
  pct: number | null;
  size: number;
  calm?: boolean;
}

export interface Check { name: string; done: boolean; time: string | null; text: string | null }
export interface PlanEntry { text: string; raw: string; done: boolean; dropped: boolean; source: string; line?: number; seen?: string; in_row?: boolean }
export interface Counter { id: string; title: string; metric: Metric | null; pct: number | null }

export interface Today {
  day_starts_at?: number;
  date: string;
  label: string;
  plan: PlanEntry[];
  log: { time: string; text: string; source: string }[];
  checks: Check[];
  counters: Counter[];
  yesterday_open: number;
  upcoming: NextItem[];
}

export interface Milestone { date: string; days: number; label: string; note?: string | null; group: string }

export interface Theme { name: string; colors: Record<string, string>; available: string[] }

export interface Data {
  title: string;
  generated: string;
  tag: string;
  today: Today;
  days_tag?: string;                    // changes when /api/days (every day but today) has something new
  history_tag?: string;                 // changes when /api/history has something new
  nodes: Record<string, Node>;
  root: string | null;
  road: Milestone[];
  vault_name: string;
  theme: Theme;
  problems: string[];
  claude?: { map?: string | null; requests: string[]; asks?: string[] };   // only in Claude mode
  edit?: boolean;
  pinned?: boolean;
  config_path?: string;
  version?: string;
}
