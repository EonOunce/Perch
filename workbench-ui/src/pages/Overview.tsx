import { CSSProperties, useEffect, useMemo, useRef, useState } from 'react';
import { ArrowSquareOut, CaretLeft, CaretRight } from '@phosphor-icons/react';
import {
  AppRow,
  LiveView,
  OverviewView,
  PlanBoard,
  SessionItem,
  StudyView,
  dayLabel,
  errorText,
  invoke,
  shortDate,
  weekday,
} from '../lib/perch';
import { PS } from '../lib/perch';

type Mode = 'day' | 'week' | 'month' | 'year';

const MODES: { key: Mode; label: string }[] = [
  { key: 'day', label: '每日概览' },
  { key: 'week', label: '每周概览' },
  { key: 'month', label: '每月概览' },
  { key: 'year', label: '每年概览' },
];

const APP_COLORS = [
  'rgb(var(--ptw-accent))',
  'rgb(var(--ptw-info))',
  'rgb(var(--ptw-accent-2))',
  'rgb(var(--ptw-danger))',
  'rgb(var(--ptw-accent-ink))',
  'rgb(var(--ptw-text-2))',
  'rgb(var(--ptw-muted-2))',
  'rgb(var(--ptw-muted))',
];

interface Props {
  study: StudyView | null;
  live: LiveView | null;
  apps: AppRow[];
  plan: PlanBoard | null;
  loading: boolean;
  onQuickRecord: () => void;
}

function pad(value: number): string {
  return String(value).padStart(2, '0');
}

function fmtDate(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function parseDate(text: string): Date {
  const [year, month, day] = text.split('-').map(Number);
  return new Date(year, month - 1, day);
}

function addDays(date: Date, days: number): Date {
  const next = new Date(date);
  next.setDate(next.getDate() + days);
  return next;
}

function mondayOf(date: Date): Date {
  const day = date.getDay();
  const offset = day === 0 ? -6 : 1 - day;
  return addDays(date, offset);
}

function todayKey(): string {
  const now = new Date();
  now.setHours(now.getHours() - 4);
  return fmtDate(now);
}

function rangeOf(mode: Mode, anchor: string): [string, string] {
  const date = parseDate(anchor);
  if (mode === 'day') return [anchor, anchor];
  if (mode === 'week') {
    const monday = mondayOf(date);
    return [fmtDate(monday), fmtDate(addDays(monday, 6))];
  }
  if (mode === 'month') {
    const first = new Date(date.getFullYear(), date.getMonth(), 1);
    const last = new Date(date.getFullYear(), date.getMonth() + 1, 0);
    return [fmtDate(first), fmtDate(last)];
  }
  return [`${date.getFullYear()}-01-01`, `${date.getFullYear()}-12-31`];
}

function rangeLabel(mode: Mode, anchor: string): string {
  const date = parseDate(anchor);
  if (mode === 'day') return dayLabel(anchor);
  if (mode === 'week') {
    const monday = mondayOf(date);
    return `${shortDate(fmtDate(monday))} – ${shortDate(fmtDate(addDays(monday, 6)))}`;
  }
  if (mode === 'month') return `${date.getFullYear()} 年 ${date.getMonth() + 1} 月`;
  return `${date.getFullYear()} 年`;
}

function shiftAnchor(mode: Mode, anchor: string, step: number): string {
  const date = parseDate(anchor);
  if (mode === 'day') return fmtDate(addDays(date, step));
  if (mode === 'week') return fmtDate(addDays(date, step * 7));
  if (mode === 'month') {
    const target = new Date(date.getFullYear(), date.getMonth() + step, 1);
    const lastDay = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate();
    target.setDate(Math.min(date.getDate(), lastDay));
    return fmtDate(target);
  }
  const target = new Date(date.getFullYear() + step, date.getMonth(), 1);
  const lastDay = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate();
  target.setDate(Math.min(date.getDate(), lastDay));
  return fmtDate(target);
}

function hours(minutes: number): string {
  if (minutes <= 0) return '0m';
  return `${Math.round(minutes / 6) / 10}h`;
}

function sessionName(session: SessionItem, names: Map<string, string>): string {
  return names.get(session.appKey) || session.appLabel || session.appKey;
}

function appName(appKey: string, apps: Map<string, AppRow>): string {
  if (appKey === 'manual') return '手动记录';
  return apps.get(appKey)?.name || appKey;
}

interface Slice {
  key: string;
  value: number;
  color: string;
}

function ringSlices(slices: Slice[], radius: number) {
  const total = slices.reduce((sum, item) => sum + item.value, 0);
  if (total <= 0) return [];
  const circumference = 2 * Math.PI * radius;
  let acc = 0;
  return slices
    .filter((item) => item.value > 0)
    .map((item) => {
      const length = (item.value / total) * circumference;
      const dash = Math.max(length - 1.5, 0.5);
      const offset = -acc;
      acc += length;
      return {
        key: item.key,
        color: item.color,
        dasharray: `${dash} ${circumference - dash}`,
        dashoffset: offset,
      };
    });
}

interface TrendRow {
  key: string;
  label: string;
  sub: string;
  minutes: number;
  today: boolean;
}

function trendRows(mode: Mode, view: OverviewView): TrendRow[] {
  if (mode === 'year') {
    const months = new Map<string, number>();
    for (const day of view.summary.days) {
      const key = day.localDate.slice(0, 7);
      months.set(key, (months.get(key) ?? 0) + day.activityMinutes);
    }
    return Array.from(months.entries()).map(([key, minutes]) => ({
      key,
      label: `${Number(key.slice(5, 7))} 月`,
      sub: '',
      minutes,
      today: key === view.today.slice(0, 7),
    }));
  }
  return view.summary.days.map((day) => ({
    key: day.localDate,
    label: mode === 'week' ? `周${weekday(day.localDate)}` : shortDate(day.localDate),
    sub: mode === 'week' ? shortDate(day.localDate) : `周${weekday(day.localDate)}`,
    minutes: day.activityMinutes,
    today: day.localDate === view.today,
  }));
}

export default function Overview({ study, live, apps, plan, loading, onQuickRecord }: Props) {
  const [mode, setMode] = useState<Mode>('day');
  const [anchor, setAnchor] = useState<string>(() => todayKey());
  const [view, setView] = useState<OverviewView | null>(null);
  const [reading, setReading] = useState(true);
  const [error, setError] = useState('');
  const touched = useRef(false);

  const range = useMemo(() => rangeOf(mode, anchor), [mode, anchor]);
  const names = useMemo(() => new Map(apps.map((app) => [app.appKey, app.name])), [apps]);
  const appMap = useMemo(() => new Map(apps.map((app) => [app.appKey, app])), [apps]);

  useEffect(() => {
    let alive = true;
    setReading(true);
    invoke<OverviewView>('study_overview', { from: range[0], to: range[1] })
      .then((next) => {
        if (!alive) return;
        setView(next);
        setError('');
        if (!touched.current && next.today !== anchor) setAnchor(next.today);
      })
      .catch((err) => {
        if (alive) setError(errorText(err));
      })
      .finally(() => {
        if (alive) setReading(false);
      });
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [range[0], range[1], study]);

  const summary = view?.summary;
  // 标题「应用使用时长」用全部计时的并集；目标进度单独用英语类别的并集。
  const total = summary?.activityMinutes ?? 0;
  const goalTotal = summary?.totalMinutes ?? 0;
  const goal = view?.goalMinutes ?? 0;
  const hourMinutes = summary?.hours ?? Array.from({ length: 24 }, () => 0);
  const hourMax = Math.max(1, ...hourMinutes);
  const categorySum = summary ? summary.categories.reduce((sum, item) => sum + item.minutes, 0) : 0;
  const appSum = summary ? summary.apps.reduce((sum, item) => sum + item.minutes, 0) : 0;
  const shareBase = Math.max(appSum, total, 1);
  const dayCount = summary?.days.length ?? 0;
  const average = dayCount > 0 ? Math.round(total / dayCount) : 0;
  const hasActivity = Math.max(total, appSum) > 0;

  const categorySlices: Slice[] = summary
    ? summary.categories.map((item) => ({
        key: item.category,
        value: item.minutes,
        color: PS.color(item.category),
      }))
    : [];

  const appSlices: Slice[] = summary
    ? summary.apps.map((item, index) => ({
        key: item.appKey,
        value: item.minutes,
        color: APP_COLORS[index % APP_COLORS.length],
      }))
    : [];

  const categoryArcs = ringSlices(categorySlices, 79);
  const appArcs = ringSlices(appSlices, 96);
  const innerRadius = 61;
  const innerCircumference = 2 * Math.PI * innerRadius;
  const innerSegment = innerCircumference / 24;

  const rows = view && mode !== 'day' ? trendRows(mode, view) : [];
  const trendMax = Math.max(60, ...rows.map((row) => row.minutes));
  const planMax = plan
    ? Math.max(60, ...plan.days.map((day) => Math.max(day.plannedMinutes, day.actualMinutes)))
    : 60;

  const goalLine =
    mode === 'day'
      ? goal > 0
        ? goalTotal >= goal
          ? `英语目标 ${PS.minutes(goal)}，这段已经达成`
          : `英语目标 ${PS.minutes(goal)}，还差 ${PS.minutes(goal - goalTotal)}`
        : '没有设英语目标，只记录总量。'
      : `日均 ${PS.minutes(average)} · 共 ${dayCount} 天`;

  return (
    <div className="pw-stack">
      <section className="pw-ov-bar">
        <div className="pw-ov-tabs" role="tablist" aria-label="概览范围">
          {MODES.map((item) => (
            <button
              key={item.key}
              type="button"
              role="tab"
              aria-selected={mode === item.key}
              className={mode === item.key ? 'is-on' : ''}
              onClick={() => setMode(item.key)}
            >
              {item.label}
            </button>
          ))}
        </div>
        <div className="pw-ov-nav">
          <button
            type="button"
            aria-label="上一段"
            onClick={() => {
              touched.current = true;
              setAnchor((value) => shiftAnchor(mode, value, -1));
            }}
          >
            <CaretLeft size={15} />
          </button>
          <strong>{rangeLabel(mode, anchor)}</strong>
          <button
            type="button"
            aria-label="下一段"
            onClick={() => {
              touched.current = true;
              setAnchor((value) => shiftAnchor(mode, value, 1));
            }}
          >
            <CaretRight size={15} />
          </button>
          <button
            type="button"
            className="pw-ov-today"
            onClick={() => {
              touched.current = false;
              setAnchor(view?.today ?? todayKey());
            }}
          >
            今天
          </button>
        </div>
      </section>

      {error ? <p className="pw-warn">概览读取失败：{error}</p> : null}

      <div className="pw-overview-grid">
        <div className="pw-col">
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>应用使用时长</h2>
                <p>{rangeLabel(mode, anchor)} · {goalLine}</p>
              </div>
              {mode === 'day' && live ? (
                <div className="pw-live">
                  <i className="pw-live-dot" />
                  <span>
                    正在计时 · {names.get(live.appKey) || live.appLabel} ·{' '}
                    {live.pending ? '待归类' : PS.label(live.category)} · {live.minutes} 分
                  </span>
                </div>
              ) : null}
            </header>

            <div className="pw-usage-total">
              <strong>{hasActivity ? PS.minutes(total) : '还没有记录'}</strong>
              <span>{mode === 'day' ? '今天 · 全部计时' : `${dayCount} 天`}</span>
            </div>

            <div className="pw-hour">
              <div className="pw-hour-scale">
                <span>0</span>
                <span>{PS.minutes(hourMax)}</span>
              </div>
              <div className="pw-hour-bars">
                {hourMinutes.map((minutes, hour) => (
                  <div
                    className="pw-hour-col"
                    key={hour}
                    title={`${hour}:00 – ${hour + 1}:00 · ${PS.minutes(minutes)}`}
                  >
                    <i style={{ height: `${minutes > 0 ? Math.max(5, (minutes / hourMax) * 100) : 2}%` }} />
                  </div>
                ))}
              </div>
              <div className="pw-hour-labels" aria-hidden="true">
                {hourMinutes.map((_, hour) => (
                  <span key={hour}>{hour}</span>
                ))}
              </div>
            </div>

            {view?.storageError ? (
              <p className="pw-warn">学习数据是只读的：{view.storageError}</p>
            ) : null}
          </section>

          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>应用详情</h2>
                <p>按使用时长排序，占比按这段的应用时间算。</p>
              </div>
              <span className="pw-count">{summary?.apps.length ?? 0} 个</span>
            </header>
            {summary && summary.apps.length > 0 ? (
              <ul className="pw-apps">
                {summary.apps.map((item, index) => {
                  const app = appMap.get(item.appKey);
                  const name = appName(item.appKey, appMap);
                  const percent = shareBase > 0 ? (item.minutes / shareBase) * 100 : 0;
                  const color = APP_COLORS[index % APP_COLORS.length];
                  return (
                    <li key={item.appKey}>
                      <span className="pw-app-icon" style={{ color }}>
                        <span>{name.slice(0, 1).toUpperCase()}</span>
                        {app?.icon ? (
                          <img
                            src={app.icon}
                            alt=""
                            loading="lazy"
                            onError={(event) => {
                              event.currentTarget.style.display = 'none';
                            }}
                          />
                        ) : null}
                      </span>
                      <div className="pw-app-body">
                        <div className="pw-app-line">
                          <strong>{name}</strong>
                          <small>{percent.toFixed(1)}%</small>
                        </div>
                        <div className="pw-app-track">
                          <i style={{ width: `${Math.max(percent, 1)}%`, background: color }} />
                        </div>
                      </div>
                      <span className="pw-app-time">{PS.minutes(item.minutes)}</span>
                    </li>
                  );
                })}
              </ul>
            ) : (
              <p className="pw-empty">{reading ? '正在读取…' : '这段还没有应用记录。'}</p>
            )}
          </section>

          {mode === 'day' ? (
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>今天的学习段</h2>
                  <p>按结束时刻看原因，重叠的会分开记。</p>
                </div>
                <span className="pw-count">{study?.sessions.length ?? 0} 段</span>
              </header>
              {study && study.sessions.length > 0 ? (
                <ul className="pw-sessions">
                  {study.sessions.map((session) => (
                    <li key={session.id}>
                      <time>{PS.time(session.startedAt)}</time>
                      <div className="pw-session-name">
                        <strong>{sessionName(session, names)}</strong>
                        <span
                          className="pw-cat-chip"
                          style={{ '--chip': PS.color(session.category) } as CSSProperties}
                        >
                          {PS.label(session.category)}
                        </span>
                      </div>
                      <div className="pw-session-end">
                        <span>{PS.endLabel(session.endReason) || '已记录'}</span>
                        <strong>{session.minutes} 分</strong>
                      </div>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="pw-empty">
                  {loading ? '正在读取…' : '还没有完成的学习段。开始学习后，这里会自己长出来。'}
                </p>
              )}
            </section>
          ) : null}
        </div>

        <div className="pw-col">
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>活动标签</h2>
                <p>内环按小时，中环是分类占比，外环分应用。</p>
              </div>
              <span className="pw-count">{PS.minutes(total)}</span>
            </header>
            <div className="pw-rings">
              <div className="pw-rings-figure">
                <svg viewBox="0 0 240 240" role="img" aria-label="时间、分类与应用的三环分布">
                  <g transform="rotate(-90 120 120)">
                    <circle cx="120" cy="120" r={innerRadius} fill="none" stroke="rgb(var(--ptw-border) / 0.5)" strokeWidth="10" />
                    {hourMinutes.map((minutes, hour) =>
                      minutes > 0 ? (
                        <circle
                          key={hour}
                          cx="120"
                          cy="120"
                          r={innerRadius}
                          fill="none"
                          stroke="rgb(var(--ptw-accent))"
                          strokeWidth="10"
                          strokeDasharray={`${Math.max(innerSegment - 2.4, 0.6)} ${innerCircumference - Math.max(innerSegment - 2.4, 0.6)}`}
                          strokeDashoffset={-hour * innerSegment}
                          opacity={0.3 + 0.7 * (minutes / hourMax)}
                        />
                      ) : null,
                    )}
                    <circle cx="120" cy="120" r="79" fill="none" stroke="rgb(var(--ptw-border) / 0.5)" strokeWidth="9" />
                    {categoryArcs.map((arc) => (
                      <circle
                        key={arc.key}
                        cx="120"
                        cy="120"
                        r="79"
                        fill="none"
                        stroke={arc.color}
                        strokeWidth="9"
                        strokeDasharray={arc.dasharray}
                        strokeDashoffset={arc.dashoffset}
                      />
                    ))}
                    <circle cx="120" cy="120" r="96" fill="none" stroke="rgb(var(--ptw-border) / 0.5)" strokeWidth="8" />
                    {appArcs.map((arc) => (
                      <circle
                        key={arc.key}
                        cx="120"
                        cy="120"
                        r="96"
                        fill="none"
                        stroke={arc.color}
                        strokeWidth="8"
                        strokeDasharray={arc.dasharray}
                        strokeDashoffset={arc.dashoffset}
                      />
                    ))}
                  </g>
                </svg>
                <div className="pw-rings-center">
                  <strong>{hasActivity ? hours(total) : '—'}</strong>
                  <span>{mode === 'day' ? '今天' : '这段'}</span>
                </div>
              </div>
              <ul className="pw-rings-key">
                <li>
                  <i className="is-inner" />
                  <span>内环 · 小时</span>
                  <small>{hourMinutes.filter((item) => item > 0).length} 个时段</small>
                </li>
                <li>
                  <i className="is-middle" />
                  <span>中环 · 分类</span>
                  <small>{categorySlices.length} 类</small>
                </li>
                <li>
                  <i className="is-outer" />
                  <span>外环 · 应用</span>
                  <small>{appSlices.length} 个</small>
                </li>
              </ul>
            </div>
            {categorySlices.length > 0 ? (
              <div className="pw-cats">
                {categorySlices.map((item) => {
                  const share = categorySum > 0 ? Math.round((item.value / categorySum) * 100) : 0;
                  return (
                    <div className="pw-cat" key={item.key}>
                      <div className="pw-cat-label">
                        <i style={{ background: item.color }} />
                        <span>{PS.label(item.key)}</span>
                        <strong>{PS.minutes(item.value)}</strong>
                        <small>{share}%</small>
                      </div>
                      <div className="pw-cat-bar">
                        <i style={{ width: `${share}%`, background: item.color }} />
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : (
              <p className="pw-empty">学一会儿，这里会按类别分开。</p>
            )}
          </section>

          {mode !== 'day' && view ? (
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>{mode === 'year' ? '每月时长' : '每日时长'}</h2>
                  <p>按全部计时并集算，同一天里的重叠只算一次。</p>
                </div>
                <span className="pw-count">{mode === 'year' ? `${rows.length} 个月` : `${rows.length} 天`}</span>
              </header>
              <div className="pw-days">
                {rows.map((row) => (
                  <div className={`pw-day-row${row.today ? ' is-today' : ''}`} key={row.key}>
                    <span className="pw-day-label">
                      {row.label}
                      {row.sub ? <small>{row.sub}</small> : null}
                    </span>
                    <div className="pw-day-track">
                      <i style={{ width: `${Math.min(100, (row.minutes / trendMax) * 100)}%` }} />
                    </div>
                    <span className="pw-day-num">{hours(row.minutes)}</span>
                  </div>
                ))}
              </div>
            </section>
          ) : null}

          {plan && (mode === 'day' || mode === 'week') ? (
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>本周计划</h2>
                  <p>计划与实际的对照。</p>
                </div>
                <span className="pw-count">{plan.days.length} 天</span>
              </header>
              <div className="pw-week">
                {plan.days.map((day) => {
                  const isToday = day.date === plan.today;
                  return (
                    <div className={`pw-week-row${isToday ? ' is-today' : ''}`} key={day.date}>
                      <span className="pw-week-day">
                        周{weekday(day.date)}
                        <small>{shortDate(day.date)}</small>
                      </span>
                      <div className="pw-week-track">
                        <i
                          className="pw-week-plan"
                          style={{ width: `${Math.min(100, (day.plannedMinutes / planMax) * 100)}%` }}
                        />
                        <i
                          className="pw-week-actual"
                          style={{ width: `${Math.min(100, (day.actualMinutes / planMax) * 100)}%` }}
                        />
                      </div>
                      <span className="pw-week-num">
                        {hours(day.actualMinutes)}
                        <small> / {hours(day.plannedMinutes)}</small>
                      </span>
                    </div>
                  );
                })}
                <div className="pw-legend">
                  <span>
                    <i className="is-plan" /> 计划
                  </span>
                  <span>
                    <i className="is-actual" /> 实际
                  </span>
                </div>
              </div>
            </section>
          ) : null}
        </div>
      </div>

      {mode === 'day' && !live ? (
        <button type="button" className="pw-text-btn" onClick={onQuickRecord}>
          快速记一笔 <ArrowSquareOut size={14} />
        </button>
      ) : null}
    </div>
  );
}
