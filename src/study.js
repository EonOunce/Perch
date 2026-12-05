/* 学习计时（DESIGN §15.10）：今天页的一小块进度 + 一张四段的学习面板。
   分类、并集、复核口径全在 perch_core::study；这里只摆 DOM、把选择送回命令。
   学习区只在展开态出现；折叠态随今天视图整块收起。 */

const studyEl = {};
for (const [key, id] of [
  ['zone', 'studyZone'], ['headNote', 'studyHeadNote'], ['card', 'studyCard'],
  ['ring', 'studyRing'], ['percent', 'studyPercent'], ['total', 'studyTotal'],
  ['bar', 'studyBar'], ['barFill', 'studyBarFill'], ['cats', 'studyCats'],
  ['reviewJump', 'studyReviewJump'], ['workbench', 'studyWorkbench'], ['paperCat', 'studyPaperCat'],
  ['paperBtn', 'studyPaperBtn'], ['error', 'studyError'],
  ['live', 'studyLive'], ['liveText', 'studyLiveText'], ['stripLive', 'stripLive'],
  ['sheet', 'studySheet'], ['close', 'studyClose'], ['tabs', 'studyTabs'],
  ['pane', 'studyPane'],
]) {
  studyEl[key] = document.getElementById(id);
}

const ST_CATS = [
  { key: 'vocab', label: '背词', color: 'var(--sage)' },
  { key: 'reading', label: '阅读', color: 'var(--mist)' },
  { key: 'sentences', label: '造句', color: 'var(--amber)' },
  { key: 'cards', label: '制卡', color: 'var(--clay)' },
  { key: 'otherEnglish', label: '其他英语', color: 'var(--sage-deep)' },
  { key: 'coding', label: '编程', color: 'var(--mist-deep)' },
  { key: 'drawing', label: '画画', color: 'var(--amber-deep)' },
  { key: 'other', label: '其他', color: 'var(--ink-soft)' },
];

const ST_SOURCE = {
  auto: '自动',
  manual: '手动',
  tile: '磁贴',
  longpress: '长按',
  import: '导入',
};

const ST_FLAG = {
  longSession: '连续较长',
  concurrent: '同时开着',
  unknownApp: '待归类',
  unclosed: '没关掉',
};

const studyUi = {
  view: null,
  tab: 'today',
  busy: false,
  paperCat: 'otherEnglish',
  capture: false,
  holdDraft: 600,
};

const stCat = (key) => ST_CATS.find((c) => c.key === key);
const stCatLabel = (key) => (stCat(key) || {}).label || key;
const stColor = (key) => (stCat(key) || {}).color || 'var(--ink-soft)';
const stMinutes = (m) => `${m} 分钟`;
const stTime = (iso) => String(iso || '').slice(11, 16);

function stCatOptions(selected, includeIgnore = false) {
  const rows = ST_CATS.map((c) =>
    `<option value="${c.key}"${c.key === selected ? ' selected' : ''}>${c.label}</option>`);
  if (includeIgnore) {
    rows.push(`<option value="ignore"${selected === 'ignore' ? ' selected' : ''}>不计入</option>`);
  }
  return rows.join('');
}

function stKeyName(vk) {
  if (!vk) return '未设置';
  if (vk >= 112 && vk <= 135) return `F${vk - 111}`;
  if (vk >= 65 && vk <= 90) return String.fromCharCode(vk);
  if (vk >= 48 && vk <= 57) return String.fromCharCode(vk);
  const named = {
    32: '空格', 13: 'Enter', 9: 'Tab', 8: 'Backspace', 45: 'Insert',
    46: 'Delete', 36: 'Home', 35: 'End', 33: 'PageUp', 34: 'PageDown',
    37: '←', 38: '↑', 39: '→', 40: '↓', 192: '`', 189: '-', 187: '=',
    219: '[', 221: ']', 220: '\\', 186: ';', 222: "'", 188: ',', 190: '.', 191: '/',
  };
  return named[vk] || `VK ${vk}`;
}

/* ---------- 今天页那一块 ---------- */

function paintStudyZone() {
  const view = studyUi.view;
  if (!view) return;
  const goal = view.goalMinutes;
  const total = view.totalMinutes;
  const percent = Math.max(0, Math.min(100, view.percent ?? 0));

  studyEl.zone.hidden = false;
  studyEl.zone.classList.toggle('is-readonly', Boolean(view.storageError));
  studyEl.headNote.textContent = goal > 0 ? `今日 ${total} / ${goal} 分钟` : `今日 ${total} 分钟`;

  if (goal > 0) {
    studyEl.ring.hidden = false;
    studyEl.bar.hidden = true;
    studyEl.ring.style.setProperty('--p', String(percent));
    studyEl.percent.textContent = `${percent}%`;
    studyEl.total.textContent = total >= goal
      ? `今天已学 ${total} 分钟`
      : total > 0 ? `还差 ${goal - total} 分钟` : '今天还没有学习记录';
  } else {
    studyEl.ring.hidden = true;
    studyEl.bar.hidden = false;
    studyEl.barFill.style.width = '100%';
    studyEl.total.textContent = total > 0 ? `今天已学 ${total} 分钟` : '今天还没有学习记录';
  }

  studyEl.cats.innerHTML = view.categories.length
    ? view.categories.map((c) =>
      `<span class="study-cat" style="--cat-color:${stColor(c.category)}">${stCatLabel(c.category)} ${c.minutes}</span>`).join('')
    : '';

  const days = view.review.length;
  studyEl.reviewJump.hidden = days === 0;
  studyEl.reviewJump.textContent = days ? `待复核 ${days} 天` : '';

  const manual = view.manual;
  if (manual) {
    studyUi.paperCat = manual.category;
    studyEl.paperCat.hidden = true;
    studyEl.paperBtn.textContent = '结束纸质学习';
    studyEl.paperBtn.classList.add('is-on');
  } else {
    if (studyEl.paperCat.options.length !== ST_CATS.length) {
      studyEl.paperCat.innerHTML = stCatOptions(studyUi.paperCat);
    }
    studyEl.paperCat.value = studyUi.paperCat;
    studyEl.paperCat.hidden = false;
    studyEl.paperBtn.textContent = '纸质学习';
    studyEl.paperBtn.classList.remove('is-on');
  }

  studyEl.error.hidden = !view.storageError;
  studyEl.error.textContent = view.storageError || '';
}

function stLiveText(live) {
  if (!live) return '';
  if (live.pending) return `正在 ${live.appLabel} · 待归类`;
  const minutes = live.minutes > 0 ? `${live.minutes} 分钟` : '不到 1 分钟';
  return `正在 ${live.appLabel} · ${minutes}`;
}

function paintStudyLive(live) {
  const text = stLiveText(live);
  studyEl.live.hidden = !text;
  studyEl.liveText.textContent = text;
  studyEl.stripLive.hidden = !text;
  studyEl.stripLive.textContent = text;
}

async function loadLive() {
  try {
    paintStudyLive(await invoke('study_live'));
  } catch (_) {
    paintStudyLive(null);
  }
}

/* ---------- 面板 ---------- */

function studyRingHtml(percent, total, goal) {
  if (goal <= 0) {
    return `<div class="study-big">
      <span class="study-bar is-big"><i style="width:100%"></i></span>
      <span class="study-big-text">今天已学 ${total} 分钟</span>
    </div>`;
  }
  return `<div class="study-big">
    <span class="study-ring is-big" style="--p:${percent}"><span class="study-ring-num">${percent}%</span></span>
    <span class="study-big-text">${total >= goal ? `今天已学 ${total} 分钟` : `${total} / ${goal} 分钟`}</span>
  </div>`;
}

function studyCatBars(view) {
  if (!view.categories.length) return '<p class="study-empty">还没有学习记录。在前台用已归类的应用，就会自动开始记。</p>';
  const max = Math.max(...view.categories.map((c) => c.minutes), 1);
  return view.categories.map((c) => `<div class="study-cat-row">
      <span class="study-cat-name"><i style="background:${stColor(c.category)}"></i>${stCatLabel(c.category)}</span>
      <span class="study-cat-track"><i style="width:${Math.round(c.minutes / max * 100)}%;background:${stColor(c.category)}"></i></span>
      <span class="study-cat-min">${c.minutes}</span>
    </div>`).join('');
}

function studySessionRow(session, reviewDay) {
  const off = session.status === 'excluded';
  const flags = session.flags
    .filter((flag) => flag !== 'unknownApp' || session.category === 'other')
    .map((flag) => `<span class="ss-flag">${ST_FLAG[flag] || esc(flag)}</span>`)
    .join('');
  const only = reviewDay && session.overlapsWith.length
    ? `<button class="text-btn" type="button" data-st-only="${esc(session.id)}" data-st-day="${esc(reviewDay)}">只算这段</button>`
    : '';
  return `<div class="study-session${off ? ' is-off' : ''}" data-session="${esc(session.id)}">
    <div class="ss-head">
      <span class="ss-app">${esc(session.appLabel)}</span>
      <span class="ss-min">${off ? '不算' : stMinutes(session.minutes)}</span>
    </div>
    <div class="ss-meta">
      <span>${stTime(session.startedAt)}–${stTime(session.endedAt)} · ${ST_SOURCE[session.source] || esc(session.source)}</span>
      ${flags}
    </div>
    <div class="ss-actions">
      <select class="study-select" data-st-cat="${esc(session.id)}" aria-label="改类别">${stCatOptions(session.category)}</select>
      <button class="text-btn" type="button" data-st-toggle="${esc(session.id)}"${reviewDay ? ` data-st-day="${esc(reviewDay)}"` : ''}>${off ? '算上' : '不算'}</button>
      <button class="text-btn" type="button" data-st-duration="${esc(session.id)}">改时长</button>
      ${only}
    </div>
    <div class="ss-duration" hidden>
      <input type="number" min="0" max="1440" step="1" value="${session.countedMinutes ?? session.minutes}" aria-label="这段算多少分钟">
      <button class="choice" type="button" data-st-save-duration="${esc(session.id)}"${reviewDay ? ` data-st-day="${esc(reviewDay)}"` : ''}>存</button>
      <button class="text-btn" type="button" data-st-clear-duration="${esc(session.id)}"${reviewDay ? ` data-st-day="${esc(reviewDay)}"` : ''}>按实际</button>
    </div>
  </div>`;
}

function studyPaperCard(view) {
  const manual = view.manual;
  if (manual) {
    return `<div class="study-paper-card is-on">
      <span>纸质学习中 · ${stTime(manual.startedAt)} 起 · ${stCatLabel(manual.category)}</span>
      <button class="choice" type="button" data-st-paper="stop">结束</button>
    </div>`;
  }
  return `<div class="study-paper-card">
    <span>纸质或线下学习</span>
    <span class="study-paper-inline">
      <select class="study-select" data-st-paper-cat aria-label="纸质学习类别">${stCatOptions(studyUi.paperCat)}</select>
      <button class="choice" type="button" data-st-paper="start">开始计时</button>
    </span>
  </div>`;
}

function paneToday(view) {
  return `<section class="study-summary">
      ${studyRingHtml(Math.max(0, Math.min(100, view.percent ?? 0)), view.totalMinutes, view.goalMinutes)}
      <div class="study-cat-bars">${studyCatBars(view)}</div>
    </section>
    ${studyPaperCard(view)}
    <div class="study-timeline">
      ${view.sessions.length
        ? view.sessions.map((s) => studySessionRow(s, null)).join('')
        : '<p class="study-empty">今天还没有时段。切到别的应用再回来，这里就会多一条。</p>'}
    </div>`;
}

function reviewQuestion(day) {
  const bits = [];
  if (day.overlapMinutes > 0) bits.push(`有 ${day.overlapMinutes} 分钟两个应用同时在前台`);
  if (day.longSessions > 0) bits.push(`${day.longSessions} 段连续超过 90 分钟`);
  if (day.unclosedSessions > 0) bits.push(`${day.unclosedSessions} 段忘记结束`);
  return `${fmtDay(day.localDate)}，${bits.join('，')}，怎么算？`;
}

function reviewTargets(day) {
  const involved = new Set();
  for (const session of day.sessions) {
    if (!session.overlapsWith.length) continue;
    involved.add(session.id);
    for (const id of session.overlapsWith) involved.add(id);
  }
  if (involved.size) return day.sessions.filter((s) => involved.has(s.id) && s.status === 'counted');
  const flagged = day.sessions.filter((s) =>
    s.status === 'counted' && (s.flags.includes('longSession') || s.flags.includes('unclosed')));
  return flagged.length ? flagged : day.sessions.filter((s) => s.status === 'counted');
}

function paneReview(view) {
  if (!view.review.length) {
    return '<p class="study-empty">没有要复核的日子。有重叠、连续超过 90 分钟或忘记结束的计时，第二天会在这里问一次。</p>';
  }
  return view.review.map((day) => `<article class="study-review-card" data-review-day="${esc(day.localDate)}">
    <p class="study-review-q">${reviewQuestion(day)}</p>
    <div class="study-review-sessions">
      ${day.sessions.map((s) => studySessionRow(s, day.localDate)).join('')}
    </div>
    <div class="study-review-foot">
      <button class="choice" type="button" data-st-review="union" data-st-day="${esc(day.localDate)}">都算</button>
      <button class="choice" type="button" data-st-review="none" data-st-day="${esc(day.localDate)}">都不算</button>
      <span class="study-hint">改了之后这一天就不再问了</span>
    </div>
  </article>`).join('');
}

function paneRules(view) {
  const unknown = view.recentApps.filter((app) => app.unknown);
  const unknownBlock = unknown.length
    ? `<section class="study-rules-block">
        <h4 class="study-subhead">待归类</h4>
        ${unknown.map((app) => `<div class="study-rule-row">
          <span class="study-rule-name">${esc(app.appKey)}<span class="study-rule-sub">今天 ${stMinutes(app.minutes)}</span></span>
          <select class="study-select" data-st-unknown="${esc(app.appKey)}" aria-label="给 ${esc(app.appKey)} 归类">
            <option value="">归为…</option>
            ${stCatOptions('', true)}
          </select>
        </div>`).join('')}
      </section>`
    : '';

  const rules = view.rules.length
    ? view.rules.map((rule) => `<div class="study-rule-row">
        <span class="study-rule-name">${esc(rule.label)}<span class="study-rule-sub">${
          rule.kind === 'title' ? `标题包含「${esc(rule.pattern)}」` : `应用 ${esc(rule.pattern)}`}</span></span>
        <select class="study-select" data-st-rule-cat="${esc(rule.id)}" aria-label="改类别">${stCatOptions(rule.category, true)}</select>
        <button class="icon-btn study-rule-del" type="button" data-st-rule-del="${esc(rule.id)}" aria-label="删除这条规则">${icon('trash')}</button>
      </div>`).join('')
    : '<p class="study-empty">还没有规则。把常用来学习的应用归到这里，之后就会自动计时。</p>';

  return `${unknownBlock}
    <section class="study-rules-block">
      <h4 class="study-subhead">规则</h4>
      ${rules}
    </section>
    <section class="study-rules-block">
      <h4 class="study-subhead">添加标题规则</h4>
      <p class="study-hint">同一个应用里只有部分窗口在学习（比如豆包只在「制卡」时算），把标题里稳定的几个字记下来。应用只写进规则名，方便你认。</p>
      <div class="study-rule-form">
        <label class="field"><span>应用</span><input id="stRuleApp" maxlength="60" placeholder="doubao"></label>
        <label class="field"><span>标题包含</span><input id="stRuleTitle" maxlength="60" placeholder="制卡"></label>
        <label class="field"><span>类别</span><select id="stRuleCat" class="study-select">${stCatOptions('cards')}</select></label>
      </div>
      <button class="choice study-rule-add" type="button" data-st-rule-add>添加</button>
    </section>`;
}

function paneGoal(view) {
  return `<section class="study-goal">
      <label class="field"><span>每日目标（分钟；0 表示不设目标）</span>
        <input id="stGoalInput" type="number" min="0" max="1440" step="1" value="${view.goalMinutes}">
      </label>
      <div class="study-goal-actions"><button class="save" type="button" data-st-goal-save>保存目标</button></div>
      <p class="sheet-hint">改目标只影响之后的进度显示，不改写已经记下的时长。</p>
    </section>
    <section class="study-key">
      <h4 class="study-subhead">纸质学习按键</h4>
      <p class="study-hint">${view.longpressVk
        ? `现在是 ${stKeyName(view.longpressVk)}，按住 ${view.longpressHoldMs} 毫秒开始或结束。`
        : '还没有设置。设置后按住这个键就能开始或结束纸质计时，不用打开栖迟。'}</p>
      <div class="study-key-row">
        <button class="choice" type="button" data-st-key-set>${studyUi.capture ? '请按一个键…' : '设置按键'}</button>
        <button class="text-btn" type="button" data-st-key-clear>清除</button>
        <label class="study-hold"><input id="stHoldInput" type="number" min="200" max="2000" step="50" value="${view.longpressHoldMs}"> 毫秒</label>
      </div>
      <button class="text-btn" type="button" data-st-hold-save>保存长按时长</button>
      <p class="sheet-hint">只监听这一个键，不记录其他按键；改完要重启栖迟才生效。</p>
    </section>
    <p class="study-hint study-device">设备：${esc(view.deviceId)}</p>`;
}

function paintStudyTabs() {
  for (const button of studyEl.tabs.querySelectorAll('[data-study-tab]')) {
    const on = button.dataset.studyTab === studyUi.tab;
    button.classList.toggle('is-on', on);
    button.setAttribute('aria-selected', String(on));
  }
}

function paintStudyPane() {
  const view = studyUi.view;
  paintStudyTabs();
  if (!view) {
    studyEl.pane.innerHTML = '<p class="study-empty">正在读取学习记录…</p>';
    return;
  }
  if (view.storageError) {
    studyEl.pane.innerHTML = `<p class="study-error">${esc(view.storageError)}</p>`;
    return;
  }
  const panes = { today: paneToday, review: paneReview, rules: paneRules, goal: paneGoal };
  studyEl.pane.innerHTML = (panes[studyUi.tab] || paneToday)(view);
}

function applyStudy(view) {
  studyUi.view = view;
  paintStudyZone();
  loadLive();
  if (!studyEl.sheet.hidden) paintStudyPane();
  updateFade();
}

async function loadStudy() {
  try {
    applyStudy(await invoke('study_state'));
  } catch (err) {
    studyEl.zone.hidden = false;
    studyEl.error.hidden = false;
    studyEl.error.textContent = String(err);
  }
}

function openStudy(tab = 'today') {
  studyUi.tab = tab;
  studyEl.sheet.hidden = false;
  paintStudyPane();
  studyEl.close.focus({ preventScroll: true });
  if (!studyUi.view) loadStudy();
}

function closeStudy() {
  if (studyEl.sheet.hidden) return;
  studyUi.capture = false;
  studyEl.sheet.hidden = true;
  if (studyUi.tab === 'goal') paintStudyPane();
}

/* ---------- 写入 ---------- */

async function stRun(task) {
  if (studyUi.busy) return;
  studyUi.busy = true;
  try {
    const view = await task();
    if (view) applyStudy(view);
  } catch (err) {
    toast(String(err));
  } finally {
    studyUi.busy = false;
  }
}

async function stChangeSession(edit, day) {
  return stRun(async () => {
    let view = await invoke('study_session_update', { edit });
    if (day) view = await invoke('study_review_set', { date: day, resolution: 'custom', note: '' });
    return view;
  });
}

async function stReviewAll(day, mode) {
  return stRun(async () => {
    const card = (studyUi.view?.review || []).find((item) => item.localDate === day);
    if (!card) return null;
    if (mode === 'none') {
      for (const session of reviewTargets(card)) {
        await invoke('study_session_update', { edit: { id: session.id, status: 'excluded' } });
      }
    }
    return invoke('study_review_set', {
      date: day,
      resolution: mode === 'union' ? 'union' : 'custom',
      note: '',
    });
  });
}

async function stOnlyThis(day, id) {
  return stRun(async () => {
    const card = (studyUi.view?.review || []).find((item) => item.localDate === day);
    const session = card?.sessions.find((item) => item.id === id);
    if (!session) return null;
    for (const other of session.overlapsWith) {
      await invoke('study_session_update', { edit: { id: other, status: 'excluded' } });
    }
    await invoke('study_session_update', { edit: { id, status: 'counted' } });
    return invoke('study_review_set', { date: day, resolution: 'custom', note: '' });
  });
}

async function stTogglePaper(category) {
  return stRun(() => invoke('study_manual_toggle', category ? { category } : {}));
}

/* ---------- 事件 ---------- */

studyEl.card.addEventListener('click', () => openStudy('today'));
studyEl.live.addEventListener('click', () => openStudy('today'));
studyEl.stripLive.addEventListener('click', () => openStudy('today'));
studyEl.reviewJump.addEventListener('click', () => openStudy('review'));
studyEl.workbench.addEventListener('click', () => {
  invoke('workbench_open').catch((err) => toast(String(err)));
});
studyEl.paperBtn.addEventListener('click', () => {
  const running = Boolean(studyUi.view?.manual);
  stTogglePaper(running ? undefined : studyUi.paperCat);
});
studyEl.paperCat.addEventListener('change', () => {
  studyUi.paperCat = studyEl.paperCat.value;
});

studyEl.close.addEventListener('click', closeStudy);
studyEl.sheet.addEventListener('pointerdown', (event) => {
  if (event.target === studyEl.sheet) closeStudy();
});
studyEl.tabs.addEventListener('click', (event) => {
  const tab = event.target.closest('[data-study-tab]');
  if (!tab) return;
  studyUi.tab = tab.dataset.studyTab;
  paintStudyPane();
});

studyEl.pane.addEventListener('click', (event) => {
  const action = event.target.closest('button');
  if (!action) return;
  const data = action.dataset;
  if (data.stPaper) {
    stTogglePaper(data.stPaper === 'start' ? studyUi.paperCat : undefined);
    return;
  }
  if (data.stToggle) {
    const session = studyUi.view?.sessions.find((s) => s.id === data.stToggle)
      || (studyUi.view?.review || []).flatMap((day) => day.sessions).find((s) => s.id === data.stToggle);
    if (session) {
      stChangeSession({ id: session.id, status: session.status === 'excluded' ? 'counted' : 'excluded' }, data.stDay);
    }
    return;
  }
  if (data.stDuration) {
    const input = action.closest('.study-session')?.querySelector('.ss-duration');
    if (input) input.hidden = !input.hidden;
    return;
  }
  if (data.stSaveDuration) {
    const input = action.closest('.ss-duration')?.querySelector('input');
    const minutes = Math.max(0, Math.round(Number(input?.value) || 0));
    stChangeSession({ id: data.stSaveDuration, countedMinutes: minutes, status: 'counted' }, data.stDay);
    return;
  }
  if (data.stClearDuration) {
    stChangeSession({ id: data.stClearDuration, clearCounted: true }, data.stDay);
    return;
  }
  if (data.stOnly) {
    stOnlyThis(data.stDay, data.stOnly);
    return;
  }
  if (data.stReview) {
    stReviewAll(data.stDay, data.stReview);
    return;
  }
  if (data.stRuleDel) {
    stRun(() => invoke('study_rule_remove', { id: data.stRuleDel }));
    return;
  }
  if (action.hasAttribute('data-st-rule-add')) {
    const appKey = document.getElementById('stRuleApp')?.value.trim();
    const pattern = document.getElementById('stRuleTitle')?.value.trim();
    const category = document.getElementById('stRuleCat')?.value;
    if (!appKey || !pattern) {
      toast('应用与标题里的一段字都要填');
      return;
    }
    stRun(() => invoke('study_rule_set', {
      kind: 'title', pattern, category, label: `${appKey} · ${pattern}`,
    }));
    return;
  }
  if (action.hasAttribute('data-st-goal-save')) {
    const minutes = Math.max(0, Math.round(Number(document.getElementById('stGoalInput')?.value) || 0));
    stRun(() => invoke('study_goal_set', { minutes }));
    return;
  }
  if (action.hasAttribute('data-st-key-set')) {
    const hold = document.getElementById('stHoldInput');
    studyUi.holdDraft = Math.max(200, Math.round(Number(hold?.value) || 600));
    studyUi.capture = true;
    paintStudyPane();
    return;
  }
  if (action.hasAttribute('data-st-key-clear')) {
    const hold = Math.max(200, Math.round(Number(document.getElementById('stHoldInput')?.value) || 600));
    stRun(() => invoke('study_longpress_set', { vk: 0, holdMs: hold }).then(loadStudy));
    toast('按键已清除，重启栖迟后生效');
    return;
  }
  if (action.hasAttribute('data-st-hold-save')) {
    if (!studyUi.view?.longpressVk) {
      toast('先设置一个按键');
      return;
    }
    const hold = Math.max(200, Math.round(Number(document.getElementById('stHoldInput')?.value) || 600));
    stRun(() => invoke('study_longpress_set', {
      vk: studyUi.view.longpressVk, holdMs: hold,
    }).then(loadStudy));
    toast('长按时长已保存，重启栖迟后生效');
  }
});

studyEl.pane.addEventListener('change', (event) => {
  const data = event.target.dataset;
  if (data.stCat) {
    stChangeSession({ id: data.stCat, category: event.target.value }, data.stDay);
    return;
  }
  if (data.stRuleCat) {
    const rule = studyUi.view?.rules.find((r) => r.id === data.stRuleCat);
    if (!rule) return;
    stRun(() => invoke('study_rule_set', {
      kind: rule.kind,
      pattern: rule.pattern,
      category: event.target.value,
      label: rule.label,
    }));
    return;
  }
  if (data.stUnknown && event.target.value) {
    const appKey = data.stUnknown;
    stRun(() => invoke('study_rule_set', {
      kind: 'process', pattern: appKey, category: event.target.value, label: appKey,
    }));
    return;
  }
  if (data.stPaperCat) studyUi.paperCat = event.target.value;
});

document.addEventListener('keydown', (event) => {
  if (!studyUi.capture) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.key === 'Escape') {
    studyUi.capture = false;
    paintStudyPane();
    return;
  }
  const vk = event.keyCode;
  // 单按修饰键不算一个键，继续等她按主键。
  if (vk === 16 || vk === 17 || vk === 18 || vk === 91 || vk === 92) return;
  studyUi.capture = false;
  stRun(() => invoke('study_longpress_set', { vk, holdMs: studyUi.holdDraft }).then(loadStudy));
  toast(`长按键设为 ${stKeyName(vk)}，重启栖迟后生效`);
}, true);

window.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !studyEl.sheet.hidden) closeStudy();
});

window.__TAURI__.event.listen('perch:study', () => {
  if (studyUi.busy) return;
  if (!studyEl.sheet.hidden && studyEl.pane.contains(document.activeElement)) return;
  loadStudy();
});

window.__TAURI__.event.listen('perch:study-live', (event) => {
  paintStudyLive(event.payload || null);
});

views.hooks.today = (() => {
  const previous = views.hooks.today;
  return () => {
    if (previous) previous();
    loadStudy();
  };
})();

loadStudy();
