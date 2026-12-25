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
}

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
  children: string[];
  keywords: string[];
  happened: LogItem[];
  next: NextItem[];
  pct: number | null;
  size: number;
  calm?: boolean;
}

export interface Check { name: string; done: boolean; time: string | null; text: string | null }
export interface PlanEntry { text: string; raw: string; done: boolean; dropped: boolean; source: string }
export interface Counter { id: string; title: string; metric: Metric | null; pct: number | null }

export interface Today {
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
  nodes: Record<string, Node>;
  root: string | null;
  road: Milestone[];
  vault_name: string;
  theme: Theme;
  problems: string[];
  pinned?: boolean;
  config_path?: string;
  version?: string;
}
