import { useMemo, useState } from 'react';
import { MagnifyingGlass } from '@phosphor-icons/react';
import {
  AppRow,
  PS,
  SessionItem,
  StudyView,
  errorText,
  invoke,
} from '../lib/perch';

interface TimeProps {
  study: StudyView | null;
  apps: AppRow[];
  onChanged: () => void;
  notify: (message: string, action?: { label: string; run: () => void }) => void;
}

function cleanPublisher(text?: string | null) {
  const value = String(text || '').trim();
  return value && value.toLowerCase() !== 'unknown' ? value : '';
}

export default function Time({ study, apps, onChanged, notify }: TimeProps) {
  const [query, setQuery] = useState('');
  const [selection, setSelection] = useState<Set<string>>(new Set());
  const [batchCategory, setBatchCategory] = useState('');
  const [busy, setBusy] = useState(false);

  const hiddenKeys = useMemo(
    () => new Set(apps.filter((app) => app.hidden).map((app) => app.appKey)),
    [apps],
  );
  const sessions = useMemo(
    () =>
      [...(study?.sessions ?? [])]
        .filter((item) => !hiddenKeys.has(item.appKey))
        .sort((a, b) => a.startedAt.localeCompare(b.startedAt)),
    [study, hiddenKeys],
  );
  const longest = Math.max(1, ...sessions.map((item) => item.minutes));

  const shownApps = useMemo(() => apps.filter((app) => !app.hidden), [apps]);

  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return shownApps.filter((app) => {
      if (!needle) return true;
      return [app.name, app.publisher, app.appKey].some((text) =>
        String(text || '').toLowerCase().includes(needle),
      );
    });
  }, [shownApps, query]);

  const allVisibleSelected = visible.length > 0 && visible.every((app) => selection.has(app.appKey));

  function toggleOne(appKey: string) {
    setSelection((old) => {
      const next = new Set(old);
      if (next.has(appKey)) next.delete(appKey);
      else next.add(appKey);
      return next;
    });
  }

  function toggleAll() {
    setSelection((old) => {
      const next = new Set(old);
      if (allVisibleSelected) visible.forEach((app) => next.delete(app.appKey));
      else visible.forEach((app) => next.add(app.appKey));
      return next;
    });
  }

  async function assign(appsToAssign: AppRow[], category: string) {
    if (!appsToAssign.length || !category || busy) return;
    setBusy(true);
    try {
      await invoke('study_apps_assign', {
        items: appsToAssign.map((app) => ({ appKey: app.appKey, label: app.name })),
        category,
      });
      setSelection(new Set());
      setBatchCategory('');
      notify(`已把 ${appsToAssign.length} 个应用归到「${PS.label(category)}」`);
      onChanged();
    } catch (err) {
      notify(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="pw-time">
      <div className="pw-time-grid">
        <section className="pw-card pw-timeline">
          <div className="pw-card-head">
            <div>
              <h2>今天的会话</h2>
              <p>按开始时间排；只记录应用与时长，不记窗口标题和网页内容。</p>
            </div>
            <span className="pw-count">{sessions.length ? `${sessions.length} 段` : '还没有'}</span>
          </div>
          {sessions.length === 0 ? (
            <p className="pw-empty">
              今天还没有计时记录。打开学习用的应用，栖迟会自己开始记；界面上不打扰你。
            </p>
          ) : (
            <ol className="pw-session-list is-tall">
              {sessions.map((session) => (
                <SessionRow key={session.id} session={session} longest={longest} />
              ))}
            </ol>
          )}
        </section>

        <section className="pw-card pw-ledger">
          <div className="pw-card-head">
            <div>
              <h2>应用台账</h2>
              <p>最近 7 天用过的应用，第一次见到会自己补图标与名字。</p>
            </div>
            <span className="pw-count">{shownApps.length} 个</span>
          </div>

          <div className="pw-ledger-tools">
            <label className="pw-search">
              <MagnifyingGlass size={15} />
              <input
                type="search"
                value={query}
                placeholder="搜应用名、发行者或进程名"
                onChange={(event) => setQuery(event.target.value)}
              />
            </label>
          </div>

          {selection.size > 0 ? (
            <div className="pw-batch">
              <span>已选 {selection.size} 个</span>
              <select value={batchCategory} onChange={(event) => setBatchCategory(event.target.value)}>
                <option value="">归类为…</option>
                {PS.cats.map((cat) => (
                  <option key={cat.key} value={cat.key}>
                    {cat.label}
                  </option>
                ))}
                <option value="ignore">不计入</option>
              </select>
              <button
                type="button"
                className="pw-btn-solid"
                disabled={!batchCategory || busy}
                onClick={() =>
                  void assign(
                    apps.filter((app) => selection.has(app.appKey)),
                    batchCategory,
                  )
                }
              >
                应用
              </button>
            </div>
          ) : null}

          <div className="pw-ledger-table">
            <div className="pw-ledger-row is-head">
              <input
                type="checkbox"
                checked={allVisibleSelected}
                aria-label="全选当前列表"
                onChange={toggleAll}
              />
              <span>应用</span>
              <span>最近 7 天</span>
              <span>今天</span>
              <span>类别</span>
            </div>
            {visible.length === 0 ? (
              <p className="pw-empty">{query ? '没有匹配的应用。' : '最近 7 天还没有记录到应用。'}</p>
            ) : (
              visible.map((app) => {
                const cat = app.category ? PS.cat(app.category) : undefined;
                return (
                  <div
                    key={app.appKey}
                    className={`pw-ledger-row${selection.has(app.appKey) ? ' is-selected' : ''}`}
                  >
                    <input
                      type="checkbox"
                      checked={selection.has(app.appKey)}
                      aria-label={`选择 ${app.name}`}
                      onChange={() => toggleOne(app.appKey)}
                    />
                    <div className="pw-app-cell">
                      {app.icon ? (
                        <img className="pw-app-icon" src={app.icon} alt="" />
                      ) : (
                        <span className="pw-app-icon is-letter">{app.name.slice(0, 1).toUpperCase()}</span>
                      )}
                      <span className="pw-app-name">
                        <b>{app.name}</b>
                        <small>{cleanPublisher(app.publisher) || app.appKey}</small>
                      </span>
                    </div>
                    <span className="pw-num">{PS.minutes(app.windowMinutes)}</span>
                    <span className="pw-num">{PS.minutes(app.todayMinutes)}</span>
                    <select
                      className={`pw-cat-select${cat ? '' : ' is-unknown'}`}
                      value={app.category ?? ''}
                      disabled={busy}
                      onChange={(event) => void assign([app], event.target.value)}
                    >
                      <option value="" disabled>
                        待归类
                      </option>
                      {PS.cats.map((option) => (
                        <option key={option.key} value={option.key}>
                          {option.label}
                        </option>
                      ))}
                      <option value="ignore">不计入</option>
                    </select>
                  </div>
                );
              })
            )}
          </div>
        </section>
      </div>
    </div>
  );
}

function SessionRow({ session, longest }: { session: SessionItem; longest: number }) {
  const cat = PS.cat(session.category);
  const excluded = session.status === 'excluded';
  const width = `${Math.max(4, (session.minutes / longest) * 100)}%`;
  return (
    <li className={`pw-session${excluded ? ' is-excluded' : ''}`}>
      <span className="pw-session-time">
        {PS.time(session.startedAt)}
        <i>–</i>
        {PS.time(session.endedAt)}
      </span>
      <span className="pw-session-track">
        <i style={{ width, background: cat?.color ?? 'var(--ink-soft)' }} />
      </span>
      <span className="pw-session-app">
        <b>{session.appLabel || session.appKey}</b>
        <small>
          {cat?.label ?? PS.label(session.category)}
          {session.endReason ? ` · ${PS.endLabel(session.endReason)}` : ''}
        </small>
      </span>
      <span className="pw-session-min">{excluded ? '不计入' : PS.minutes(session.minutes)}</span>
    </li>
  );
}
