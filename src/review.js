/* 回顾（DESIGN §2.11）：把至少七天前的碎碎念再送到眼前，像翻旧笔记。
   选条、分页、往年今日都在 perch-core::review 里算好；这里只摆 DOM。
   同一天同一页永远是同一批，「换一批」往后翻一页。 */

const revEl = {};
for (const id of ['reviewSheet', 'reviewBody', 'reviewAgain', 'reviewClose', 'recallZone']) {
  revEl[id] = document.getElementById(id);
}

const revUi = { state: null, page: 0, busy: false };

const revBlock = (title, inner) => `<section class="review-block">
    <h4 class="review-block-head">${esc(title)}</h4>${inner}
  </section>`;

const revTags = (tags) => (tags.length
  ? `<div class="note-tags">${tags.map((tag) => `<span class="chip">#${esc(tag)}</span>`).join('')}</div>`
  : '');

const revRow = (note, today) => `<div class="review-item">
    <p class="review-item-head">${esc(memoryDate(note.localDate, today))}${
      note.conflict ? '<span class="rec-copy" title="同步冲突副本">副本</span>' : ''}</p>
    <p class="review-item-text">${esc(note.text)}</p>
    ${revTags(note.tags)}
  </div>`;

const revChips = (tags) => `<div class="tag-row review-tags">${tags
  .map((item) => `<button class="filter-chip" type="button" data-review-tag="${esc(item.tag)}">#${esc(item.tag)}<span class="count">${item.count}</span></button>`)
  .join('')}</div>`;

function paintReview() {
  const state = revUi.state;
  if (!state) return;
  const empty = !state.daily.length && !state.onThisDay.length;
  // 池子里没有更多可翻的就不摆「换一批」：按下去也是同一批，白点一下。
  revEl.reviewAgain.hidden = empty || state.pool <= state.daily.length;
  if (empty) {
    revEl.reviewBody.innerHTML = '<p class="review-empty">还没有可以回顾的碎碎念。写下的记录满七天，会开始在这里出现。</p>';
    return;
  }
  const blocks = [];
  if (state.daily.length) {
    blocks.push(revBlock('今天翻到这几条', state.daily.map((note) => revRow(note, state.today)).join('')));
  }
  if (state.onThisDay.length) {
    blocks.push(revBlock('往年今日', state.onThisDay.map((note) => revRow(note, state.today)).join('')));
  }
  if (state.tags.length) blocks.push(revBlock('按标签往回翻', revChips(state.tags)));
  revEl.reviewBody.innerHTML = blocks.join('');
}

async function loadReview(page) {
  const state = await invoke('review_state', { page });
  revUi.state = state;
  revUi.page = state.page;
  paintReview();
}

async function openReview() {
  if (!revEl.reviewSheet.hidden) return;
  revEl.reviewSheet.hidden = false;
  revEl.reviewClose.focus({ preventScroll: true });
  if (revUi.state) paintReview();
  try {
    await loadReview(0);
  } catch (err) {
    toast(String(err));
  }
}

function closeReview() {
  if (revEl.reviewSheet.hidden) return;
  revEl.reviewSheet.hidden = true;
}

async function turnReview() {
  if (revUi.busy) return;
  revUi.busy = true;
  try {
    await loadReview(revUi.page + 1);
  } catch (err) {
    toast(String(err));
  } finally {
    revUi.busy = false;
  }
}

/* ---------- 今天页脚上的那张卡 ---------- */

function paintRecallCard() {
  const state = revUi.state;
  const zone = revEl.recallZone;
  if (!state || !state.daily.length) {
    zone.hidden = true;
    zone.innerHTML = '';
    return;
  }
  const note = state.daily[0];
  const more = state.daily.length - 1;
  zone.hidden = false;
  zone.innerHTML = `<div class="recall-card">
      <p class="recall-head"><span>以前的碎碎念</span><span class="recall-date">${esc(memoryDate(note.localDate, state.today))}</span></p>
      <p class="recall-text">${esc(note.text)}</p>
      ${revTags(note.tags)}
      <div class="recall-foot">
        <span class="recall-more">${more > 0 ? `还有 ${more} 条` : ''}</span>
        <button class="text-btn" type="button" data-recall-open="1">翻一翻</button>
      </div>
    </div>`;
}

// 面板开着时不重算：换过的批次不该被一次同步或一次打卡悄悄翻回第一页。
async function refreshRecall() {
  if (!revEl.reviewSheet.hidden) return;
  try {
    revUi.state = await invoke('review_state', { page: 0 });
    revUi.page = 0;
    paintRecallCard();
  } catch {
    revEl.recallZone.hidden = true;
    revEl.recallZone.innerHTML = '';
  }
}

/* ---------- 事件 ---------- */

document.getElementById('recReview').addEventListener('click', openReview);
revEl.reviewAgain.addEventListener('click', turnReview);
revEl.reviewClose.addEventListener('click', closeReview);

revEl.reviewSheet.addEventListener('pointerdown', (event) => {
  if (event.target === revEl.reviewSheet) closeReview();
});

revEl.recallZone.addEventListener('click', (event) => {
  if (event.target.closest('[data-recall-open]')) openReview();
});

// 点标签就是「回去看看写过这些的那几天」：关掉面板，带着这个标签去记录页。
revEl.reviewBody.addEventListener('click', (event) => {
  const chip = event.target.closest('[data-review-tag]');
  if (!chip) return;
  const tag = chip.dataset.reviewTag;
  closeReview();
  rec.query = '';
  rec.search.value = '';
  rec.tag = tag;
  if (views.current === 'records') syncRecords();
  else setView('records');
});

window.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !revEl.reviewSheet.hidden) closeReview();
});

// 切回今天页时顺手刷新：记录页里删掉的那条不该还挂在卡片上。
views.hooks.today = refreshRecall;
refreshRecall();
