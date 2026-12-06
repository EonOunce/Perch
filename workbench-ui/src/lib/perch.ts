export interface CategoryTotal {
  category: string;
  minutes: number;
}

export interface SessionItem {
  id: string;
  deviceId: string;
  appKey: string;
  appLabel: string;
  category: string;
  localDate: string;
  startedAt: string;
  endedAt: string;
  minutes: number;
  status: 'counted' | 'excluded' | 'pending';
  source: string;
  countedMinutes?: number | null;
  flags: string[];
  endReason?: string | null;
  overlapsWith: string[];
}

export interface StudyView {
  today: string;
  goalMinutes: number;
  totalMinutes: number;
  percent: number | null;
  categories: CategoryTotal[];
  sessions: SessionItem[];
  longpressVk: number;
  longpressHoldMs: number;
  storageError?: string | null;
}

export interface AppMinutes {
  appKey: string;
  minutes: number;
}

export interface DayMinutes {
  localDate: string;
  totalMinutes: number;
  activityMinutes: number;
}

export interface RangeSummary {
  totalMinutes: number;
  activityMinutes: number;
  days: DayMinutes[];
  categories: CategoryTotal[];
  apps: AppMinutes[];
  hours: number[];
}

export interface TagMinutes {
  tagId: string;
  name: string;
  color: string;
  minutes: number;
}

export interface FocusView {
  minutes: number;
  apps: AppMinutes[];
}

export interface OverviewView {
  today: string;
  goalMinutes: number;
  summary: RangeSummary;
  tags: TagMinutes[];
  untaggedMinutes: number;
  focus: FocusView;
  dayStartHour: number;
  storageError?: string | null;
}

export interface TagGroup {
  id: string;
  name: string;
}

export interface Tag {
  id: string;
  groupId: string;
  name: string;
  color: string;
  apps: string[];
}

export interface TagView {
  groups: TagGroup[];
  tags: Tag[];
  readOnly?: string | null;
}

export interface SuggestedTag {
  name: string;
  color: string;
  apps: string[];
}

export interface DeviceView {
  id: string;
  current: boolean;
}

export interface LiveView {
  appKey: string;
  appLabel: string;
  category: string;
  minutes: number;
  pending: boolean;
}

export interface AppRow {
  appKey: string;
  name: string;
  publisher?: string | null;
  icon: string;
  category?: string | null;
  todayMinutes: number;
  windowMinutes: number;
  unknown: boolean;
  hidden: boolean;
}

export interface PlanBlock {
  id: string;
  localDate: string;
  startMinute: number;
  endMinute: number;
  plannedMinutes: number;
  category?: string | null;
  title: string;
  note: string;
  reminderMinutes?: number | null;
  actualMinutes: number;
  lane: number;
  laneCount: number;
}

export interface PlanDay {
  date: string;
  plannedMinutes: number;
  actualMinutes: number;
  blocks: PlanBlock[];
}

export interface PlanBoard {
  monday: string;
  today: string;
  days: PlanDay[];
  storageError?: string | null;
}

export interface PlanRange {
  today: string;
  days: PlanDay[];
  storageError?: string | null;
}

export interface Todo {
  id: string;
  text: string;
  done: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface ToolNote {
  id: string;
  text: string;
  updatedAt: string;
}

export interface Reminder {
  id: string;
  text: string;
  dueAt: string;
  done: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface Pomodoro {
  workMinutes: number;
  breakMinutes: number;
}

export interface PomodoroClock {
  phase: 'work' | 'break';
  running: boolean;
  remainingSeconds: number;
  workMinutes: number;
  breakMinutes: number;
}

export interface ToolView {
  todos: Todo[];
  notes: ToolNote[];
  reminders: Reminder[];
  pomodoro: Pomodoro;
  storageError?: string | null;
}

export interface Prefs {
  theme?: 'auto' | 'light' | 'dark';
  studyAudioPresence?: boolean;
  studyIdleSeconds?: number;
  studyDayStartHour?: number;
  studyFocusApps?: string[];
  studyHiddenApps?: string[];
  studyReminderDefaultMinutes?: number;
  morningRaise?: boolean;
  autostart?: boolean;
}

interface StudyMeta {
  label: (key: string) => string;
  color: (key: string) => string;
  endLabel: (key?: string | null) => string;
  minutes: (value: number) => string;
  cat: (key: string) => { key: string; label: string; color: string } | undefined;
  cats: { key: string; label: string; color: string }[];
  clock: (minuteFromFour: number) => string;
  time: (iso: string) => string;
}

declare global {
  interface Window {
    __TAURI__?: {
      core: { invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> };
      event: { listen: (name: string, cb: () => void) => Promise<() => void> };
    };
    PerchStudy: StudyMeta;
  }
}

export const PS = window.PerchStudy;

export function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const api = window.__TAURI__;
  if (!api) return Promise.reject(new Error('不在 Tauri 窗口里'));
  return api.core.invoke(cmd, args) as Promise<T>;
}

export function listen(name: string, cb: () => void): Promise<() => void> {
  const api = window.__TAURI__;
  if (!api) return Promise.resolve(() => {});
  return api.event.listen(name, cb);
}

export function errorText(err: unknown): string {
  if (typeof err === 'string') return err;
  if (err && typeof err === 'object' && 'message' in err) return String((err as { message: unknown }).message);
  return String(err);
}

export function dateParts(text: string): Date {
  const [year, month, day] = text.split('-').map(Number);
  return new Date(year, month - 1, day);
}

export function dayLabel(text: string): string {
  const date = dateParts(text);
  const week = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'][date.getDay()];
  return `${date.getMonth() + 1} 月 ${date.getDate()} 日 · ${week}`;
}

export function shortDate(text: string): string {
  const date = dateParts(text);
  return `${date.getMonth() + 1}/${date.getDate()}`;
}

export function weekday(text: string): string {
  return ['日', '一', '二', '三', '四', '五', '六'][dateParts(text).getDay()];
}
