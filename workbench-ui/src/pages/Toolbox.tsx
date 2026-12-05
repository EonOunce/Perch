import { useEffect, useRef, useState } from 'react';
import {
  Bell,
  Check,
  NotePencil,
  Pause,
  Play,
  Plus,
  Timer,
  Trash,
} from '@phosphor-icons/react';
import {
  PomodoroClock,
  Reminder,
  ToolNote,
  ToolView,
  Todo,
  errorText,
  invoke,
  listen,
} from '../lib/perch';

interface ToolboxProps {
  notify: (message: string, action?: { label: string; run: () => void }) => void;
}

function two(value: number): string {
  return String(Math.max(0, Math.floor(value))).padStart(2, '0');
}

function clockOf(seconds: number): string {
  return `${two(seconds / 60)}:${two(seconds % 60)}`;
}

function dueLabel(dueAt: string, now: number): string {
  const due = new Date(dueAt).getTime();
  if (Number.isNaN(due)) return dueAt;
  const diff = due - now;
  const minutes = Math.round(Math.abs(diff) / 60_000);
  if (diff < 0) return minutes < 60 ? `已过 ${minutes} 分钟` : `已过 ${Math.round(minutes / 60)} 小时`;
  if (minutes < 60) return `${minutes} 分钟后`;
  return `${Math.round(minutes / 60)} 小时后`;
}

function localDateInput(date: Date): string {
  const offset = date.getTimezoneOffset() * 60_000;
  return new Date(date.getTime() - offset).toISOString().slice(0, 16);
}

function toLocalIso(value: string): string {
  const date = new Date(value);
  const pad = (number: number) => String(Math.abs(number)).padStart(2, '0');
  const offset = -date.getTimezoneOffset();
  const sign = offset >= 0 ? '+' : '-';
  return `${value}:00${sign}${pad(offset / 60)}:${pad(offset % 60)}`;
}

export default function Toolbox({ notify }: ToolboxProps) {
  const [tools, setTools] = useState<ToolView | null>(null);
  const [clock, setClock] = useState<PomodoroClock | null>(null);
  const [workInput, setWorkInput] = useState(25);
  const [breakInput, setBreakInput] = useState(5);
  const [todoText, setTodoText] = useState('');
  const [reminderText, setReminderText] = useState('');
  const [dueInput, setDueInput] = useState(() => localDateInput(new Date(Date.now() + 3_600_000)));
  const [now, setNow] = useState(() => Date.now());
  const notified = useRef(new Set<string>());
  const clockRef = useRef<PomodoroClock | null>(null);

  function apply(next: ToolView) {
    setTools(next);
  }

  function adopt(next: ToolView) {
    setTools(next);
    setWorkInput(next.pomodoro.workMinutes);
    setBreakInput(next.pomodoro.breakMinutes);
  }

  function adoptClock(next: PomodoroClock) {
    clockRef.current = next;
    setClock(next);
  }

  useEffect(() => {
    Promise.all([invoke<ToolView>('tools_state'), invoke<PomodoroClock>('pomodoro_state')])
      .then(([view, tick]) => {
        adopt(view);
        adoptClock(tick);
      })
      .catch((err) => notify(errorText(err)));
  }, [notify]);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 20_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    let alive = true;
    const tick = () => {
      invoke<PomodoroClock>('pomodoro_state')
        .then((next) => {
          if (!alive) return;
          const prev = clockRef.current;
          if (prev && prev.running && !next.running && prev.phase !== next.phase) {
            notify(next.phase === 'work' ? '休息结束，回来再专注一轮' : '这一轮专注结束，起来走走');
          }
          adoptClock(next);
        })
        .catch(() => {});
    };
    void tick();
    const timer = window.setInterval(tick, 1000);
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen('perch:pomodoro', tick).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      alive = false;
      disposed = true;
      window.clearInterval(timer);
      unlisten?.();
    };
  }, [notify]);

  useEffect(() => {
    if (!tools) return;
    for (const reminder of tools.reminders) {
      if (reminder.done || notified.current.has(reminder.id)) continue;
      if (new Date(reminder.dueAt).getTime() > now) continue;
      notified.current.add(reminder.id);
      notify(`提醒：${reminder.text}`);
    }
  }, [tools, now, notify]);

  const phase = clock?.phase ?? 'work';
  const remaining = clock?.remainingSeconds ?? 25 * 60;
  const running = clock?.running ?? false;
  const long = (phase === 'work' ? clock?.workMinutes ?? 25 : clock?.breakMinutes ?? 5) * 60;
  const percent = long > 0 ? Math.min(100, ((long - remaining) / long) * 100) : 0;

  async function startPause() {
    try {
      adoptClock(await invoke<PomodoroClock>(running ? 'pomodoro_pause' : 'pomodoro_start'));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function reset() {
    try {
      adoptClock(await invoke<PomodoroClock>('pomodoro_reset'));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function toggleFloat() {
    try {
      await invoke('float_toggle');
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function savePomodoro() {
    try {
      const next = await invoke<ToolView>('pomodoro_set', {
        workMinutes: Math.max(1, Math.min(180, workInput || 25)),
        breakMinutes: Math.max(1, Math.min(60, breakInput || 5)),
      });
      adopt(next);
      adoptClock(await invoke<PomodoroClock>('pomodoro_state'));
      notify('番茄钟时长已保存');
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function addTodo() {
    const text = todoText.trim();
    if (!text) return;
    try {
      apply(await invoke<ToolView>('todo_add', { text }));
      setTodoText('');
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function toggleTodo(todo: Todo) {
    try {
      apply(await invoke<ToolView>('todo_toggle', { id: todo.id, done: !todo.done }));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function removeTodo(todo: Todo) {
    try {
      apply(await invoke<ToolView>('todo_remove', { id: todo.id }));
      notify('已删除待办', {
        label: '撤销',
        run: () => {
          invoke<ToolView>('todo_add', { text: todo.text })
            .then(apply)
            .catch((err) => notify(errorText(err)));
        },
      });
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function addNote() {
    try {
      apply(await invoke<ToolView>('tool_note_add'));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function saveNote(note: ToolNote, text: string) {
    if (text === note.text) return;
    try {
      apply(await invoke<ToolView>('tool_note_update', { id: note.id, text }));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function removeNote(id: string) {
    try {
      apply(await invoke<ToolView>('tool_note_remove', { id }));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function addReminder() {
    const text = reminderText.trim();
    if (!text || !dueInput) return;
    try {
      apply(
        await invoke<ToolView>('reminder_add', {
          text,
          dueAt: toLocalIso(dueInput),
        }),
      );
      setReminderText('');
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function toggleReminder(reminder: Reminder) {
    try {
      apply(
        await invoke<ToolView>('reminder_toggle', {
          id: reminder.id,
          done: !reminder.done,
        }),
      );
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function removeReminder(id: string) {
    try {
      apply(await invoke<ToolView>('reminder_remove', { id }));
    } catch (err) {
      notify(errorText(err));
    }
  }

  const openTodos = tools?.todos.filter((todo) => !todo.done).length ?? 0;
  const openReminders = tools?.reminders.filter((reminder) => !reminder.done).length ?? 0;

  return (
    <div className="pw-toolbox">
      {tools?.storageError ? (
        <p className="pw-warn">工具箱现在是只读的：{tools.storageError}</p>
      ) : null}

      <div className="pw-tool-grid">
        <section className="pw-card pw-pomo">
          <div className="pw-card-head">
            <div>
              <h2><Timer size={16} /> 番茄钟</h2>
              <p>{phase === 'work' ? '专注一段时间，结束再休息。' : '休息一下，不催你回来。'}</p>
            </div>
            <span className={`pw-pomo-phase is-${phase}`}>{phase === 'work' ? '专注' : '休息'}</span>
          </div>
          <div
            className="pw-pomo-ring"
            style={{ ['--p' as string]: `${percent}%` }}
          >
            <div>
              <strong>{clockOf(remaining)}</strong>
              <span>{running ? '正在走' : '停在这里'}</span>
            </div>
          </div>
          <div className="pw-pomo-actions">
            <button type="button" className="pw-btn-primary pw-pomo-main" onClick={startPause}>
              {running ? <Pause size={16} /> : <Play size={16} />}
              {running ? '暂停' : '开始'}
            </button>
            <button type="button" className="pw-btn-ghost" onClick={() => void reset()}>
              重置
            </button>
            <button type="button" className="pw-btn-ghost" onClick={() => void toggleFloat()}>
              浮窗
            </button>
          </div>
          <div className="pw-pomo-settings">
            <label>
              <span>专注</span>
              <input
                type="number"
                min={1}
                max={180}
                value={workInput}
                onChange={(event) => setWorkInput(Number(event.target.value))}
              />
              <em>分钟</em>
            </label>
            <label>
              <span>休息</span>
              <input
                type="number"
                min={1}
                max={60}
                value={breakInput}
                onChange={(event) => setBreakInput(Number(event.target.value))}
              />
              <em>分钟</em>
            </label>
            <button type="button" className="pw-btn-ghost" onClick={() => void savePomodoro()}>
              保存
            </button>
          </div>
        </section>

        <section className="pw-card pw-todos">
          <div className="pw-card-head">
            <div>
              <h2><Check size={16} /> 待办</h2>
              <p>只记要做的事，没有截止分，也不催。</p>
            </div>
            <span className="pw-count">{openTodos} 件未做</span>
          </div>
          <div className="pw-tool-input">
            <input
              value={todoText}
              placeholder="例如：给 Unit 3 做卡"
              onChange={(event) => setTodoText(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') void addTodo();
              }}
            />
            <button type="button" className="pw-btn-solid" onClick={() => void addTodo()}>
              <Plus size={14} /> 加
            </button>
          </div>
          {tools && tools.todos.length > 0 ? (
            <ul className="pw-todo-list">
              {tools.todos.map((todo) => (
                <li key={todo.id} className={todo.done ? 'is-done' : ''}>
                  <button
                    type="button"
                    className="pw-todo-check"
                    aria-label={todo.done ? '标记未做' : '标记做完'}
                    onClick={() => void toggleTodo(todo)}
                  >
                    {todo.done ? <Check size={12} weight="bold" /> : null}
                  </button>
                  <span>{todo.text}</span>
                  <button
                    type="button"
                    className="pw-row-x"
                    aria-label="删除待办"
                    onClick={() => void removeTodo(todo)}
                  >
                    <Trash size={14} />
                  </button>
                </li>
              ))}
            </ul>
          ) : (
            <p className="pw-empty">还没有待办。想到什么就记一条，做完打个勾。</p>
          )}
        </section>

        <section className="pw-card pw-notes">
          <div className="pw-card-head">
            <div>
              <h2><NotePencil size={16} /> 便签</h2>
              <p>随手写几句，失焦就存。</p>
            </div>
            <button type="button" className="pw-btn-ghost" onClick={() => void addNote()}>
              <Plus size={14} /> 新便签
            </button>
          </div>
          {tools && tools.notes.length > 0 ? (
            <div className="pw-note-list">
              {tools.notes.map((note) => (
                <div key={note.id} className="pw-note">
                  <textarea
                    defaultValue={note.text}
                    placeholder="写点什么…"
                    onBlur={(event) => void saveNote(note, event.target.value)}
                  />
                  <button
                    type="button"
                    className="pw-row-x"
                    aria-label="删除便签"
                    onClick={() => void removeNote(note.id)}
                  >
                    <Trash size={14} />
                  </button>
                </div>
              ))}
            </div>
          ) : (
            <p className="pw-empty">还没有便签。点「新便签」写一行提醒自己的话。</p>
          )}
        </section>

        <section className="pw-card pw-reminders">
          <div className="pw-card-head">
            <div>
              <h2><Bell size={16} /> 提醒</h2>
              <p>工作台开着时，到点会在底部提示一次。</p>
            </div>
            <span className="pw-count">{openReminders} 条未完成</span>
          </div>
          <div className="pw-reminder-form">
            <input
              value={reminderText}
              placeholder="提醒我…"
              onChange={(event) => setReminderText(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') void addReminder();
              }}
            />
            <input
              type="datetime-local"
              value={dueInput}
              onChange={(event) => setDueInput(event.target.value)}
            />
            <button type="button" className="pw-btn-solid" onClick={() => void addReminder()}>
              加提醒
            </button>
          </div>
          {tools && tools.reminders.length > 0 ? (
            <ul className="pw-reminder-list">
              {tools.reminders.map((reminder) => {
                const due = new Date(reminder.dueAt).getTime();
                const over = !reminder.done && due <= now;
                return (
                  <li key={reminder.id} className={reminder.done ? 'is-done' : over ? 'is-over' : ''}>
                    <button
                      type="button"
                      className="pw-todo-check"
                      aria-label={reminder.done ? '标记未完成' : '标记完成'}
                      onClick={() => void toggleReminder(reminder)}
                    >
                      {reminder.done ? <Check size={12} weight="bold" /> : null}
                    </button>
                    <span className="pw-reminder-text">
                      <b>{reminder.text}</b>
                      <small>
                        {new Date(reminder.dueAt).toLocaleString('zh-CN', {
                          month: 'numeric',
                          day: 'numeric',
                          hour: '2-digit',
                          minute: '2-digit',
                        })}
                        {reminder.done ? ' · 已完成' : over ? ` · ${dueLabel(reminder.dueAt, now)}` : ` · ${dueLabel(reminder.dueAt, now)}`}
                      </small>
                    </span>
                    <button
                      type="button"
                      className="pw-row-x"
                      aria-label="删除提醒"
                      onClick={() => void removeReminder(reminder.id)}
                    >
                      <Trash size={14} />
                    </button>
                  </li>
                );
              })}
            </ul>
          ) : (
            <p className="pw-empty">还没有提醒。到点只在工作台里提示，不弹系统通知。</p>
          )}
        </section>
      </div>
    </div>
  );
}
