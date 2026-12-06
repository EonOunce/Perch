import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type {
  FormEvent,
  KeyboardEvent as ReactKeyboardEvent,
  PointerEvent as ReactPointerEvent,
  RefObject,
} from 'react';
import {
  ArrowLeft,
  ArrowRight,
  Bell,
  CalendarBlank,
  CaretDown,
  NotePencil,
  Plus,
  Repeat,
  Tag,
  Trash,
  X,
} from '@phosphor-icons/react';
import {
  PS,
  PlanBlock,
  PlanDay,
  PlanRange,
  dateParts,
  invoke,
  listen,
} from '../lib/perch';

const HOURS = 24;
const SNAP = 15;
const HOUR_HEIGHT = 64;
const CELL_HEIGHT = HOUR_HEIGHT / 2;
const WEEKDAYS = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
const REPEAT_OPTIONS = [
  { value: 'none', label: '不重复' },
  { value: 'daily', label: '每天 · 30 次' },
  { value: 'weekdays', label: '每个工作日 · 20 次' },
  { value: 'weekly', label: '每周 · 12 次' },
];
const REMINDER_OPTIONS = [
  { value: '', label: '不提醒' },
  { value: '0', label: '开始时' },
  { value: '5', label: '提前 5 分钟' },
  { value: '10', label: '提前 10 分钟' },
  { value: '15', label: '提前 15 分钟' },
  { value: '30', label: '提前 30 分钟' },
  { value: '60', label: '提前 1 小时' },
];

type View = 'day' | 'week' | 'month';
type DragMode = 'move' | 'top' | 'bottom';

interface CalendarProps {
  notify: (message: string, action?: { label: string; run: () => void }) => void;
  /** 新建安排的默认提醒分钟；-1 表示不提醒。 */
  reminderDefault: number;
}

interface Draft {
  mode: 'create' | 'edit';
  id: string | null;
  date: string;
  start: number;
  end: number;
  title: string;
  category: string;
  note: string;
  reminder: number | null;
  repeat: string;
  anchor?: { x: number; y: number };
}

interface Preview {
  date: string;
  start: number;
  end: number;
  clientX: number;
  clientY: number;
}

interface DragState {
  id: string;
  mode: DragMode;
  pointerId: number;
  startX: number;
  startY: number;
  originDate: string;
  originStart: number;
  originEnd: number;
  grabOffset: number;
  moved: boolean;
  targetDate: string;
  targetStart: number;
  targetEnd: number;
}

function pad(value: number): string {
  return String(value).padStart(2, '0');
}

function fmtDate(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function addDays(text: string, days: number): string {
  const date = dateParts(text);
  date.setDate(date.getDate() + days);
  return fmtDate(date);
}

function addMonths(text: string, months: number): string {
  const date = dateParts(text);
  const day = date.getDate();
  date.setDate(1);
  date.setMonth(date.getMonth() + months);
  const last = new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate();
  date.setDate(Math.min(day, last));
  return fmtDate(date);
}

function mondayOf(text: string): string {
  const date = dateParts(text);
  const offset = (date.getDay() + 6) % 7;
  date.setDate(date.getDate() - offset);
  return fmtDate(date);
}

function monthGrid(text: string): { from: string; to: string } {
  const date = dateParts(text);
  const first = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-01`;
  const from = mondayOf(first);
  return { from, to: addDays(from, 41) };
}

function guessToday(): string {
  const now = new Date();
  if (now.getHours() < 4) now.setDate(now.getDate() - 1);
  return fmtDate(now);
}

function minuteFromFour(): number {
  const now = new Date();
  return (now.getHours() * 60 + now.getMinutes() - 240 + 1440) % 1440;
}

function clockMinute(value: string, end = false): number | null {
  const match = /^(\d{1,2}):(\d{2})$/.exec(value.trim());
  if (!match) return null;
  const total = Number(match[1]) * 60 + Number(match[2]);
  if (!Number.isFinite(total)) return null;
  const minute = (total - 240 + 1440) % 1440;
  return end && minute === 0 ? 1440 : minute;
}

function clamp(value: number, low: number, high: number): number {
  return Math.max(low, Math.min(high, value));
}

function snapMinute(value: number): number {
  return clamp(Math.round(value / SNAP) * SNAP, 0, 1440);
}

function snapBounds(first: number, second: number): { start: number; end: number } {
  const low = Math.min(first, second);
  const high = Math.max(first, second);
  const start = clamp(Math.floor((low + 1) / SNAP) * SNAP, 0, 1425);
  const end = clamp(Math.ceil((high - 1) / SNAP) * SNAP, start + SNAP, 1440);
  return { start, end };
}

function weekdayLong(text: string): string {
  return WEEKDAYS[dateParts(text).getDay()];
}

function shortDate(text: string): string {
  return `${Number(text.slice(5, 7))}月${Number(text.slice(8, 10))}日`;
}

function dayPeriodLabel(text: string): string {
  return `${dateParts(text).getFullYear()}年${shortDate(text)} ${weekdayLong(text)}`;
}

function weekPeriodLabel(from: string): string {
  const to = addDays(from, 6);
  const start = dateParts(from);
  const end = dateParts(to);
  if (start.getFullYear() !== end.getFullYear()) {
    return `${start.getFullYear()}年${shortDate(from)} – ${end.getFullYear()}年${shortDate(to)}`;
  }
  return `${start.getFullYear()}年${shortDate(from)} – ${shortDate(to)}`;
}

function monthPeriodLabel(text: string): string {
  const date = dateParts(text);
  return `${date.getFullYear()}年${date.getMonth() + 1}月`;
}

function eventColor(block: PlanBlock): string {
  return block.category ? PS.color(block.category) : 'var(--ink-soft)';
}

function eventLabel(block: PlanBlock): string {
  return block.title.trim() || (block.category ? PS.label(block.category) : '学习');
}

function columnMinute(element: HTMLElement, clientY: number): number {
  const rect = element.getBoundingClientRect();
  return clamp(((clientY - rect.top) / HOUR_HEIGHT) * 60, 0, 1440);
}

export default function Calendar({ notify, reminderDefault }: CalendarProps) {
  const [view, setView] = useState<View>('week');
  const [anchor, setAnchor] = useState<string>(guessToday);
  const [range, setRange] = useState<PlanRange | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [loading, setLoading] = useState(true);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);
  const [ghost, setGhost] = useState<Preview | null>(null);
  const [nowMinute, setNowMinute] = useState(minuteFromFour);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const createRef = useRef<{
    date: string;
    anchor: number;
    startY: number;
    pointerId: number;
    column: HTMLElement;
    moved: boolean;
  } | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const titleRef = useRef<HTMLInputElement | null>(null);

  const windowRange = view === 'month' ? monthGrid(anchor) : null;
  const from = windowRange?.from ?? (view === 'week' ? mondayOf(anchor) : anchor);
  const to = windowRange?.to ?? (view === 'week' ? addDays(from, 6) : anchor);

  const load = useCallback(async () => {
    try {
      const next = await invoke<PlanRange>('plan_range', { from, to });
      setRange(next);
    } catch (err) {
      notify(String(err));
    } finally {
      setLoading(false);
    }
  }, [from, to, notify]);

  useEffect(() => {
    setLoading(true);
    void load();
  }, [load, reloadKey]);

  useEffect(() => {
    const off = listen('perch:plan', () => setReloadKey((key) => key + 1));
    return () => {
      void off.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    const timer = window.setInterval(() => setNowMinute(minuteFromFour()), 60_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    if (!draft) return;
    const timer = window.setTimeout(() => titleRef.current?.focus(), 40);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setDraft(null);
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener('keydown', onKey);
    };
  }, [draft?.mode, draft?.id]);

  useEffect(() => {
    const element = scrollRef.current;
    if (!element || view === 'month') return;
    element.scrollTop = 4 * HOUR_HEIGHT;
  }, [view]);

  const days = range?.days ?? [];
  const today = range?.today ?? guessToday();
  const visibleDates = view === 'day' ? [anchor] : days.map((day) => day.date);
  const totalBlocks = days.reduce((sum, day) => sum + day.blocks.length, 0);

  function shift(direction: number) {
    if (view === 'day') setAnchor((old) => addDays(old, direction));
    else if (view === 'week') setAnchor((old) => addDays(old, direction * 7));
    else setAnchor((old) => addMonths(old, direction));
  }

  function goToday() {
    setAnchor(today);
  }

  function openCreate(
    date: string,
    start: number,
    end: number,
    anchor?: { x: number; y: number },
  ) {
    const safeStart = clamp(Math.floor(start / SNAP) * SNAP, 0, 1425);
    const safeEnd = clamp(Math.max(safeStart + SNAP, Math.ceil(end / SNAP) * SNAP), safeStart + SNAP, 1440);
    setDraft({
      mode: 'create',
      id: null,
      date,
      start: safeStart,
      end: safeEnd,
      title: '',
      category: '',
      note: '',
      reminder: reminderDefault >= 0 ? reminderDefault : null,
      repeat: 'none',
      anchor,
    });
  }

  function openEdit(block: PlanBlock, anchor?: { x: number; y: number }) {
    setDraft({
      mode: 'edit',
      id: block.id,
      date: block.localDate,
      start: block.startMinute,
      end: block.endMinute,
      title: block.title,
      category: block.category ?? '',
      note: block.note,
      reminder: block.reminderMinutes ?? null,
      repeat: 'none',
      anchor,
    });
  }

  function closeDraft() {
    setDraft(null);
  }

  async function saveDraft(event: FormEvent) {
    event.preventDefault();
    if (!draft) return;
    const start = clamp(draft.start, 0, 1439);
    const end = clamp(draft.end, start + SNAP, 1440);
    try {
      if (draft.mode === 'create') {
        await invoke('plan_block_add', {
          block: {
            localDate: draft.date,
            startMinute: start,
            endMinute: end,
            category: draft.category || null,
            title: draft.title.trim(),
            note: draft.note,
            reminderMinutes: draft.reminder,
            repeat: draft.repeat,
          },
        });
        const count =
          draft.repeat === 'daily'
            ? 30
            : draft.repeat === 'weekdays'
              ? 20
              : draft.repeat === 'weekly'
                ? 12
                : 1;
        notify(count > 1 ? `已新建 ${count} 个安排` : '已新建安排');
      } else if (draft.id) {
        await invoke('plan_block_update', {
          edit: {
            id: draft.id,
            localDate: draft.date,
            startMinute: start,
            endMinute: end,
            category: draft.category || null,
            clearCategory: !draft.category,
            title: draft.title,
            note: draft.note,
            reminderMinutes: draft.reminder,
            clearReminder: draft.reminder == null,
          },
        });
        notify('已保存安排');
      }
      setDraft(null);
    } catch (err) {
      notify(String(err));
    }
  }

  function removeDraft() {
    if (!draft?.id) return;
    const id = draft.id;
    invoke('plan_block_remove', { id })
      .then(() => {
        setDraft(null);
        notify('已删除安排', {
          label: '撤销',
          run: () => {
            invoke('plan_block_restore', { id }).catch((err) => notify(String(err)));
          },
        });
      })
      .catch((err) => notify(String(err)));
  }

  function slotDown(event: ReactPointerEvent<HTMLButtonElement>, date: string, start: number) {
    if (event.button !== 0) return;
    const column = event.currentTarget.closest<HTMLElement>('[data-cal-date]');
    if (!column) return;
    event.preventDefault();
    createRef.current = {
      date,
      anchor: start,
      startY: event.clientY,
      pointerId: event.pointerId,
      column,
      moved: false,
    };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  }

  function slotMove(event: ReactPointerEvent<HTMLButtonElement>) {
    const create = createRef.current;
    if (!create || create.pointerId !== event.pointerId) return;
    if (!create.moved && Math.abs(event.clientY - create.startY) < 4) return;
    create.moved = true;
    const minute = columnMinute(create.column, event.clientY);
    const { start, end } = snapBounds(create.anchor, minute);
    setPreview({
      date: create.date,
      start,
      end,
      clientX: event.clientX,
      clientY: event.clientY,
    });
  }

  function slotUp(event: ReactPointerEvent<HTMLButtonElement>) {
    const create = createRef.current;
    if (!create || create.pointerId !== event.pointerId) return;
    createRef.current = null;
    setPreview(null);
    if (create.moved) {
      const minute = columnMinute(create.column, event.clientY);
      const { start, end } = snapBounds(create.anchor, minute);
      openCreate(create.date, start, end, { x: event.clientX, y: event.clientY });
    } else {
      openCreate(create.date, create.anchor, create.anchor + 30, {
        x: event.clientX,
        y: event.clientY,
      });
    }
  }

  function slotCancel() {
    createRef.current = null;
    setPreview(null);
  }

  function columnAt(clientX: number): { date: string; element: HTMLElement } | null {
    const root = scrollRef.current;
    if (!root) return null;
    for (const element of root.querySelectorAll<HTMLElement>('[data-cal-date]')) {
      const rect = element.getBoundingClientRect();
      if (clientX >= rect.left && clientX <= rect.right) {
        return { date: element.dataset.calDate ?? '', element };
      }
    }
    return null;
  }

  function targetFor(drag: DragState, clientX: number, clientY: number) {
    const column = columnAt(clientX) ?? {
      date: drag.targetDate,
      element: scrollRef.current?.querySelector<HTMLElement>(
        `[data-cal-date="${drag.targetDate}"]`,
      ) ?? null,
    };
    if (!column?.element) return null;
    const minute = snapMinute(columnMinute(column.element, clientY));
    const duration = drag.originEnd - drag.originStart;
    let start = drag.originStart;
    let end = drag.originEnd;
    if (drag.mode === 'move') {
      start = clamp(snapMinute(minute - drag.grabOffset), 0, 1440 - duration);
      end = start + duration;
    } else if (drag.mode === 'top') {
      start = clamp(minute, 0, drag.originEnd - SNAP);
      end = drag.originEnd;
    } else {
      start = drag.originStart;
      end = clamp(minute, drag.originStart + SNAP, 1440);
    }
    return { date: column.date, start, end };
  }

  function blockDown(event: ReactPointerEvent, block: PlanBlock, mode: DragMode) {
    if (event.button !== 0) return;
    const column = event.currentTarget.closest<HTMLElement>('[data-cal-date]');
    if (!column) return;
    event.preventDefault();
    event.stopPropagation();
    const minute = columnMinute(column, event.clientY);
    dragRef.current = {
      id: block.id,
      mode,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      originDate: block.localDate,
      originStart: block.startMinute,
      originEnd: block.endMinute,
      grabOffset: minute - block.startMinute,
      moved: false,
      targetDate: block.localDate,
      targetStart: block.startMinute,
      targetEnd: block.endMinute,
    };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  }

  function blockMove(event: ReactPointerEvent) {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    if (!drag.moved) {
      if (Math.abs(event.clientX - drag.startX) < 4 && Math.abs(event.clientY - drag.startY) < 4) {
        return;
      }
      drag.moved = true;
      setDragId(drag.id);
    }
    const scroll = scrollRef.current;
    if (scroll) {
      const rect = scroll.getBoundingClientRect();
      if (event.clientY < rect.top + 36) scroll.scrollTop -= 10;
      else if (event.clientY > rect.bottom - 36) scroll.scrollTop += 10;
    }
    const target = targetFor(drag, event.clientX, event.clientY);
    if (!target) return;
    drag.targetDate = target.date;
    drag.targetStart = target.start;
    drag.targetEnd = target.end;
    setGhost({
      date: target.date,
      start: target.start,
      end: target.end,
      clientX: event.clientX,
      clientY: event.clientY,
    });
  }

  function blockUp(event: ReactPointerEvent) {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const block = days.flatMap((day) => day.blocks).find((item) => item.id === drag.id);
    const target = targetFor(drag, event.clientX, event.clientY);
    dragRef.current = null;
    setDragId(null);
    setGhost(null);
    if (!block) return;
    if (!drag.moved || !target) {
      openEdit(block, { x: event.clientX, y: event.clientY });
      return;
    }
    if (
      target.date === block.localDate &&
      target.start === block.startMinute &&
      target.end === block.endMinute
    ) {
      openEdit(block, { x: event.clientX, y: event.clientY });
      return;
    }
    invoke('plan_block_update', {
      edit: {
        id: block.id,
        localDate: target.date,
        startMinute: target.start,
        endMinute: target.end,
      },
    }).catch((err) => notify(String(err)));
  }

  function blockCancel() {
    dragRef.current = null;
    setDragId(null);
    setGhost(null);
  }

  function blockKey(event: ReactKeyboardEvent, block: PlanBlock) {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      openEdit(block);
    }
  }

  const periodLabel =
    view === 'day'
      ? dayPeriodLabel(anchor)
      : view === 'week'
        ? weekPeriodLabel(from)
        : monthPeriodLabel(anchor);

  const gridColumns =
    view === 'day'
      ? '3.75rem minmax(0, 1fr)'
      : '3.75rem repeat(7, minmax(7.5rem, 1fr))';

  return (
    <div className="pw-cal-page">
      <header className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-3 rounded-ptw-lg border border-ptw-border bg-ptw-surface px-4 py-2">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <div className="inline-flex items-center rounded-ptw-md border border-ptw-border bg-ptw-surface-2 p-[3px]">
            {(['day', 'week', 'month'] as View[]).map((key) => (
              <button
                key={key}
                type="button"
                onClick={() => setView(key)}
                className={`h-8 rounded-ptw-sm px-3 text-sm transition-colors ${
                  view === key
                    ? 'bg-ptw-accent-soft font-medium text-ptw-accent-ink'
                    : 'text-ptw-text-2 hover:bg-ptw-hover hover:text-ptw-fg'
                }`}
              >
                {key === 'day' ? '日' : key === 'week' ? '周' : '月'}
              </button>
            ))}
          </div>
          <div className="flex items-center gap-0.5">
            <button
              type="button"
              aria-label="上一段"
              onClick={() => shift(-1)}
              className="flex size-8 items-center justify-center rounded-ptw-sm text-ptw-muted hover:bg-ptw-hover hover:text-ptw-fg"
            >
              <ArrowLeft size={15} />
            </button>
            <button
              type="button"
              onClick={goToday}
              className="h-8 rounded-ptw-sm px-3 text-xs font-medium text-ptw-text-2 hover:bg-ptw-hover hover:text-ptw-fg"
            >
              今天
            </button>
            <button
              type="button"
              aria-label="下一段"
              onClick={() => shift(1)}
              className="flex size-8 items-center justify-center rounded-ptw-sm text-ptw-muted hover:bg-ptw-hover hover:text-ptw-fg"
            >
              <ArrowRight size={15} />
            </button>
          </div>
          <strong className="min-w-0 truncate text-sm font-semibold text-ptw-fg">
            {loading && !range ? '正在读取安排…' : periodLabel}
          </strong>
        </div>
        <div className="flex items-center gap-2">
          {view !== 'month' ? (
            <span className="hidden text-[11px] text-ptw-muted-2 sm:inline">
              点格子新建，拖动可先定长度
            </span>
          ) : null}
          <button
            type="button"
            onClick={() => openCreate(anchor, 300, 330)}
            className="inline-flex h-8 items-center gap-1.5 rounded-ptw-sm bg-ptw-accent px-3 text-sm font-medium text-ptw-accent-fg hover:bg-ptw-accent/90"
          >
            <Plus size={15} /> 新建安排
          </button>
        </div>
      </header>

      {range?.storageError ? (
        <p className="pw-warn">计划册现在是只读的：{range.storageError}</p>
      ) : null}

      {view !== 'month' && totalBlocks === 0 && !loading ? (
        <p className="shrink-0 rounded-ptw-md border border-ptw-border/70 bg-ptw-surface-2 px-3 py-2 text-xs text-ptw-muted">
          这一{view === 'day' ? '天' : '周'}还没有安排。点任意时间格，拖动松手就能新建。
        </p>
      ) : null}

      {view === 'month' ? (
        <MonthView
          days={days}
          anchor={anchor}
          today={today}
          loading={loading}
          onOpenDay={(date) => {
            setAnchor(date);
            setView('day');
          }}
          onCreate={(date, at) => openCreate(date, 300, 330, at)}
          onEdit={openEdit}
        />
      ) : (
        <section
          aria-label={view === 'day' ? '一天安排' : '一周安排'}
          className="relative min-h-0 flex-1 overflow-hidden rounded-ptw-lg border border-ptw-border bg-ptw-surface"
        >
          <div
            ref={scrollRef}
            className="relative h-full overflow-auto outline-none [scrollbar-gutter:stable]"
          >
            <div
              className="bg-ptw-surface"
              style={{ minWidth: view === 'week' ? '56.25rem' : undefined }}
            >
              <div
                className="sticky top-0 z-20 grid border-ptw-border border-b bg-ptw-surface/95 backdrop-blur-sm"
                style={{ gridTemplateColumns: gridColumns }}
              >
                <div className="flex items-center justify-center border-ptw-border border-r">
                  <CalendarBlank size={15} className="text-ptw-muted-2" />
                </div>
                {visibleDates.map((date) => {
                  const isToday = date === today;
                  const day = days.find((item) => item.date === date);
                  return (
                    <button
                      key={date}
                      type="button"
                      onClick={() => {
                        setAnchor(date);
                        setView('day');
                      }}
                      className="group min-w-0 border-ptw-border border-r px-2 py-2 text-center last:border-r-0 hover:bg-ptw-hover"
                    >
                      <span
                        className={`flex items-center justify-center gap-1 text-[11px] ${
                          isToday ? 'text-ptw-accent' : 'text-ptw-muted-2'
                        }`}
                      >
                        {weekdayLong(date)}
                      </span>
                      <span
                        className={`mx-auto mt-1 flex size-8 items-center justify-center rounded-full text-sm font-semibold tabular-nums ${
                          isToday
                            ? 'bg-ptw-accent text-ptw-accent-fg'
                            : 'text-ptw-fg group-hover:bg-ptw-surface-2'
                        }`}
                      >
                        {Number(date.slice(8, 10))}
                      </span>
                      <span className="mt-0.5 block h-3 text-[10px] text-ptw-muted-2">
                        {day?.plannedMinutes ? PS.minutes(day.plannedMinutes) : ''}
                      </span>
                    </button>
                  );
                })}
              </div>

              <div className="grid" style={{ gridTemplateColumns: gridColumns }}>
                <TimeGutter />
                {visibleDates.map((date) => (
                  <DayColumn
                    key={date}
                    date={date}
                    isToday={date === today}
                    blocks={days.find((day) => day.date === date)?.blocks ?? []}
                    nowMinute={nowMinute}
                    dragId={dragId}
                    ghost={ghost?.date === date ? ghost : null}
                    preview={preview?.date === date ? preview : null}
                    onSlotDown={slotDown}
                    onSlotMove={slotMove}
                    onSlotUp={slotUp}
                    onSlotCancel={slotCancel}
                    onBlockDown={blockDown}
                    onBlockMove={blockMove}
                    onBlockUp={blockUp}
                    onBlockCancel={blockCancel}
                    onBlockKey={blockKey}
                  />
                ))}
              </div>
            </div>
          </div>
        </section>
      )}

      {draft ? (
        <PlanDialog
          draft={draft}
          titleRef={titleRef}
          onChange={setDraft}
          onClose={closeDraft}
          onSubmit={saveDraft}
          onDelete={removeDraft}
        />
      ) : null}
    </div>
  );
}

function TimeGutter() {
  return (
    <div className="relative border-ptw-border border-r bg-ptw-canvas/25" style={{ height: HOURS * HOUR_HEIGHT }}>
      {Array.from({ length: HOURS }, (_, hour) => (
        <span
          key={hour}
          className={`absolute right-2 text-[10px] text-ptw-muted-2 leading-4 tabular-nums ${
            hour === 0 ? 'translate-y-0' : '-translate-y-1/2'
          }`}
          style={{ top: hour * HOUR_HEIGHT }}
        >
          {pad((4 + hour) % 24)}:00
        </span>
      ))}
    </div>
  );
}

interface DayColumnProps {
  date: string;
  isToday: boolean;
  blocks: PlanBlock[];
  nowMinute: number;
  dragId: string | null;
  ghost: Preview | null;
  preview: Preview | null;
  onSlotDown: (event: ReactPointerEvent<HTMLButtonElement>, date: string, start: number) => void;
  onSlotMove: (event: ReactPointerEvent<HTMLButtonElement>) => void;
  onSlotUp: (event: ReactPointerEvent<HTMLButtonElement>) => void;
  onSlotCancel: () => void;
  onBlockDown: (event: ReactPointerEvent, block: PlanBlock, mode: DragMode) => void;
  onBlockMove: (event: ReactPointerEvent) => void;
  onBlockUp: (event: ReactPointerEvent) => void;
  onBlockCancel: () => void;
  onBlockKey: (event: ReactKeyboardEvent, block: PlanBlock) => void;
}

function DayColumn({
  date,
  isToday,
  blocks,
  nowMinute,
  dragId,
  ghost,
  preview,
  onSlotDown,
  onSlotMove,
  onSlotUp,
  onSlotCancel,
  onBlockDown,
  onBlockMove,
  onBlockUp,
  onBlockCancel,
  onBlockKey,
}: DayColumnProps) {
  return (
    <section
      data-cal-date={date}
      aria-label={`${shortDate(date)} 的安排`}
      className={`relative isolate overflow-hidden border-ptw-border border-r bg-ptw-surface last:border-r-0 ${
        isToday ? 'bg-ptw-accent-soft/25' : ''
      }`}
      style={{
        height: HOURS * HOUR_HEIGHT,
      }}
    >
      {Array.from({ length: HOURS * 2 }, (_, cell) => {
        const start = cell * 30;
        const hourLine = cell % 2 === 1;
        return (
          <div
            key={cell}
            className={`pw-cal-cell relative flex w-full flex-col border-ptw-border/60 border-b ${
              hourLine ? 'is-hour' : ''
            }`}
            style={{ height: CELL_HEIGHT }}
          >
            {[0, 1].map((half) => {
              const minute = start + half * SNAP;
              return (
                <button
                  key={half}
                  type="button"
                  tabIndex={-1}
                  aria-label={`${shortDate(date)} ${PS.clock(minute)} 新建安排`}
                  onPointerDown={(event) => onSlotDown(event, date, minute)}
                  onPointerMove={onSlotMove}
                  onPointerUp={onSlotUp}
                  onPointerCancel={onSlotCancel}
                  onLostPointerCapture={onSlotCancel}
                  className="pw-cal-half block flex-1 border-0 bg-transparent p-0 text-left"
                  style={{ touchAction: 'none' }}
                />
              );
            })}
          </div>
        );
      })}

      {preview ? (
        <div
          className="pointer-events-none absolute inset-x-1 z-20 flex items-start overflow-hidden rounded-ptw-md border border-ptw-accent/70 bg-ptw-accent-soft/80 px-2 py-0.5 font-medium text-[11px] text-ptw-accent-ink leading-4 shadow-sm tabular-nums"
          style={{
            top: (preview.start / 60) * HOUR_HEIGHT,
            height: Math.max(16, ((preview.end - preview.start) / 60) * HOUR_HEIGHT),
          }}
        >
          {PS.clock(preview.start)}–{PS.clock(preview.end % 1440)}
        </div>
      ) : null}

      {blocks.map((block) => {
        const color = eventColor(block);
        const height = Math.max(18, ((block.endMinute - block.startMinute) / 60) * HOUR_HEIGHT - 2);
        const compact = height < 42;
        const active = dragId === block.id;
        return (
          <div
            key={block.id}
            className={`group absolute z-10 rounded-ptw-sm transition-[filter,transform,box-shadow] hover:z-20 hover:shadow-md ${
              active ? 'opacity-40' : ''
            }`}
            style={{
              top: (block.startMinute / 60) * HOUR_HEIGHT,
              height,
              left: `calc(${(block.lane * 100) / block.laneCount}% + 2px)`,
              width: `calc(${100 / block.laneCount}% - 4px)`,
            }}
          >
            <button
              type="button"
              onClick={(event) => event.stopPropagation()}
              onPointerDown={(event) => onBlockDown(event, block, 'move')}
              onPointerMove={onBlockMove}
              onPointerUp={onBlockUp}
              onPointerCancel={onBlockCancel}
              onLostPointerCapture={onBlockCancel}
              onKeyDown={(event) => onBlockKey(event, block)}
              className="ptw-calendar-item ptw-calendar-bar flex size-full cursor-grab touch-none select-none flex-col items-start overflow-hidden rounded-ptw-sm border border-l-[3px] px-1.5 text-left shadow-sm active:cursor-grabbing"
              style={{ ['--calendar-color' as string]: color }}
              aria-label={`${eventLabel(block)}，${PS.clock(block.startMinute)} 到 ${PS.clock(
                block.endMinute % 1440,
              )}`}
            >
              {block.actualMinutes > 0 ? (
                <span
                  aria-hidden
                  className="pointer-events-none absolute inset-x-0 bottom-0 z-0 bg-current opacity-10"
                  style={{ height: `${Math.min(100, (block.actualMinutes / Math.max(1, block.plannedMinutes)) * 100)}%` }}
                />
              ) : null}
              <span className="relative z-10 flex w-full min-w-0 items-center gap-1 text-[11px] font-semibold leading-4">
                <span className={`min-w-0 flex-1 ${compact ? 'truncate' : 'line-clamp-2'}`}>
                  {eventLabel(block)}
                </span>
                {compact ? (
                  <span className="shrink-0 text-[10px] font-normal tabular-nums">
                    {PS.clock(block.startMinute)}
                  </span>
                ) : null}
              </span>
              {compact ? null : (
                <>
                  <span className="relative z-10 mt-0.5 block w-full truncate text-[10px] leading-4 tabular-nums">
                    {PS.clock(block.startMinute)}–{PS.clock(block.endMinute % 1440)}
                    {block.category ? ` · ${PS.label(block.category)}` : ''}
                  </span>
                  {block.reminderMinutes != null ? (
                    <span className="relative z-10 mt-0.5 inline-flex items-center gap-0.5 text-[10px] leading-4 opacity-80">
                      <Bell size={10} /> 提醒
                    </span>
                  ) : null}
                </>
              )}
            </button>
            <span
              aria-hidden
              onPointerDown={(event) => onBlockDown(event, block, 'top')}
              onPointerMove={onBlockMove}
              onPointerUp={onBlockUp}
              onPointerCancel={onBlockCancel}
              className="absolute inset-x-1 top-0 z-20 h-2 cursor-ns-resize opacity-0 group-hover:opacity-100"
            >
              <span className="absolute inset-x-2 top-0.5 h-0.5 rounded-full bg-current opacity-50" />
            </span>
            <span
              aria-hidden
              onPointerDown={(event) => onBlockDown(event, block, 'bottom')}
              onPointerMove={onBlockMove}
              onPointerUp={onBlockUp}
              onPointerCancel={onBlockCancel}
              className="absolute inset-x-1 bottom-0 z-20 h-2 cursor-ns-resize opacity-0 group-hover:opacity-100"
            >
              <span className="absolute inset-x-2 bottom-0.5 h-0.5 rounded-full bg-current opacity-50" />
            </span>
          </div>
        );
      })}

      {ghost ? (
        <div
          className="pointer-events-none absolute inset-x-1 z-30 flex items-start overflow-hidden rounded-ptw-sm border border-l-[3px] border-ptw-accent/70 bg-ptw-accent-soft/80 px-1.5 py-0.5 text-[11px] font-semibold text-ptw-accent-ink leading-4 shadow-md tabular-nums"
          style={{
            top: (ghost.start / 60) * HOUR_HEIGHT,
            height: Math.max(16, ((ghost.end - ghost.start) / 60) * HOUR_HEIGHT),
          }}
        >
          {PS.clock(ghost.start)}–{PS.clock(ghost.end % 1440)}
        </div>
      ) : null}

      {isToday ? (
        <div
          aria-hidden
          className="pointer-events-none absolute inset-x-0 z-30"
          style={{
            top: (nowMinute / 60) * HOUR_HEIGHT,
            borderTop: '1.5px solid rgb(var(--ptw-accent-2))',
          }}
        >
          <span
            className="absolute left-0 rounded-full"
            style={{
              top: -4,
              width: 7,
              height: 7,
              background: 'rgb(var(--ptw-accent-2))',
            }}
          />
        </div>
      ) : null}
    </section>
  );
}

interface MonthViewProps {
  days: PlanDay[];
  anchor: string;
  today: string;
  loading: boolean;
  onOpenDay: (date: string) => void;
  onCreate: (date: string, at?: { x: number; y: number }) => void;
  onEdit: (block: PlanBlock, at?: { x: number; y: number }) => void;
}

function MonthView({ days, anchor, today, loading, onOpenDay, onCreate, onEdit }: MonthViewProps) {
  const month = dateParts(anchor).getMonth();
  return (
    <section className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-ptw-lg border border-ptw-border bg-ptw-surface">
      <div className="grid shrink-0 grid-cols-7 border-ptw-border border-b bg-ptw-surface-2/70">
        {['周一', '周二', '周三', '周四', '周五', '周六', '周日'].map((label) => (
          <div key={label} className="py-2 text-center text-[11px] font-medium text-ptw-muted-2">
            {label}
          </div>
        ))}
      </div>
      <div className="pw-month-grid grid min-h-0 flex-1 grid-cols-7 overflow-auto">
        {days.map((day) => {
          const inMonth = dateParts(day.date).getMonth() === month;
          const isToday = day.date === today;
          return (
            <div
              key={day.date}
              className={`group relative flex min-h-[7.5rem] flex-col overflow-hidden border-ptw-border border-r border-b p-1.5 ${
                inMonth ? 'bg-ptw-surface' : 'bg-ptw-canvas/40'
              }`}
              onClick={(event) =>
                onCreate(day.date, { x: event.clientX, y: event.clientY })
              }
            >
              <div className="flex flex-none items-center justify-between">
                <button
                  type="button"
                  onClick={(event) => {
                    event.stopPropagation();
                    onOpenDay(day.date);
                  }}
                  className={`flex size-7 items-center justify-center rounded-full text-xs font-medium tabular-nums ${
                    isToday
                      ? 'bg-ptw-accent text-ptw-accent-fg'
                      : inMonth
                        ? 'text-ptw-fg hover:bg-ptw-hover'
                        : 'text-ptw-muted-2 hover:bg-ptw-hover'
                  }`}
                >
                  {Number(day.date.slice(8, 10))}
                </button>
              </div>
              <div className="mt-1 min-h-0 flex-1 space-y-0.5 overflow-hidden">
                {day.blocks.slice(0, 3).map((block) => (
                  <button
                    key={block.id}
                    type="button"
                    onClick={(event) => {
                      event.stopPropagation();
                      onEdit(block, { x: event.clientX, y: event.clientY });
                    }}
                    className="ptw-calendar-item ptw-calendar-bar flex h-[18px] w-full min-w-0 shrink-0 items-center gap-1 overflow-hidden rounded-ptw-sm border border-l-[3px] px-1 py-0 text-left text-[10px] leading-4"
                    style={{ ['--calendar-color' as string]: eventColor(block) }}
                  >
                    <span className="shrink-0 tabular-nums opacity-75">
                      {PS.clock(block.startMinute)}
                    </span>
                    <span className="truncate">{eventLabel(block)}</span>
                  </button>
                ))}
              </div>
              {day.blocks.length > 3 ? (
                <button
                  type="button"
                  onClick={(event) => {
                    event.stopPropagation();
                    onOpenDay(day.date);
                  }}
                  className="mt-0.5 flex-none text-left text-[10px] font-medium text-ptw-accent-ink hover:underline"
                >
                  还有 {day.blocks.length - 3} 项
                </button>
              ) : null}
              {day.blocks.length === 0 && inMonth && !loading ? (
                <button
                  type="button"
                  onClick={(event) => {
                    event.stopPropagation();
                    onCreate(day.date, { x: event.clientX, y: event.clientY });
                  }}
                  className="pw-month-add absolute inset-1 items-center justify-center rounded-ptw-sm border border-ptw-border border-dashed text-[10px] text-ptw-muted-2"
                >
                  新建安排
                </button>
              ) : null}
            </div>
          );
        })}
      </div>
    </section>
  );
}

interface PlanDialogProps {
  draft: Draft;
  titleRef: RefObject<HTMLInputElement | null>;
  onChange: (draft: Draft | null) => void;
  onClose: () => void;
  onSubmit: (event: FormEvent) => void;
  onDelete: () => void;
}

function PlanDialog({ draft, titleRef, onChange, onClose, onSubmit, onDelete }: PlanDialogProps) {
  const duration = Math.max(0, draft.end - draft.start);
  const popRef = useRef<HTMLFormElement | null>(null);
  const [timeOpen, setTimeOpen] = useState(false);
  const [noteOpen, setNoteOpen] = useState(Boolean(draft.note));
  const [pos, setPos] = useState(() => ({
    left: (draft.anchor?.x ?? window.innerWidth / 2) + 12,
    top: (draft.anchor?.y ?? 140) + 10,
  }));

  useLayoutEffect(() => {
    const element = popRef.current;
    if (!element) return;
    const rect = element.getBoundingClientRect();
    const anchor = draft.anchor ?? { x: window.innerWidth / 2, y: 140 };
    let left = anchor.x + 14;
    if (left + rect.width > window.innerWidth - 8) left = anchor.x - rect.width - 14;
    left = clamp(left, 8, Math.max(8, window.innerWidth - rect.width - 8));
    let top = anchor.y + 10;
    if (top + rect.height > window.innerHeight - 8) top = anchor.y - rect.height - 10;
    top = clamp(top, 8, Math.max(8, window.innerHeight - rect.height - 8));
    setPos({ left, top });
  }, [draft.anchor, timeOpen, noteOpen]);

  function setStart(value: string) {
    const minute = clockMinute(value);
    if (minute == null) return;
    const end = draft.end <= minute ? Math.min(1440, minute + 30) : draft.end;
    onChange({ ...draft, start: minute, end });
  }

  function setEnd(value: string) {
    const minute = clockMinute(value, true);
    if (minute == null) return;
    onChange({ ...draft, end: Math.max(draft.start + SNAP, minute) });
  }

  return (
    <div
      className="pw-plan-layer"
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <form
        ref={popRef}
        role="dialog"
        aria-modal="false"
        aria-label={draft.mode === 'create' ? '新建安排' : '编辑安排'}
        className="pw-plan-pop"
        style={{ left: pos.left, top: pos.top }}
        onSubmit={onSubmit}
        onPointerDown={(event) => event.stopPropagation()}
      >
        <div className="pw-plan-head">
          <input
            ref={titleRef}
            value={draft.title}
            onChange={(event) => onChange({ ...draft, title: event.target.value })}
            placeholder="例如：画线稿"
            maxLength={80}
            className="pw-plan-title"
          />
          <button
            type="button"
            aria-label="关闭"
            onClick={onClose}
            className="pw-plan-x"
          >
            <X size={15} />
          </button>
        </div>

        <button
          type="button"
          className="pw-plan-when"
          aria-expanded={timeOpen}
          onClick={() => setTimeOpen((open) => !open)}
        >
          <CalendarBlank size={14} />
          <span>
            {shortDate(draft.date)} {weekdayLong(draft.date)}
          </span>
          <span className="pw-plan-when-time">
            {PS.clock(draft.start)}–{PS.clock(draft.end % 1440)}
          </span>
          <span className="pw-plan-when-meta">{PS.minutes(duration)}</span>
          <CaretDown size={12} className={timeOpen ? 'rotate-180' : ''} />
        </button>

        {timeOpen ? (
          <div className="pw-plan-timegrid">
            <label className="pw-plan-mini">
              <span>日期</span>
              <input
                type="date"
                value={draft.date}
                onChange={(event) => {
                  if (event.target.value) onChange({ ...draft, date: event.target.value });
                }}
              />
            </label>
            <label className="pw-plan-mini">
              <span>开始</span>
              <input
                type="time"
                step={900}
                value={PS.clock(draft.start)}
                onChange={(event) => setStart(event.target.value)}
              />
            </label>
            <label className="pw-plan-mini">
              <span>结束</span>
              <input
                type="time"
                step={900}
                value={PS.clock(draft.end % 1440)}
                onChange={(event) => setEnd(event.target.value)}
              />
            </label>
          </div>
        ) : null}

        <div className="pw-plan-fields">
          <label className="pw-plan-row">
            <Tag size={14} />
            <select
              value={draft.category}
              onChange={(event) => onChange({ ...draft, category: event.target.value })}
            >
              <option value="">不指定类别</option>
              {PS.cats.map((cat) => (
                <option key={cat.key} value={cat.key}>
                  {cat.label}
                </option>
              ))}
            </select>
          </label>
          <div className="pw-plan-duo">
            <label className="pw-plan-row">
              <Bell size={14} />
              <select
                value={draft.reminder == null ? '' : String(draft.reminder)}
                onChange={(event) =>
                  onChange({
                    ...draft,
                    reminder: event.target.value === '' ? null : Number(event.target.value),
                  })
                }
              >
                {REMINDER_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.value === '' ? '不提醒' : option.label}
                  </option>
                ))}
              </select>
            </label>
            {draft.mode === 'create' ? (
              <label className="pw-plan-row">
                <Repeat size={14} />
                <select
                  value={draft.repeat}
                  onChange={(event) => onChange({ ...draft, repeat: event.target.value })}
                >
                  {REPEAT_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <span className="pw-plan-row pw-plan-hint">重复安排在新建时设置</span>
            )}
          </div>
        </div>

        {noteOpen ? (
          <textarea
            value={draft.note}
            onChange={(event) => onChange({ ...draft, note: event.target.value })}
            rows={2}
            placeholder="备注"
            className="pw-plan-note"
          />
        ) : (
          <button type="button" className="pw-plan-more" onClick={() => setNoteOpen(true)}>
            <NotePencil size={14} /> 添加备注
          </button>
        )}

        <footer className="pw-plan-foot">
          <div>
            {draft.mode === 'edit' ? (
              <button type="button" onClick={onDelete} className="pw-plan-delete">
                <Trash size={14} /> 删除
              </button>
            ) : null}
          </div>
          <div className="flex gap-2">
            <button type="button" onClick={onClose} className="pw-plan-cancel">
              取消
            </button>
            <button type="submit" className="pw-plan-save">
              保存
            </button>
          </div>
        </footer>
      </form>
    </div>
  );
}
