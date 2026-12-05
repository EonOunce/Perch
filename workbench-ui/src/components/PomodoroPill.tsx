import { useEffect, useRef, useState } from 'react';
import { Pause, Play, Timer } from '@phosphor-icons/react';
import { PomodoroClock, invoke, listen } from '../lib/perch';

interface PomodoroPillProps {
  onOpen: () => void;
}

function clockText(seconds: number): string {
  const pad = (value: number) => String(Math.max(0, Math.floor(value))).padStart(2, '0');
  return `${pad(seconds / 60)}:${pad(seconds % 60)}`;
}

export default function PomodoroPill({ onOpen }: PomodoroPillProps) {
  const [clock, setClock] = useState<PomodoroClock | null>(null);
  const clockRef = useRef<PomodoroClock | null>(null);

  useEffect(() => {
    let alive = true;
    const tick = () => {
      invoke<PomodoroClock>('pomodoro_state')
        .then((next) => {
          if (!alive) return;
          clockRef.current = next;
          setClock(next);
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
  }, []);

  async function startPause() {
    const running = clockRef.current?.running ?? false;
    try {
      const next = await invoke<PomodoroClock>(running ? 'pomodoro_pause' : 'pomodoro_start');
      clockRef.current = next;
      setClock(next);
    } catch {
      /* 顶栏这一下失败不弹错，工具箱里再按会有明确提示。 */
    }
  }

  const phase = clock?.phase ?? 'work';
  const remaining = clock?.remainingSeconds ?? 25 * 60;
  const running = clock?.running ?? false;

  return (
    <div className={`pw-pomo-pill is-${phase}${running ? ' is-running' : ''}`}>
      <button type="button" className="pw-pomo-pill-time" onClick={onOpen} title="打开工具箱">
        <Timer size={14} />
        <span>{phase === 'work' ? '专注' : '休息'}</span>
        <strong>{clockText(remaining)}</strong>
      </button>
      <button
        type="button"
        className="pw-pomo-pill-run"
        title={running ? '暂停番茄钟' : '开始番茄钟'}
        aria-label={running ? '暂停番茄钟' : '开始番茄钟'}
        onClick={() => void startPause()}
      >
        {running ? <Pause size={13} weight="fill" /> : <Play size={13} weight="fill" />}
      </button>
    </div>
  );
}
