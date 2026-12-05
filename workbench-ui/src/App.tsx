import { useCallback, useEffect, useRef, useState } from 'react';
import {
  ArrowClockwise,
  ArrowSquareOut,
  CalendarBlank,
  Clock,
  Gear,
  House,
  Wrench,
} from '@phosphor-icons/react';
import Calendar from './pages/Calendar';
import Overview from './pages/Overview';
import Settings from './pages/Settings';
import Time from './pages/Time';
import {
  AppRow,
  LiveView,
  PlanBoard,
  Prefs,
  StudyView,
  errorText,
  invoke,
  listen,
} from './lib/perch';

type Page = 'overview' | 'time' | 'calendar' | 'toolbox' | 'settings';
type ThemeChoice = 'auto' | 'light' | 'dark';

const THEME_KEY = 'perch.theme';
const THEMES: { key: ThemeChoice; label: string }[] = [
  { key: 'auto', label: '跟随' },
  { key: 'light', label: '浅色' },
  { key: 'dark', label: '深色' },
];

const NAV: { key: Page; label: string; icon: typeof House }[] = [
  { key: 'overview', label: '概览', icon: House },
  { key: 'time', label: '时间', icon: Clock },
  { key: 'calendar', label: '日历', icon: CalendarBlank },
  { key: 'toolbox', label: '工具箱', icon: Wrench },
  { key: 'settings', label: '设置', icon: Gear },
];

const TITLES: Record<Page, string> = {
  overview: '概览',
  time: '时间',
  calendar: '日历',
  toolbox: '工具箱',
  settings: '设置',
};

function loadThemeChoice(): ThemeChoice {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === 'auto' || saved === 'light' || saved === 'dark') return saved;
  } catch {
    /* 缓存读不到就跟随系统。 */
  }
  return 'auto';
}

function resolveTheme(choice: ThemeChoice): 'light' | 'dark' {
  if (choice !== 'auto') return choice;
  return matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function applyTheme(choice: ThemeChoice) {
  document.documentElement.dataset.theme = resolveTheme(choice);
  try {
    localStorage.setItem(THEME_KEY, choice);
  } catch {
    /* 只影响下次开机的第一帧。 */
  }
}

export default function App() {
  const [page, setPage] = useState<Page>('overview');
  const [study, setStudy] = useState<StudyView | null>(null);
  const [live, setLive] = useState<LiveView | null>(null);
  const [apps, setApps] = useState<AppRow[]>([]);
  const [plan, setPlan] = useState<PlanBoard | null>(null);
  const [prefs, setPrefs] = useState<Prefs>({});
  const [loading, setLoading] = useState(true);
  const [theme, setTheme] = useState<ThemeChoice>(loadThemeChoice);
  const [toast, setToast] = useState<{ message: string; actionLabel?: string; action?: () => void } | null>(null);
  const toastTimer = useRef<number | undefined>(undefined);
  const refreshTimer = useRef<number | undefined>(undefined);
  const themeTouched = useRef(false);

  const notify = useCallback(
    (message: string, action?: { label: string; run: () => void }) => {
      setToast({ message, actionLabel: action?.label, action: action?.run });
      window.clearTimeout(toastTimer.current);
      toastTimer.current = window.setTimeout(() => setToast(null), 3600);
    },
    [],
  );

  const refresh = useCallback(async (quiet = false) => {
    if (!quiet) setLoading(true);
    try {
      const [studyView, liveView, appRows, planBoard, userPrefs] = await Promise.all([
        invoke<StudyView>('study_state'),
        invoke<LiveView | null>('study_live').catch(() => null),
        invoke<AppRow[]>('study_apps').catch(() => []),
        invoke<PlanBoard>('plan_board', { week: null }).catch(() => null),
        invoke<Prefs>('prefs_get').catch(() => ({} as Prefs)),
      ]);
      setStudy(studyView);
      setLive(liveView);
      setApps(appRows);
      setPlan(planBoard);
      setPrefs(userPrefs);
      if (!themeTouched.current && userPrefs.theme) {
        setTheme(userPrefs.theme);
        applyTheme(userPrefs.theme);
      }
    } catch (err) {
      notify(errorText(err));
    } finally {
      if (!quiet) setLoading(false);
    }
  }, [notify]);

  useEffect(() => {
    applyTheme(theme);
  }, [theme]);

  useEffect(() => {
    const media = matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => {
      if (theme === 'auto') applyTheme('auto');
    };
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, [theme]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    const cleanups: (() => void)[] = [];
    const schedule = () => {
      window.clearTimeout(refreshTimer.current);
      refreshTimer.current = window.setTimeout(() => void refresh(true), 260);
    };
    let disposed = false;
    for (const name of ['perch:study', 'perch:study-live', 'perch:apps', 'perch:plan']) {
      void listen(name, schedule).then((unlisten) => {
        if (disposed) unlisten();
        else cleanups.push(unlisten);
      });
    }
    const timer = window.setInterval(() => {
      invoke<LiveView | null>('study_live')
        .then(setLive)
        .catch(() => {});
    }, 15000);
    return () => {
      disposed = true;
      cleanups.forEach((fn) => fn());
      window.clearTimeout(refreshTimer.current);
      window.clearInterval(timer);
    };
  }, [refresh]);

  useEffect(
    () => () => {
      window.clearTimeout(toastTimer.current);
    },
    [],
  );

  function chooseTheme(choice: ThemeChoice) {
    themeTouched.current = true;
    setTheme(choice);
    applyTheme(choice);
    invoke('prefs_set', { theme: choice }).catch((err) => notify(errorText(err)));
  }

  function quickRecord() {
    invoke('quick_toggle').catch((err) => notify(errorText(err)));
  }

  return (
    <div className="pw-app">
      <aside className="pw-side">
        <div className="pw-brand">
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M3.4 18.4c4.9 0 7.9-2.2 9.7-5.7" />
            <path d="M8.2 20.1c3.7 0 6.8-1.9 8.8-5.3" />
            <circle cx="16.8" cy="7.2" r="2.2" />
            <path d="M18.7 7.4c1.6.1 2.7 1 3.5 2.4-1.4.4-2.7.1-3.8-.7" />
          </svg>
          <div>
            <strong>栖迟</strong>
            <small>学习与计划</small>
          </div>
        </div>

        <nav className="pw-nav" aria-label="工作台页面">
          {NAV.map((item) => {
            const Icon = item.icon;
            return (
              <button
                key={item.key}
                type="button"
                className={page === item.key ? 'is-on' : ''}
                onClick={() => setPage(item.key)}
              >
                <Icon size={18} weight={page === item.key ? 'fill' : 'regular'} />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="pw-side-foot">
          <p>卡片还在桌面右下角。</p>
          <span>卡片只负责一眼看见；整理都在这里做。</span>
          <button type="button" onClick={quickRecord}>
            快速记一笔 <ArrowSquareOut size={14} />
          </button>
        </div>
      </aside>

      <div className="pw-main">
        <header className="pw-top">
          <div>
            <p className="pw-eyebrow">栖迟 · 工作台</p>
            <h1>{TITLES[page]}</h1>
          </div>
          <div className="pw-top-actions">
            <div className="pw-theme" role="group" aria-label="外观">
              {THEMES.map((item) => (
                <button
                  key={item.key}
                  type="button"
                  className={theme === item.key ? 'is-on' : ''}
                  onClick={() => chooseTheme(item.key)}
                >
                  {item.label}
                </button>
              ))}
            </div>
            <button
              type="button"
              className="pw-icon-btn"
              title="刷新"
              aria-label="刷新"
              onClick={() => void refresh()}
            >
              <ArrowClockwise size={17} />
            </button>
          </div>
        </header>

        <main className="pw-page">
          {page === 'overview' ? (
            <Overview
              study={study}
              live={live}
              apps={apps}
              plan={plan}
              loading={loading}
              onQuickRecord={quickRecord}
            />
          ) : null}
          {page === 'time' ? (
            <Time
              study={study}
              apps={apps}
              notify={notify}
              onChanged={() => void refresh(true)}
            />
          ) : null}
          {page === 'calendar' ? <Calendar notify={notify} /> : null}
          {page === 'settings' ? (
            <Settings study={study} prefs={prefs} onSaved={() => void refresh(true)} notify={notify} />
          ) : null}
          {page === 'toolbox' ? (
            <section className="pw-placeholder">
              <Wrench size={30} />
              <h2>工具箱正在接线</h2>
              <p>番茄钟、待办与提醒会在下一步接上；时间、日历和设置已经可以用。</p>
              <button type="button" className="pw-btn" onClick={() => setPage('overview')}>
                回到概览
              </button>
            </section>
          ) : null}
        </main>
      </div>

      {toast ? (
        <div className="pw-toast">
          <span>{toast.message}</span>
          {toast.action ? (
            <button
              type="button"
              onClick={() => {
                window.clearTimeout(toastTimer.current);
                setToast(null);
                toast.action?.();
              }}
            >
              {toast.actionLabel}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
