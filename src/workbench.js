/* 工作台（DESIGN §16）：概览、应用台账、计划册、设置。
   口径在 perch-core；这里只负责 DOM、拖拽手感与把选择送回命令。 */

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const PS = window.PerchStudy;

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text != null) node.textContent = text;
  return node;
};

const ui = {
  tab: 'overview',
  study: null,
  apps: [],
  appNames: new Map(),
  appSelection: new Set(),
  appQuery: '',
  week: null,
  plan: null,
  selectedBlock: null,
  inspectorFor: null,
  goal: 180,
  audio: true,
  holdKey: 0,
  holdMs: 600,
  capturing: false,
  drag: null,
  suppressClickUntil: 0,
  focusSelectedBlock: false,
  refreshTimer: 0,
};

function toast(message, actionLabel, action) {
  const box = $('wbToast');
  box.replaceChildren(el('span', null, String(message)));
  if (actionLabel && action) {
    const button = el('button', 'wb-toast-action', actionLabel);
    button.addEventListener('click', () => {
      box.hidden = true;
      action();
    });
    box.append(button);
    clearTimeout(toast.timer);
    toast.timer = setTimeout(() => (box.hidden = true), 6000);
  } else {
    clearTimeout(toast.timer);
    toast.timer = setTimeout(() => (box.hidden = true), 2600);
  }
  box.hidden = false;
}

function fail(err) {
  toast(String(err && err.message ? err.message : err));
}

function debounce(fn, ms) {
  let timer = 0;
  return (...args) => {
    clearTimeout(timer);
    timer = setTimeout(() => fn(...args), ms);
  };
}

const dateOf = (text) => {
  const [y, m, d] = String(text).split('-').map(Number);
  return new Date(y, m - 1, d);
};
const WD = ['周一', '周二', '周三', '周四', '周五', '周六', '周日'];
const dayLabel = (text) => {
  const date = dateOf(text);
  return `${date.getMonth() + 1}月${date.getDate()}日 ${WD[(date.getDay() + 6) % 7]}`;
};
const weekLabel = (monday) => {
  const start = dateOf(monday);
  const end = new Date(start);
  end.setDate(start.getDate() + 6);
  return `${start.getMonth() + 1}月${start.getDate()}日 – ${end.getMonth() + 1}月${end.getDate()}日`;
};
const clockOf = (dateText) => {
  const text = String(dateText || '');
  return text.length >= 16 ? text.slice(11, 16) : '';
};
const appName = (key, fallback) => ui.appNames.get(key) || fallback || key;

/* ── 页签 ─────────────────────────────────────────────────────────────── */

function showTab(tab) {
  ui.tab = tab;
  for (const button of document.querySelectorAll('.wb-tab')) {
    button.classList.toggle('is-on', button.dataset.tab === tab);
  }
  for (const page of document.querySelectorAll('.wb-page')) {
    page.classList.toggle('is-on', page.dataset.page === tab);
  }
  if (tab === 'overview') refreshStudy();
  if (tab === 'apps') refreshApps();
  if (tab === 'plan') refreshPlan();
  if (tab === 'settings') refreshSettings();
}

/* ── 概览 ─────────────────────────────────────────────────────────────── */

async function refreshStudy() {
  try {
    ui.study = await invoke('study_state');
    renderStudy();
  } catch (err) {
    fail(err);
  }
}

function renderStudy() {
  const view = ui.study;
  if (!view) return;
  $('wbTodayDate').textContent = dayLabel(view.today);
  const goal = view.goalMinutes;
  const total = view.totalMinutes;
  const percent = Math.max(0, Math.min(100, view.percent || 0));
  $('wbRing').style.setProperty('--p', String(goal > 0 ? percent : 0));
  $('wbPercent').textContent = goal > 0 ? `${percent}%` : '—';
  $('wbTotal').textContent = total > 0 ? `已学 ${PS.minutes(total)}` : '今天还没有学习记录';
  $('wbGoalNote').textContent = goal > 0
    ? (total >= goal ? `目标 ${PS.minutes(goal)}，今天已达成` : `目标 ${PS.minutes(goal)}，还差 ${PS.minutes(goal - total)}`)
    : '没有设目标，只记录总量';

  const cats = $('wbCats');
  cats.replaceChildren();
  for (const item of view.categories || []) {
    const chip = el('span', 'wb-chip');
    const dot = el('i');
    dot.style.background = PS.color(item.category);
    chip.append(dot, document.createTextNode(`${PS.label(item.category)} ${item.minutes}`));
    cats.append(chip);
  }
  if (!view.categories || !view.categories.length) {
    cats.append(el('span', 'wb-muted', '学一会儿，这里会按类别分开。'));
  }

  const list = $('wbSessions');
  list.replaceChildren();
  for (const session of view.sessions || []) {
    const row = el('li');
    row.append(el('span', 'wb-time', `${clockOf(session.startedAt)}`));
    const middle = el('span', 'wb-app');
    const name = el('b', null, appName(session.appKey, session.appLabel));
    name.style.fontWeight = '500';
    middle.append(name);
    middle.append(el('span', 'wb-muted', ` · ${PS.label(session.category)}`));
    row.append(middle);
    const right = el('span', 'wb-sessions-right');
    const end = PS.endLabel(session.endReason);
    right.append(el('span', 'wb-end', end ? `${end} · ` : ''));
    right.append(el('span', 'wb-min', `${session.minutes} 分`));
    row.append(right);
    list.append(row);
  }
  if (!view.sessions || !view.sessions.length) {
    list.append(el('li', 'wb-session-empty wb-muted', '还没有已完成的学习段。正在进行的会显示在左边。'));
  }
  if (view.storageError) {
    $('wbStorage').textContent = `学习数据是只读的：${view.storageError}`;
  }
}

async function refreshLive() {
  try {
    const live = await invoke('study_live');
    const node = $('wbLive');
    if (!live) {
      node.hidden = true;
      return;
    }
    node.hidden = false;
    node.textContent = live.pending
      ? `正在计时：${appName(live.appKey, live.appLabel)} · 待归类 · ${live.minutes} 分`
      : `正在计时：${appName(live.appKey, live.appLabel)} · ${PS.label(live.category)} · ${live.minutes} 分`;
  } catch {
    /* 主对象行读不到不影响概览。 */
  }
}

/* ── 应用台账 ─────────────────────────────────────────────────────────── */

async function refreshApps() {
  try {
    ui.apps = await invoke('study_apps');
    ui.appNames = new Map(ui.apps.map((app) => [app.appKey, app.name]));
    for (const key of [...ui.appSelection]) {
      if (!ui.apps.some((app) => app.appKey === key)) ui.appSelection.delete(key);
    }
    renderApps();
    if (ui.study) {
      renderStudy();
      refreshLive();
    }
  } catch (err) {
    fail(err);
  }
}

function visibleApps() {
  const query = ui.appQuery.trim().toLowerCase();
  if (!query) return ui.apps;
  return ui.apps.filter((app) =>
    `${app.name} ${app.publisher || ''} ${app.appKey}`.toLowerCase().includes(query));
}

function renderApps() {
  const rows = $('wbAppRows');
  rows.replaceChildren();
  const apps = visibleApps();
  $('wbAppsEmpty').hidden = ui.apps.length > 0;
  $('wbAppCount').textContent = apps.length
    ? `${apps.length} 个应用`
    : ui.apps.length ? '没有匹配的应用' : '';

  for (const app of apps) {
    const row = el('div', 'wb-row');
    row.dataset.key = app.appKey;
    row.classList.toggle('is-selected', ui.appSelection.has(app.appKey));

    const check = document.createElement('input');
    check.type = 'checkbox';
    check.checked = ui.appSelection.has(app.appKey);
    check.setAttribute('aria-label', `选择 ${app.name}`);
    check.addEventListener('change', () => {
      if (check.checked) ui.appSelection.add(app.appKey);
      else ui.appSelection.delete(app.appKey);
      row.classList.toggle('is-selected', check.checked);
    });
    row.append(check);

    const cell = el('div', 'wb-app-cell');
    if (app.icon) {
      const image = el('img', 'wb-icon');
      image.src = app.icon;
      image.alt = '';
      image.addEventListener('error', () => image.replaceWith(letterIcon(app.name)));
      cell.append(image);
    } else {
      cell.append(letterIcon(app.name));
    }
    const nameBox = el('div', 'wb-app-name');
    nameBox.append(el('b', null, app.name));
    nameBox.append(el('small', null, app.publisher || app.appKey));
    cell.append(nameBox);
    row.append(cell);

    const category = el('span', `wb-tag${app.unknown ? ' is-pending' : ''}`,
      app.unknown ? '待归类' : app.category === 'ignore' ? '不计入' : PS.label(app.category));
    row.append(category);
    row.append(el('span', 'wb-num', `${app.todayMinutes} 分`));
    row.append(el('span', 'wb-num', `${app.windowMinutes} 分`));

    row.addEventListener('click', (event) => {
      if (event.target === check) return;
      check.checked = !check.checked;
      check.dispatchEvent(new Event('change'));
    });
    rows.append(row);
  }
}

function letterIcon(name) {
  const fallback = el('span', 'wb-icon-fallback', String(name || '?').trim().slice(0, 1).toUpperCase());
  return fallback;
}

async function applyCategory() {
  const category = $('wbBatchCat').value;
  const keys = [...ui.appSelection];
  if (!category) {
    toast('先选一个类别');
    return;
  }
  if (!keys.length) {
    toast('先选几个应用');
    return;
  }
  const items = keys.map((key) => {
    const app = ui.apps.find((item) => item.appKey === key);
    return { appKey: key, label: app ? app.name : key };
  });
  try {
    await invoke('study_apps_assign', { items, category });
    ui.appSelection.clear();
    $('wbAppAll').checked = false;
    await refreshApps();
    toast(`已归类 ${items.length} 个应用`);
  } catch (err) {
    fail(err);
  }
}

/* ── 计划册 ───────────────────────────────────────────────────────────── */

async function refreshPlan() {
  try {
    ui.plan = await invoke('plan_board', { week: ui.week });
    ui.week = ui.plan.monday;
    renderPlan();
  } catch (err) {
    fail(err);
  }
}

function planHourPx() {
  return parseFloat(getComputedStyle(document.querySelector('.wb-plan')).getPropertyValue('--hour')) || 56;
}

function minuteFromFour(date = new Date()) {
  const minutes = date.getHours() * 60 + date.getMinutes() - 4 * 60;
  return (minutes + 1440) % 1440;
}

function renderPlan() {
  const board = ui.plan;
  if (!board) return;
  const days = $('wbDays');
  const hours = $('wbHours');
  const head = $('wbPlanHead');
  const nowLine = $('wbNowLine');
  const hour = planHourPx();

  head.replaceChildren(el('div', 'wb-gutter'));
  for (const [index, day] of board.days.entries()) {
    const box = el('div', 'wb-day-head');
    box.classList.toggle('is-today', day.date === board.today);
    box.append(el('b', null, WD[index]));
    box.append(el('span', null, `${Number(day.date.slice(5, 7))}/${Number(day.date.slice(8, 10))}`));
    head.append(box);
  }

  hours.replaceChildren();
  const spacer = el('div');
  spacer.style.height = `${24 * hour}px`;
  hours.append(spacer);
  for (let index = 0; index < 24; index += 1) {
    const label = el('span', null, `${String((4 + index) % 24).padStart(2, '0')}:00`);
    label.style.top = `${index * hour}px`;
    hours.append(label);
  }

  const scroll = days.scrollTop;
  days.replaceChildren();
  for (const day of board.days) {
    const col = el('div', 'wb-day-col');
    col.dataset.date = day.date;
    for (const block of day.blocks) {
      col.append(blockNode(block, day));
    }
    col.addEventListener('pointerdown', onEmptyPointerDown);
    days.append(col);
  }
  days.scrollTop = scroll;

  days.append(nowLine);
  updateNowLine();

  $('wbWeekLabel').textContent = weekLabel(board.monday);
  $('wbPlanEmpty').hidden = board.days.some((day) => day.blocks.length > 0);
  renderInspector();
  if (ui.focusSelectedBlock) {
    ui.focusSelectedBlock = false;
    document.querySelector('.wb-block.is-selected')?.focus();
  }
}

function updateNowLine() {
  const board = ui.plan;
  const line = $('wbNowLine');
  if (!board) return;
  const index = board.days.findIndex((day) => day.date === board.today);
  if (index < 0) {
    line.hidden = true;
    return;
  }
  line.hidden = false;
  line.style.top = `${minuteFromFour() * planHourPx() / 60}px`;
}

function blockNode(block, day) {
  const node = el('div', 'wb-block');
  node.dataset.id = block.id;
  node.tabIndex = 0;
  node.style.setProperty('--lane', block.lane);
  node.style.setProperty('--lanes', block.laneCount);
  node.style.setProperty('--start', block.startMinute);
  node.style.setProperty('--len', block.endMinute - block.startMinute);
  node.style.setProperty('--cat-color', PS.color(block.category));
  const actual = block.plannedMinutes > 0
    ? Math.min(100, (block.actualMinutes / block.plannedMinutes) * 100)
    : 0;
  node.style.setProperty('--actual', `${actual}%`);
  node.classList.toggle('is-selected', ui.selectedBlock === block.id);
  node.setAttribute('role', 'button');
  node.setAttribute('aria-label',
    `${block.title || PS.label(block.category)}，${PS.clock(block.startMinute)} 到 ${PS.clock(block.endMinute)}`);

  node.append(el('span', 'wb-block-title', block.title || (block.category ? PS.label(block.category) : '学习')));
  if (block.endMinute - block.startMinute >= 60) {
    node.append(el('span', 'wb-block-meta',
      `${PS.clock(block.startMinute)}–${PS.clock(block.endMinute)} · ${block.plannedMinutes} 分`));
  }
  if (block.actualMinutes > 0) {
    const badge = el('span', 'wb-block-actual-text', `实 ${block.actualMinutes}`);
    badge.style.cssText = 'position:absolute;right:6px;bottom:3px;font-size:10px;color:var(--ink-soft);';
    node.append(badge);
  }
  const fill = el('div', 'wb-actual');
  node.append(fill);

  for (const side of ['top', 'bottom']) {
    const handle = el('div', `wb-resize is-${side}`);
    handle.addEventListener('pointerdown', (event) => startDrag(event, block, day.date, side === 'top' ? 'resize-top' : 'resize-bottom'));
    node.append(handle);
  }

  node.addEventListener('pointerdown', (event) => {
    if (event.target.closest('.wb-resize')) return;
    startDrag(event, block, day.date, 'move');
  });
  node.addEventListener('keydown', (event) => onBlockKey(event, block));
  return node;
}

function onBlockKey(event, block) {
  if (event.key === 'Escape') {
    ui.selectedBlock = null;
    renderPlan();
    return;
  }
  if (event.key === 'Delete' || event.key === 'Backspace') {
    event.preventDefault();
    deleteBlock(block.id);
    return;
  }
  const dayIndex = ui.plan.days.findIndex((day) => day.date === block.localDate);
  let date = block.localDate;
  let start = block.startMinute;
  let end = block.endMinute;
  if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
    event.preventDefault();
    const next = dayIndex + (event.key === 'ArrowLeft' ? -1 : 1);
    if (next < 0 || next >= ui.plan.days.length) return;
    date = ui.plan.days[next].date;
  } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
    event.preventDefault();
    const step = event.key === 'ArrowUp' ? -15 : 15;
    if (event.shiftKey) {
      end = Math.max(start + 15, Math.min(1440, end + step));
    } else {
      const length = end - start;
      start = Math.max(0, Math.min(1440 - length, start + step));
      end = start + length;
    }
  } else {
    return;
  }
  ui.focusSelectedBlock = true;
  commitBlock({ id: block.id, localDate: date, startMinute: start, endMinute: end });
}

/* ── 拖拽 ─────────────────────────────────────────────────────────────── */

function startDrag(event, block, date, mode) {
  if (event.button !== 0) return;
  event.preventDefault();
  const node = event.currentTarget.closest('.wb-block');
  const daysRect = $('wbDays').getBoundingClientRect();
  ui.drag = {
    id: block.id,
    mode,
    pointerId: event.pointerId,
    startX: event.clientX,
    startY: event.clientY,
    startContentY: event.clientY - daysRect.top + $('wbDays').scrollTop,
    lastX: event.clientX,
    lastY: event.clientY,
    origDate: date,
    origStart: block.startMinute,
    origEnd: block.endMinute,
    node,
    daysRect,
    moved: false,
    ghost: null,
    targetDate: date,
    targetStart: block.startMinute,
    targetEnd: block.endMinute,
    raf: 0,
  };
  node.setPointerCapture(event.pointerId);
  node.addEventListener('pointermove', onDragMove);
  node.addEventListener('pointerup', onDragEnd);
  node.addEventListener('pointercancel', cancelDrag);
  window.addEventListener('blur', cancelDrag);
  document.addEventListener('visibilitychange', onVisibility);
  document.addEventListener('keydown', onDragKey);
}

function onVisibility() {
  if (document.hidden) cancelDrag();
}

function onDragKey(event) {
  if (event.key === 'Escape' && ui.drag) {
    event.preventDefault();
    cancelDrag();
  }
}

function detachDrag(drag) {
  const node = drag.node;
  if (node) {
    try { node.releasePointerCapture(drag.pointerId); } catch { /* 已经松开 */ }
    node.removeEventListener('pointermove', onDragMove);
    node.removeEventListener('pointerup', onDragEnd);
    node.removeEventListener('pointercancel', cancelDrag);
  }
  window.removeEventListener('blur', cancelDrag);
  document.removeEventListener('visibilitychange', onVisibility);
  document.removeEventListener('keydown', onDragKey);
  if (drag.raf) cancelAnimationFrame(drag.raf);
}

function cancelDrag() {
  const drag = ui.drag;
  if (!drag) return;
  detachDrag(drag);
  drag.ghost?.remove();
  drag.node?.classList.remove('is-dragging');
  ui.drag = null;
}

function onDragMove(event) {
  const drag = ui.drag;
  if (!drag) return;
  drag.lastX = event.clientX;
  drag.lastY = event.clientY;
  if (!drag.moved) {
    if (Math.abs(event.clientX - drag.startX) < 6 && Math.abs(event.clientY - drag.startY) < 6) return;
    drag.moved = true;
    drag.node.classList.add('is-dragging');
  }
  updateDrag();
  autoScroll();
}

function autoScroll() {
  const drag = ui.drag;
  if (!drag || drag.raf) return;
  const days = $('wbDays');
  const edge = 38;
  const y = drag.lastY;
  const rect = days.getBoundingClientRect();
  if (y >= rect.top + edge && y <= rect.bottom - edge) return;
  const tick = () => {
    if (!ui.drag) return;
    const box = days.getBoundingClientRect();
    const py = ui.drag.lastY;
    let delta = 0;
    if (py < box.top + edge) delta = -Math.ceil((box.top + edge - py) / 4);
    else if (py > box.bottom - edge) delta = Math.ceil((py - (box.bottom - edge)) / 4);
    if (!delta) {
      ui.drag.raf = 0;
      return;
    }
    const before = days.scrollTop;
    days.scrollTop += Math.max(-12, Math.min(12, delta));
    updateDrag();
    if (days.scrollTop !== before) ui.drag.raf = requestAnimationFrame(tick);
    else ui.drag.raf = 0;
  };
  drag.raf = requestAnimationFrame(tick);
}

function updateDrag() {
  const drag = ui.drag;
  if (!drag) return;
  const hour = planHourPx();
  const days = $('wbDays');
  const daysRect = days.getBoundingClientRect();
  const colWidth = daysRect.width / 7;
  const column = Math.max(0, Math.min(6, Math.floor((drag.lastX - daysRect.left) / colWidth)));
  const targetDate = ui.plan.days[column].date;
  const colNode = days.children[column];
  if (!colNode) return;
  const contentY = drag.lastY - daysRect.top + days.scrollTop;
  const pointerMinute = (contentY / hour) * 60;
  const snapped = Math.round(pointerMinute / 15) * 15;
  const startPointerMinute = Math.round(
    ((drag.startContentY / hour) * 60) / 15,
  ) * 15;

  let start = drag.origStart;
  let end = drag.origEnd;
  if (drag.mode === 'move') {
    const delta = snapped - startPointerMinute;
    const length = drag.origEnd - drag.origStart;
    start = Math.max(0, Math.min(1440 - length, drag.origStart + delta));
    end = start + length;
  } else if (drag.mode === 'resize-top') {
    start = Math.max(0, Math.min(drag.origEnd - 15, snapped));
  } else {
    end = Math.min(1440, Math.max(drag.origStart + 15, snapped));
  }

  drag.targetDate = targetDate;
  drag.targetStart = start;
  drag.targetEnd = end;

  let ghost = drag.ghost;
  if (!ghost) {
    ghost = el('div', 'wb-ghost');
    drag.ghost = ghost;
  }
  if (ghost.parentElement !== colNode) colNode.append(ghost);
  ghost.style.top = `${start * hour / 60}px`;
  ghost.style.height = `${Math.max(8, (end - start) * hour / 60)}px`;
  ghost.style.left = '3px';
  ghost.style.right = '3px';
  ghost.textContent = `${PS.clock(start)}–${PS.clock(end)}`;
  ghost.style.cssText += ';display:flex;align-items:center;justify-content:center;font-size:11px;color:var(--sage-deep);';
}

async function onDragEnd(event) {
  const drag = ui.drag;
  if (!drag) return;
  detachDrag(drag);
  const moved = drag.moved;
  const payload = {
    id: drag.id,
    localDate: drag.targetDate,
    startMinute: drag.targetStart,
    endMinute: drag.targetEnd,
  };
  drag.ghost?.remove();
  drag.node?.classList.remove('is-dragging');
  ui.drag = null;
  if (!moved) {
    ui.selectedBlock = drag.id;
    renderPlan();
    focusInspectorTitle();
    return;
  }
  ui.suppressClickUntil = Date.now() + 320;
  ui.selectedBlock = drag.id;
  await commitBlock(payload);
}

async function commitBlock(payload) {
  try {
    await invoke('plan_block_update', { edit: payload });
    await refreshPlan();
  } catch (err) {
    fail(err);
  }
}

function onEmptyPointerDown(event) {
  if (event.button !== 0) return;
  if (event.target.closest('.wb-block')) return;
  const col = event.currentTarget;
  const startY = event.clientY;
  const startX = event.clientX;
  const up = (upEvent) => {
    col.removeEventListener('pointerup', up);
    col.removeEventListener('pointercancel', up);
    try { col.releasePointerCapture(event.pointerId); } catch { /* 已经松开 */ }
    if (Math.abs(upEvent.clientY - startY) > 5 || Math.abs(upEvent.clientX - startX) > 5) return;
    if (Date.now() < ui.suppressClickUntil) return;
    const rect = col.getBoundingClientRect();
    const hour = planHourPx();
    const minute = Math.floor((((upEvent.clientY - rect.top) / hour) * 60) / 15) * 15;
    const start = Math.max(0, Math.min(1410, minute));
    addBlock(col.dataset.date, start, Math.min(1440, start + 30));
  };
  col.setPointerCapture(event.pointerId);
  col.addEventListener('pointerup', up);
  col.addEventListener('pointercancel', up);
}

async function addBlock(date, startMinute, endMinute) {
  try {
    const id = await invoke('plan_block_add', {
      block: { localDate: date, startMinute, endMinute, category: null, title: '' },
    });
    ui.selectedBlock = id;
    await refreshPlan();
    focusInspectorTitle();
  } catch (err) {
    fail(err);
  }
}

async function deleteBlock(id) {
  const block = ui.plan?.days.flatMap((day) => day.blocks).find((item) => item.id === id);
  try {
    await invoke('plan_block_remove', { id });
    if (ui.selectedBlock === id) ui.selectedBlock = null;
    await refreshPlan();
    toast('已删除计划块', '撤销', async () => {
      try {
        await invoke('plan_block_restore', { id });
        await refreshPlan();
      } catch (err) {
        fail(err);
      }
    });
    if (!block) return;
  } catch (err) {
    fail(err);
  }
}

function focusInspectorTitle() {
  setTimeout(() => {
    if (ui.selectedBlock) $('wbBlockTitle').focus();
  }, 30);
}

/* ── 检查器 ───────────────────────────────────────────────────────────── */

function selectedBlockData() {
  return ui.plan?.days.flatMap((day) => day.blocks).find((block) => block.id === ui.selectedBlock) || null;
}

function renderInspector() {
  const block = selectedBlockData();
  const form = $('wbInspectorForm');
  const hint = $('wbInspectorHint');
  if (!block) {
    form.hidden = true;
    hint.hidden = false;
    hint.textContent = '点一个计划块来改标题、类别与时间。';
    ui.inspectorFor = null;
    return;
  }
  form.hidden = false;
  hint.hidden = true;
  const active = document.activeElement;
  const editing = active && form.contains(active);
  if (ui.inspectorFor !== block.id || !editing) {
    $('wbBlockTitle').value = block.title || '';
    $('wbBlockCat').value = block.category || '';
    $('wbBlockDate').value = block.localDate;
    $('wbBlockStart').value = PS.clock(block.startMinute);
    $('wbBlockEnd').value = PS.clock(block.endMinute);
    $('wbBlockNote').value = block.note || '';
    ui.inspectorFor = block.id;
  }
  $('wbBlockActual').textContent =
    `计划 ${block.plannedMinutes} 分钟 · 实际 ${block.actualMinutes} 分钟`;
}

const saveTitle = debounce((value) => {
  if (!ui.selectedBlock) return;
  invoke('plan_block_update', { edit: { id: ui.selectedBlock, title: value } })
    .then(refreshPlan)
    .catch(fail);
}, 450);

const saveNote = debounce((value) => {
  if (!ui.selectedBlock) return;
  invoke('plan_block_update', { edit: { id: ui.selectedBlock, note: value } })
    .then(refreshPlan)
    .catch(fail);
}, 600);

function minuteOfInput(value) {
  const [h, m] = String(value || '').split(':').map(Number);
  if (Number.isNaN(h) || Number.isNaN(m)) return null;
  return ((h * 60 + m - 240) + 1440) % 1440;
}

function timeInputOf(minute) {
  return PS.clock(minute);
}

/* ── 设置 ─────────────────────────────────────────────────────────────── */

async function refreshSettings() {
  try {
    const [view, prefs] = await Promise.all([invoke('study_state'), invoke('prefs_get')]);
    ui.study = view;
    ui.goal = view.goalMinutes;
    ui.audio = prefs.studyAudioPresence !== false;
    ui.holdKey = view.longpressVk || 0;
    ui.holdMs = view.longpressHoldMs || 600;
    $('wbGoal').value = ui.goal;
    $('wbAudio').checked = ui.audio;
    $('wbHoldMs').value = ui.holdMs;
    paintHoldKey();
    if (view.storageError) $('wbStorage').textContent = `学习数据是只读的：${view.storageError}`;
  } catch (err) {
    fail(err);
  }
}

const KEY_NAMES = {
  32: '空格', 13: 'Enter', 9: 'Tab', 8: 'Backspace', 45: 'Insert', 46: 'Delete',
  36: 'Home', 35: 'End', 33: 'PageUp', 34: 'PageDown', 37: '←', 38: '↑', 39: '→', 40: '↓',
  192: '`', 189: '-', 187: '=', 219: '[', 221: ']', 220: '\\', 186: ';', 222: "'",
  188: ',', 190: '.', 191: '/',
};

function keyName(vk) {
  if (!vk) return '点击后按键';
  if (vk >= 112 && vk <= 135) return `F${vk - 111}`;
  if (vk >= 65 && vk <= 90) return String.fromCharCode(vk);
  if (vk >= 48 && vk <= 57) return String.fromCharCode(vk);
  return KEY_NAMES[vk] || `VK ${vk}`;
}

function paintHoldKey() {
  $('wbHoldKey').textContent = ui.capturing ? '按下要用的键…' : keyName(ui.holdKey);
}

/* ── 启动 ─────────────────────────────────────────────────────────────── */

function bind() {
  for (const button of document.querySelectorAll('.wb-tab')) {
    button.addEventListener('click', () => showTab(button.dataset.tab));
  }

  $('wbBatchCat').innerHTML =
    `<option value="" selected>归类为…</option>${PS.options('', true)}`;
  $('wbBlockCat').innerHTML = `<option value="">不指定</option>${PS.options('', false)}`;

  $('wbAppSearch').addEventListener('input', (event) => {
    ui.appQuery = event.target.value;
    renderApps();
  });
  $('wbAppAll').addEventListener('change', (event) => {
    const apps = visibleApps();
    ui.appSelection.clear();
    if (event.target.checked) for (const app of apps) ui.appSelection.add(app.appKey);
    renderApps();
  });
  $('wbApplyCat').addEventListener('click', applyCategory);
  $('wbRefresh').addEventListener('click', () => {
    refreshStudy();
    refreshLive();
    if (ui.tab === 'apps') refreshApps();
    if (ui.tab === 'plan') refreshPlan();
    if (ui.tab === 'settings') refreshSettings();
  });

  $('wbWeekPrev').addEventListener('click', () => shiftWeek(-7));
  $('wbWeekNext').addEventListener('click', () => shiftWeek(7));
  $('wbWeekNow').addEventListener('click', () => {
    ui.week = null;
    refreshPlan();
  });

  $('wbBlockTitle').addEventListener('input', (event) => saveTitle(event.target.value));
  $('wbBlockNote').addEventListener('input', (event) => saveNote(event.target.value));
  $('wbBlockCat').addEventListener('change', (event) => {
    if (!ui.selectedBlock) return;
    const value = event.target.value;
    invoke('plan_block_update', {
      edit: { id: ui.selectedBlock, clearCategory: value === '', category: value || null },
    }).then(refreshPlan).catch(fail);
  });
  $('wbBlockDate').addEventListener('change', (event) => {
    if (!ui.selectedBlock || !event.target.value) return;
    const block = selectedBlockData();
    invoke('plan_block_update', {
      edit: { id: ui.selectedBlock, localDate: event.target.value, startMinute: block.startMinute, endMinute: block.endMinute },
    }).then(refreshPlan).catch(fail);
  });
  const saveSpan = () => {
    const block = selectedBlockData();
    if (!block) return;
    const start = minuteOfInput($('wbBlockStart').value);
    let end = minuteOfInput($('wbBlockEnd').value);
    if (start == null || end == null) return;
    if (end === 0) end = 1440;
    if (end <= start) end = Math.min(1440, start + 15);
    invoke('plan_block_update', { edit: { id: block.id, startMinute: start, endMinute: end } })
      .then(refreshPlan)
      .catch(fail);
  };
  $('wbBlockStart').addEventListener('change', saveSpan);
  $('wbBlockEnd').addEventListener('change', saveSpan);
  $('wbBlockDelete').addEventListener('click', () => {
    if (ui.selectedBlock) deleteBlock(ui.selectedBlock);
  });
  $('wbBlockDuplicate').addEventListener('click', () => {
    const block = selectedBlockData();
    if (!block) return;
    invoke('plan_block_add', {
      block: {
        localDate: block.localDate,
        startMinute: block.startMinute,
        endMinute: block.endMinute,
        category: block.category,
        title: block.title,
      },
    }).then((id) => {
      ui.selectedBlock = id;
      return refreshPlan();
    }).catch(fail);
  });

  $('wbOpenQuick').addEventListener('click', () => invoke('quick_toggle').catch(fail));
  $('wbSaveStudy').addEventListener('click', async () => {
    const goal = Math.max(0, Math.min(1440, Number($('wbGoal').value) || 0));
    const audio = $('wbAudio').checked;
    try {
      await invoke('study_goal_set', { minutes: goal });
      await invoke('prefs_set', { studyAudioPresence: audio });
      ui.goal = goal;
      ui.audio = audio;
      await refreshStudy();
      toast('学习设置已保存');
    } catch (err) {
      fail(err);
    }
  });
  $('wbSaveHold').addEventListener('click', async () => {
    const hold = Math.max(200, Math.min(3000, Number($('wbHoldMs').value) || 600));
    try {
      await invoke('study_longpress_set', { vk: ui.holdKey, holdMs: hold });
      ui.holdMs = hold;
      toast(ui.holdKey ? '长按已保存' : '还没选按键，长按不会生效');
    } catch (err) {
      fail(err);
    }
  });
  $('wbHoldKey').addEventListener('click', () => {
    ui.capturing = true;
    paintHoldKey();
  });
  window.addEventListener('keydown', (event) => {
    if (!ui.capturing) return;
    event.preventDefault();
    event.stopPropagation();
    ui.capturing = false;
    if (event.key !== 'Escape') ui.holdKey = event.keyCode;
    paintHoldKey();
  });

  $('wbDays').addEventListener('scroll', () => {
    $('wbHours').scrollTop = $('wbDays').scrollTop;
  });
}

function shiftWeek(days) {
  const monday = dateOf(ui.week || ui.plan.monday);
  monday.setDate(monday.getDate() + days);
  const text = `${monday.getFullYear()}-${String(monday.getMonth() + 1).padStart(2, '0')}-${String(monday.getDate()).padStart(2, '0')}`;
  ui.week = text;
  refreshPlan();
}

async function boot() {
  bind();
  try {
    const [view, prefs] = await Promise.all([invoke('study_state'), invoke('prefs_get')]);
    ui.study = view;
    ui.goal = view.goalMinutes;
    ui.audio = prefs.studyAudioPresence !== false;
    renderStudy();
    refreshLive();
    refreshApps();
    refreshPlan();
  } catch (err) {
    fail(err);
  }

  const softRefresh = debounce(() => {
    refreshStudy();
    refreshLive();
    if (ui.tab === 'apps') refreshApps();
    if (ui.tab === 'plan') refreshPlan();
  }, 220);

  await listen('perch:study', softRefresh);
  await listen('perch:study-live', refreshLive);
  await listen('perch:apps', () => {
    if (ui.tab === 'apps') refreshApps();
  });
  await listen('perch:plan', () => {
    if (ui.tab === 'plan') refreshPlan();
  });

  window.setInterval(() => {
    refreshLive();
    if (ui.tab === 'overview') refreshStudy();
    if (ui.tab === 'plan') updateNowLine();
  }, 30_000);
}

boot();