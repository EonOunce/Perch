/* 外观（DESIGN §2.12）：跟随系统 / 浅色 / 深色。
   这段在 <head> 里同步跑：先用上次的选择把 data-theme 定下来，第一帧就不会先白一下。
   设置文件仍是唯一来源，invoke 回来后对齐一次；localStorage 只是开机时的一次猜测，
   丢了也只影响第一帧，不会把设置改掉。 */

const THEME_CHOICES = ['auto', 'light', 'dark'];
const THEME_KEY = 'perch.theme';
const themeSystem = () => (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');

const themeResolve = (choice) => (choice === 'auto' ? themeSystem() : choice);

function themePaint(choice) {
  document.documentElement.dataset.theme = themeResolve(choice);
  try {
    localStorage.setItem(THEME_KEY, choice);
  } catch {
    /* 缓存写不进去只是下次开机多一次猜测，不值得打扰。 */
  }
  for (const button of document.querySelectorAll('[data-theme-choice]')) {
    const on = button.dataset.themeChoice === choice;
    button.classList.toggle('is-on', on);
    button.setAttribute('aria-pressed', String(on));
  }
}

let themeChoice = 'auto';
try {
  const saved = localStorage.getItem(THEME_KEY);
  if (THEME_CHOICES.includes(saved)) themeChoice = saved;
} catch {
  /* 没有缓存就按跟随系统开第一帧。 */
}
themePaint(themeChoice);

// 第一遍跑在 <head> 里，那时按钮还没解析出来；DOM 就绪后补一次选中态。
document.addEventListener('DOMContentLoaded', () => themePaint(themeChoice));

// 跟随系统时，Windows 切了昼夜就马上跟着变。
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
  if (themeChoice === 'auto') themePaint('auto');
});

// 主窗口里改了外观，已经开着的快速记录小窗跟着换。
window.addEventListener('storage', (event) => {
  if (event.key !== THEME_KEY || !THEME_CHOICES.includes(event.newValue)) return;
  themeChoice = event.newValue;
  themePaint(themeChoice);
});

if (window.__TAURI__) {
  window.__TAURI__.core
    .invoke('prefs_get')
    .then((prefs) => {
      const saved = prefs && prefs.theme;
      if (THEME_CHOICES.includes(saved) && saved !== themeChoice) {
        themeChoice = saved;
        themePaint(saved);
      }
    })
    // 设置读不出来就留在缓存/系统那一档，不拦着界面出来。
    .catch(() => {});
}

document.addEventListener('click', (event) => {
  const button = event.target.closest('[data-theme-choice]');
  if (!button) return;
  const choice = button.dataset.themeChoice;
  if (!THEME_CHOICES.includes(choice)) return;
  themeChoice = choice;
  themePaint(choice);
  window.__TAURI__.core
    .invoke('prefs_set', { theme: choice })
    .catch((err) => (typeof toast === 'function' ? toast(String(err)) : null));
});
