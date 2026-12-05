import { CSSProperties } from 'react';
import { ArrowSquareOut } from '@phosphor-icons/react';
import {
  AppRow,
  LiveView,
  PlanBoard,
  PS,
  SessionItem,
  StudyView,
  dayLabel,
  shortDate,
  weekday,
} from '../lib/perch';

interface Props {
  study: StudyView | null;
  live: LiveView | null;
  apps: AppRow[];
  plan: PlanBoard | null;
  loading: boolean;
  onQuickRecord: () => void;
}

function ringStyle(percent: number, enabled: boolean): CSSProperties {
  return { '--p': enabled ? percent : 0, '--ring-on': enabled ? 1 : 0 } as CSSProperties;
}

function sessionName(session: SessionItem, names: Map<string, string>): string {
  return names.get(session.appKey) || session.appLabel || session.appKey;
}

function hours(minutes: number): string {
  if (minutes <= 0) return '—';
  return `${Math.round(minutes / 6) / 10}h`;
}

export default function Overview({ study, live, apps, plan, loading, onQuickRecord }: Props) {
  const names = new Map(apps.map((app) => [app.appKey, app.name]));
  const goal = study?.goalMinutes ?? 0;
  const total = study?.totalMinutes ?? 0;
  const percent = Math.max(0, Math.min(100, study?.percent ?? 0));
  const hasGoal = goal > 0;

  const weekPlanned = plan ? plan.days.reduce((sum, day) => sum + day.plannedMinutes, 0) : 0;
  const weekActual = plan ? plan.days.reduce((sum, day) => sum + day.actualMinutes, 0) : 0;
  const maxDay = plan
    ? Math.max(60, ...plan.days.map((day) => Math.max(day.plannedMinutes, day.actualMinutes)))
    : 60;

  return (
    <div className="pw-stack">
      <section className="pw-hero">
        <div className="pw-hero-main">
          <div className="pw-ring" style={ringStyle(percent, hasGoal)}>
            <div className="pw-ring-inner">
              <strong>{hasGoal ? `${percent}%` : '—'}</strong>
              <span>{hasGoal ? '今日目标' : '未设目标'}</span>
            </div>
          </div>
          <div className="pw-hero-text">
            <p className="pw-eyebrow">今天 · {study ? dayLabel(study.today) : '正在读日期'}</p>
            <h1>{total > 0 ? `已学 ${PS.minutes(total)}` : '今天还没有学习记录'}</h1>
            <p className="pw-hero-note">
              {hasGoal
                ? total >= goal
                  ? `目标 ${PS.minutes(goal)}，今天已经达成`
                  : `目标 ${PS.minutes(goal)}，还差 ${PS.minutes(goal - total)}`
                : '没有设目标，只记录总量。'}
            </p>
            {live ? (
              <div className="pw-live">
                <i className="pw-live-dot" />
                <span>
                  正在计时 · {names.get(live.appKey) || live.appLabel} ·{' '}
                  {live.pending ? '待归类' : PS.label(live.category)} · {live.minutes} 分
                </span>
              </div>
            ) : (
              <button type="button" className="pw-text-btn" onClick={onQuickRecord}>
                快速记一笔 <ArrowSquareOut size={14} />
              </button>
            )}
          </div>
        </div>
        <div className="pw-hero-stats">
          <div>
            <span>今天</span>
            <strong>{PS.minutes(total)}</strong>
          </div>
          <div>
            <span>本周计划</span>
            <strong>{weekPlanned ? PS.minutes(weekPlanned) : '还没有'}</strong>
          </div>
          <div>
            <span>本周已学</span>
            <strong>{weekActual ? PS.minutes(weekActual) : '还没有'}</strong>
          </div>
        </div>
      </section>

      <div className="pw-overview-grid">
        <div className="pw-col">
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

          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>今天都学了什么</h2>
                <p>按类别分开，不评价好坏。</p>
              </div>
              <span className="pw-count">{study?.categories.length ?? 0} 类</span>
            </header>
            {study && study.categories.length > 0 ? (
              <div className="pw-cats">
                {study.categories.map((item) => {
                  const share = total > 0 ? Math.round((item.minutes / total) * 100) : 0;
                  return (
                    <div className="pw-cat" key={item.category}>
                      <div className="pw-cat-label">
                        <i style={{ background: PS.color(item.category) }} />
                        <span>{PS.label(item.category)}</span>
                        <strong>{PS.minutes(item.minutes)}</strong>
                        <small>{share}%</small>
                      </div>
                      <div className="pw-cat-bar">
                        <i
                          style={{ width: `${share}%`, background: PS.color(item.category) }}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : (
              <p className="pw-empty">学一会儿，这里会按类别分开。</p>
            )}
            {study?.storageError ? <p className="pw-warn">学习数据是只读的：{study.storageError}</p> : null}
          </section>
        </div>

        <div className="pw-col">
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>本周</h2>
                <p>计划与实际的对照。</p>
              </div>
              <span className="pw-count">{plan ? `${plan.days.length} 天` : '—'}</span>
            </header>
            {plan ? (
              <div className="pw-week">
                {plan.days.map((day) => {
                  const isToday = day.date === plan.today;
                  return (
                    <div className={`pw-week-row${isToday ? ' is-today' : ''}`} key={day.date}>
                      <span className="pw-week-day">
                        {weekday(day.date)}
                        <small>{shortDate(day.date)}</small>
                      </span>
                      <div className="pw-week-track">
                        <i
                          className="pw-week-plan"
                          style={{ width: `${Math.min(100, (day.plannedMinutes / maxDay) * 100)}%` }}
                        />
                        <i
                          className="pw-week-actual"
                          style={{ width: `${Math.min(100, (day.actualMinutes / maxDay) * 100)}%` }}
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
            ) : (
              <p className="pw-empty">正在读取本周计划…</p>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}
