(() => {
  const invoke = window.__TAURI__.core.invoke;
  const listen = window.__TAURI__.event.listen;
  const phaseEl = document.getElementById('phase');
  const timeEl = document.getElementById('time');
  const hintEl = document.getElementById('hint');
  const toggleEl = document.getElementById('toggle');

  let state = null;
  let previous = null;
  let flashTimer = 0;

  const pad = (value) => String(Math.max(0, Math.floor(value))).padStart(2, '0');

  function render(next) {
    if (!next) return;
    state = next;
    const total = Math.max(0, next.remainingSeconds);
    timeEl.textContent = `${pad(total / 60)}:${pad(total % 60)}`;
    phaseEl.textContent = next.phase === 'work' ? '专注' : '休息';
    hintEl.textContent = next.running ? '正在走' : next.phase === 'work' ? '停在这里' : '停下来也没关系';
    toggleEl.textContent = next.running ? '暂停' : '开始';
    document.body.classList.toggle('is-break', next.phase === 'break');
  }

  function flashDone() {
    document.body.classList.add('is-done');
    window.clearTimeout(flashTimer);
    flashTimer = window.setTimeout(() => document.body.classList.remove('is-done'), 2600);
  }

  async function refresh() {
    try {
      const next = await invoke('pomodoro_state');
      if (previous && previous.running && !next.running && previous.phase !== next.phase) {
        flashDone();
      }
      previous = next;
      render(next);
    } catch (err) {
      hintEl.textContent = '读不到计时';
    }
  }

  toggleEl.addEventListener('click', async () => {
    try {
      render(await invoke(state && state.running ? 'pomodoro_pause' : 'pomodoro_start'));
      previous = state;
    } catch (err) {
      hintEl.textContent = '没走动，再点一次';
    }
  });

  document.getElementById('reset').addEventListener('click', async () => {
    try {
      render(await invoke('pomodoro_reset'));
      previous = state;
    } catch (err) {
      hintEl.textContent = '重置失败';
    }
  });

  document.getElementById('close').addEventListener('click', () => {
    invoke('float_close').catch(() => {});
  });

  listen('perch:pomodoro', () => void refresh()).catch(() => {});
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) void refresh();
  });

  void refresh();
  window.setInterval(() => void refresh(), 1000);
})();
