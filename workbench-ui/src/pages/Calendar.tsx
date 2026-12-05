import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  KeyboardEvent as ReactKeyboardEvent,
  PointerEvent as ReactPointerEvent,
  RefObject,
} from 'react';
import {
  ArrowLeft,
  ArrowRight,
  CalendarCheck,
  Copy,
  Trash,
} from '@phosphor-icons/react';
import {
  PS,
  PlanBoard,
  PlanBlock,
  PlanDay,
  dateParts,
  invoke,
  listen,
  weekday,
} from '../lib/perch';

const HOUR = 56;
const SNAP = 15;

type DragMode = 'move' | 'top' | 'bottom';

interface DragState {
  id: string;
  mode: DragMode;
  pointerId: number;
  startX: number;
  startY: number;
  startContentY: number;
  lastX: number;
  lastY: number;
  origDate: string;
  origStart: number;
  origEnd: number;
  moved: boolean;
  raf: number;
  targetDate: string;
  targetStart: number;
  targetEnd: number;
}

interface Ghost {
  col: number;
  start: number;
  end: number;
}

interface CalendarProps {
  notify: (message: string, action?: { label: string; run: () => void }) => void;
}

function fmtDate(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(
    date.getDate(),
  ).padStart(2, '0')}`;
}

function shiftDate(text: string, days: number): string {
  const date = dateParts(text);
  date.setDate(date.getDate() + days);
  return fmtDate(date);
}

function weekLabel(monday: string): string {
  const start = dateParts(monday);
  const end = dateParts(shiftDate(monday, 6));
  return `${start.getFullYear()} 年 ${start.getMonth() + 1} 月 ${start.getDate()} 日 – ${
    end.getMonth() + 1
  } 月 ${end.getDate()} 日`;
}

function minuteFromFour(): number {
  const now = new Date();
  return (now.getHours() * 60 + now.getMinutes() - 240 + 1440) % 1440;
}

function minuteOfInput(value: string): number | null {
  const [hours, minutes] = String(value || '').split(':').map(Number);
  if (Number.isNaN(hours) || Number.isNaN(minutes)) return null;
  return (hours * 60 + minutes - 240 + 1440) % 1440;
}

function clamp(value: number, low: number, high: number) {
  return Math.max(low, Math.min(high, value));
}

export default function Calendar({ notify }: CalendarProps) {
  const [board, setBoard] = useState<PlanBoard | null>(null);
  const [week, setWeek] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [ghost, setGhost] = useState<Ghost | null>(null);
  const [dragging, setDragging] = useState<string | null>(null);
  const daysRef = useRef<HTMLDivElement | null>(null);
  const hoursRef = useRef<HTMLDivElement | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const boardRef = useRef<PlanBoard | null>(null);
  const weekRef = useRef<string | null>(null);
  const titleTimer = useRef<number | undefined>(undefined);
  const noteTimer = useRef<number | undefined>(undefined);
  const titleInput = useRef<HTMLInputElement | null>(null);
  const pendingFocus = useRef(false);

  boardRef.current = board;
  weekRef.current = week;

  const load = useCallback(async (target: string | null) => {
    try {
      const next = await invoke<PlanBoard>('plan_board', { week: target });
      setBoard(next);
      setWeek(next.monday);
    } catch (err) {
      notify(String(err));
    }
  }, [notify]);

  useEffect(() => {
    void load(null);
    const off = listen('perch:plan', () => {
      void load(weekRef.current);
    });
    return () => {
      void off.then((fn) => fn());
      window.clearTimeout(titleTimer.current);
      window.clearTimeout(noteTimer.current);
    };
  }, [load]);

  const selectedBlock = board?.days.flatMap((day) => day.blocks).find((block) => block.id === selected) ?? null;

  useEffect(() => {
    if (pendingFocus.current && selectedBlock) {
      pendingFocus.current = false;
      requestAnimationFrame(() => titleInput.current?.focus());
    }
  }, [selectedBlock]);

  function commit(edit: Record<string, unknown>) {
    return invoke('plan_block_update', { edit }).catch((err) => notify(String(err)));
  }

  function removeBlock(id: string) {
    const block = boardRef.current?.days.flatMap((day) => day.blocks).find((item) => item.id === id);
    invoke('plan_block_remove', { id })
      .then(() => {
        if (selected === id) setSelected(null);
        notify('已删除计划块', block
          ? {
              label: '撤销',
              run: () => {
                invoke('plan_block_restore', { id }).catch((err) => notify(String(err)));
              },
            }
          : undefined);
      })
      .catch((err) => notify(String(err)));
  }

  function duplicateBlock(block: PlanBlock) {
    invoke<string>('plan_block_add', {
      block: {
        localDate: block.localDate,
        startMinute: block.startMinute,
        endMinute: block.endMinute,
        category: block.category,
        title: block.title,
      },
    })
      .then((id) => {
        setSelected(id);
        notify('已复制计划块');
      })
      .catch((err) => notify(String(err)));
  }

  function addAt(date: string, start: number) {
    invoke<string>('plan_block_add', {
      block: {
        localDate: date,
        startMinute: start,
        endMinute: Math.min(1440, start + 30),
        category: null,
        title: '',
      },
    })
      .then((id) => {
        setSelected(id);
        pendingFocus.current = true;
      })
      .catch((err) => notify(String(err)));
  }

  function startDrag(event: ReactPointerEvent, block: PlanBlock, mode: DragMode) {
    if (event.button !== 0 || !daysRef.current) return;
    event.preventDefault();
    event.stopPropagation();
    const days = daysRef.current;
    const rect = days.getBoundingClientRect();
    dragRef.current = {
      id: block.id,
      mode,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      startContentY: event.clientY - rect.top + days.scrollTop,
      lastX: event.clientX,
      lastY: event.clientY,
      origDate: block.localDate,
      origStart: block.startMinute,
      origEnd: block.endMinute,
      moved: false,
      raf: 0,
      targetDate: block.localDate,
      targetStart: block.startMinute,
      targetEnd: block.endMinute,
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', cancel);
    window.addEventListener('blur', cancel);
    document.addEventListener('visibilitychange', onVisibility);
    document.addEventListener('keydown', onKey);
  }

  function detach() {
    const drag = dragRef.current;
    if (drag) {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', cancel);
      window.removeEventListener('blur', cancel);
      document.removeEventListener('visibilitychange', onVisibility);
      document.removeEventListener('keydown', onKey);
      if (drag.raf) cancelAnimationFrame(drag.raf);
    }
    dragRef.current = null;
    setGhost(null);
    setDragging(null);
  }

  function onVisibility() {
    if (document.hidden) cancel();
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      cancel();
    }
  }

  function cancel() {
    detach();
  }

  function updateGhost() {
    const drag = dragRef.current;
    const days = daysRef.current;
    const current = boardRef.current;
    if (!drag || !days || !current) return;
    const rect = days.getBoundingClientRect();
    const colWidth = rect.width / 7;
    const col = clamp(Math.floor((drag.lastX - rect.left) / colWidth), 0, 6);
    const contentY = drag.lastY - rect.top + days.scrollTop;
    const pointerMinute = (contentY / HOUR) * 60;
    const snapped = Math.round(pointerMinute / SNAP) * SNAP;
    const startPointer = Math.round(((drag.startContentY / HOUR) * 60) / SNAP) * SNAP;

    let start = drag.origStart;
    let end = drag.origEnd;
    if (drag.mode === 'move') {
      const length = drag.origEnd - drag.origStart;
      const delta = snapped - startPointer;
      start = clamp(drag.origStart + delta, 0, 1440 - length);
      end = start + length;
    } else if (drag.mode === 'top') {
      start = clamp(snapped, 0, drag.origEnd - SNAP);
    } else {
      end = clamp(snapped, drag.origStart + SNAP, 1440);
    }
    drag.targetDate = current.days[col].date;
    drag.targetStart = start;
    drag.targetEnd = end;
    setGhost((old) =>
      old && old.col === col && old.start === start && old.end === end
        ? old
        : { col, start, end },
    );
  }

  function onMove(event: PointerEvent) {
    const drag = dragRef.current;
    if (!drag) return;
    drag.lastX = event.clientX;
    drag.lastY = event.clientY;
    if (!drag.moved) {
      if (Math.abs(event.clientX - drag.startX) < 6 && Math.abs(event.clientY - drag.startY) < 6) return;
      drag.moved = true;
      setDragging(drag.id);
    }
    updateGhost();
    autoScroll();
  }

  function autoScroll() {
    const drag = dragRef.current;
    const days = daysRef.current;
    if (!drag || !days || drag.raf) return;
    const edge = 38;
    const rect = days.getBoundingClientRect();
    if (drag.lastY >= rect.top + edge && drag.lastY <= rect.bottom - edge) return;
    const tick = () => {
      const active = dragRef.current;
      if (!active) return;
      const box = days.getBoundingClientRect();
      let delta = 0;
      if (active.lastY < box.top + edge) delta = -Math.ceil((box.top + edge - active.lastY) / 4);
      else if (active.lastY > box.bottom - edge) delta = Math.ceil((active.lastY - (box.bottom - edge)) / 4);
      if (!delta) {
        active.raf = 0;
        return;
      }
      const before = days.scrollTop;
      days.scrollTop += clamp(delta, -12, 12);
      updateGhost();
      if (days.scrollTop !== before) active.raf = requestAnimationFrame(tick);
      else active.raf = 0;
    };
    drag.raf = requestAnimationFrame(tick);
  }

  function onUp() {
    const drag = dragRef.current;
    if (!drag) return;
    const moved = drag.moved;
    const payload = {
      id: drag.id,
      localDate: drag.targetDate,
      startMinute: drag.targetStart,
      endMinute: drag.targetEnd,
    };
    detach();
    setSelected(drag.id);
    if (moved) {
      void commit(payload);
    } else {
      pendingFocus.current = true;
    }
  }

  function onEmptyDown(event: ReactPointerEvent<HTMLDivElement>, day: PlanDay) {
    if (event.button !== 0) return;
    if ((event.target as HTMLElement).closest('.pw-cal-block')) return;
    const col = event.currentTarget;
    const startX = event.clientX;
    const startY = event.clientY;
    const up = (upEvent: PointerEvent) => {
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      if (Math.abs(upEvent.clientX - startX) > 5 || Math.abs(upEvent.clientY - startY) > 5) return;
      const rect = col.getBoundingClientRect();
      const minute = Math.floor((((upEvent.clientY - rect.top) / HOUR) * 60) / SNAP) * SNAP;
      addAt(day.date, clamp(minute, 0, 1410));
    };
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  }

  function onBlockKey(event: ReactKeyboardEvent, block: PlanBlock) {
    if (event.key === 'Escape') {
      setSelected(null);
      return;
    }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault();
      removeBlock(block.id);
      return;
    }
    if (!board) return;
    const index = board.days.findIndex((day) => day.date === block.localDate);
    let date = block.localDate;
    let start = block.startMinute;
    let end = block.endMinute;
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      event.preventDefault();
      const next = index + (event.key === 'ArrowLeft' ? -1 : 1);
      if (next < 0 || next >= board.days.length) return;
      date = board.days[next].date;
    } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      event.preventDefault();
      const step = event.key === 'ArrowUp' ? -SNAP : SNAP;
      if (event.shiftKey) {
        end = clamp(end + step, start + SNAP, 1440);
      } else {
        const length = end - start;
        start = clamp(start + step, 0, 1440 - length);
        end = start + length;
      }
    } else {
      return;
    }
    void commit({ id: block.id, localDate: date, startMinute: start, endMinute: end });
  }

  function changeWeek(days: number) {
    if (!board) return;
    void load(shiftDate(board.monday, days));
  }

  function saveSpan(startText: string, endText: string) {
    if (!selectedBlock) return;
    const start = minuteOfInput(startText);
    let end = minuteOfInput(endText);
    if (start == null || end == null) return;
    if (end === 0) end = 1440;
    if (end <= start) end = Math.min(1440, start + SNAP);
    void commit({ id: selectedBlock.id, startMinute: start, endMinute: end });
  }

  const nowMinute = minuteFromFour();

  return (
    <div className="pw-cal">
      <div className="pw-cal-toolbar">
        <div className="pw-week-nav">
          <button type="button" className="pw-icon-btn" aria-label="上一周" onClick={() => changeWeek(-7)}>
            <ArrowLeft size={16} />
          </button>
          <button type="button" className="pw-icon-btn" aria-label="下一周" onClick={() => changeWeek(7)}>
            <ArrowRight size={16} />
          </button>
          <button type="button" className="pw-btn-ghost" onClick={() => void load(null)}>
            本周
          </button>
          <strong>{board ? weekLabel(board.monday) : '正在读计划…'}</strong>
        </div>
        <span className="pw-cal-hint">点空白新建 30 分钟；拖动块换时间，拖上下沿改时长。</span>
      </div>

      {board?.storageError ? <p className="pw-warn">计划册现在是只读的：{board.storageError}</p> : null}

      <div className="pw-cal-grid">
        <section className="pw-cal-board" aria-label="一周计划">
          <div className="pw-cal-head">
            <div className="pw-cal-gutter" />
            {board?.days.map((day) => (
              <div key={day.date} className={`pw-cal-day-head${day.date === board.today ? ' is-today' : ''}`}>
                <b>{weekday(day.date)}</b>
                <span>
                  {Number(day.date.slice(5, 7))}/{Number(day.date.slice(8, 10))}
                </span>
                <small>{day.plannedMinutes ? `计划 ${day.plannedMinutes}` : ' '}</small>
              </div>
            ))}
          </div>
          <div className="pw-cal-body">
            <div className="pw-cal-hours" ref={hoursRef} aria-hidden="true">
              <div style={{ height: 24 * HOUR }} />
              {Array.from({ length: 24 }, (_, index) => (
                <span key={index} style={{ top: index === 0 ? 10 : index * HOUR }}>
                  {String((4 + index) % 24).padStart(2, '0')}:00
                </span>
              ))}
            </div>
            <div
              className="pw-cal-days"
              ref={daysRef}
              onScroll={(event) => {
                if (hoursRef.current) hoursRef.current.scrollTop = event.currentTarget.scrollTop;
              }}
            >
              {board?.days.map((day, colIndex) => (
                <div
                  key={day.date}
                  className={`pw-cal-col${day.date === board.today ? ' is-today' : ''}`}
                  onPointerDown={(event) => onEmptyDown(event, day)}
                >
                  {day.blocks.map((block) => {
                    const color = PS.color(block.category ?? '');
                    const actual =
                      block.plannedMinutes > 0
                        ? Math.min(100, (block.actualMinutes / block.plannedMinutes) * 100)
                        : 0;
                    return (
                      <div
                        key={block.id}
                        className={[
                          'pw-cal-block',
                          selected === block.id ? 'is-selected' : '',
                          dragging === block.id ? 'is-dragging' : '',
                        ].join(' ')}
                        role="button"
                        tabIndex={0}
                        style={{
                          left: `calc(${(block.lane * 100) / block.laneCount}% + 3px)`,
                          width: `calc(${100 / block.laneCount}% - 6px)`,
                          top: (block.startMinute / 60) * HOUR,
                          height: Math.max(8, ((block.endMinute - block.startMinute) / 60) * HOUR),
                          ['--cat' as string]: color,
                          ['--actual' as string]: `${actual}%`,
                        }}
                        aria-label={`${block.title || PS.label(block.category ?? '')}，${PS.clock(block.startMinute)} 到 ${PS.clock(block.endMinute)}`}
                        onPointerDown={(event) => startDrag(event, block, 'move')}
                        onKeyDown={(event) => onBlockKey(event, block)}
                      >
                        <span className="pw-cal-block-title">
                          {block.title || (block.category ? PS.label(block.category) : '学习')}
                        </span>
                        {block.endMinute - block.startMinute >= 45 ? (
                          <span className="pw-cal-block-meta">
                            {PS.clock(block.startMinute)}–{PS.clock(block.endMinute)}
                            {block.actualMinutes > 0 ? ` · 实 ${block.actualMinutes}` : ''}
                          </span>
                        ) : null}
                        <i className="pw-cal-actual" />
                        <i
                          className="pw-cal-resize is-top"
                          onPointerDown={(event) => startDrag(event, block, 'top')}
                        />
                        <i
                          className="pw-cal-resize is-bottom"
                          onPointerDown={(event) => startDrag(event, block, 'bottom')}
                        />
                      </div>
                    );
                  })}
                  {ghost && ghost.col === colIndex ? (
                    <div
                      className="pw-cal-ghost"
                      style={{
                        top: (ghost.start / 60) * HOUR,
                        height: Math.max(8, ((ghost.end - ghost.start) / 60) * HOUR),
                      }}
                    >
                      {PS.clock(ghost.start)}–{PS.clock(ghost.end)}
                    </div>
                  ) : null}
                  {day.date === board.today ? (
                    <div className="pw-cal-now" style={{ top: (nowMinute / 60) * HOUR }} />
                  ) : null}
                </div>
              ))}
            </div>
          </div>
          {board && board.days.every((day) => day.blocks.length === 0) ? (
            <p className="pw-cal-empty">这一周还是空的。点任意一天的空白处，先放一个 30 分钟的时间块。</p>
          ) : null}
        </section>

        <aside className="pw-inspector">
          {!selectedBlock ? (
            <>
              <h2>计划块</h2>
              <p className="pw-empty">点一个计划块来改标题、类别与时间。拖动块可以整段换时间，拖动上下沿可以改时长。</p>
            </>
          ) : (
            <PlanInspector
              key={selectedBlock.id}
              block={selectedBlock}
              days={board?.days ?? []}
              titleInput={titleInput}
              onTitle={(value) => {
                window.clearTimeout(titleTimer.current);
                titleTimer.current = window.setTimeout(
                  () => commit({ id: selectedBlock.id, title: value }),
                  450,
                );
              }}
              onNote={(value) => {
                window.clearTimeout(noteTimer.current);
                noteTimer.current = window.setTimeout(
                  () => commit({ id: selectedBlock.id, note: value }),
                  600,
                );
              }}
              onCategory={(value) =>
                commit({
                  id: selectedBlock.id,
                  category: value || null,
                  clearCategory: value === '',
                })
              }
              onDate={(value) => commit({ id: selectedBlock.id, localDate: value })}
              onSpan={saveSpan}
              onDelete={() => removeBlock(selectedBlock.id)}
              onDuplicate={() => duplicateBlock(selectedBlock)}
            />
          )}
        </aside>
      </div>
    </div>
  );
}

interface InspectorProps {
  block: PlanBlock;
  days: PlanDay[];
  titleInput: RefObject<HTMLInputElement | null>;
  onTitle: (value: string) => void;
  onNote: (value: string) => void;
  onCategory: (value: string) => void;
  onDate: (value: string) => void;
  onSpan: (start: string, end: string) => void;
  onDelete: () => void;
  onDuplicate: () => void;
}

function PlanInspector({
  block,
  days,
  titleInput,
  onTitle,
  onNote,
  onCategory,
  onDate,
  onSpan,
  onDelete,
  onDuplicate,
}: InspectorProps) {
  return (
    <>
      <div className="pw-inspector-head">
        <h2>计划块</h2>
        <span>{block.plannedMinutes} 分钟</span>
      </div>
      <label className="pw-field">
        <span>标题</span>
        <input ref={titleInput} defaultValue={block.title} placeholder="例如：背 Unit 3" onChange={(event) => onTitle(event.target.value)} />
      </label>
      <label className="pw-field">
        <span>类别</span>
        <select value={block.category ?? ''} onChange={(event) => onCategory(event.target.value)}>
          <option value="">不指定</option>
          {PS.cats.map((cat) => (
            <option key={cat.key} value={cat.key}>
              {cat.label}
            </option>
          ))}
        </select>
      </label>
      <label className="pw-field">
        <span>日期</span>
        <select value={block.localDate} onChange={(event) => onDate(event.target.value)}>
          {days.map((day) => (
            <option key={day.date} value={day.date}>
              {Number(day.date.slice(5, 7))}/{Number(day.date.slice(8, 10))} · {weekday(day.date)}
            </option>
          ))}
        </select>
      </label>
      <div className="pw-field-row">
        <label className="pw-field">
          <span>开始</span>
          <input
            type="time"
            value={PS.clock(block.startMinute)}
            onChange={(event) => onSpan(event.target.value, PS.clock(block.endMinute))}
          />
        </label>
        <label className="pw-field">
          <span>结束</span>
          <input
            type="time"
            value={PS.clock(block.endMinute)}
            onChange={(event) => onSpan(PS.clock(block.startMinute), event.target.value)}
          />
        </label>
      </div>
      <p className="pw-inspector-actual">
        实际 {block.actualMinutes} 分钟
        {block.actualMinutes === 0 ? '（还没有对应的学习记录）' : ''}
      </p>
      <label className="pw-field">
        <span>备注</span>
        <textarea defaultValue={block.note} rows={3} placeholder="写点什么，下次看到能想起来" onChange={(event) => onNote(event.target.value)} />
      </label>
      <div className="pw-inspector-actions">
        <button type="button" className="pw-btn-ghost" onClick={onDuplicate}>
          <Copy size={15} /> 复制
        </button>
        <button type="button" className="pw-btn-ghost is-danger" onClick={onDelete}>
          <Trash size={15} /> 删除
        </button>
      </div>
      <p className="pw-inspector-foot">
        <CalendarCheck size={14} /> 方向键移动 15 分钟，Shift+↑↓ 改时长，Delete 删除。
      </p>
    </>
  );
}
