/* 学习相关的中文文案与颜色，只服务工作台；计算口径仍全在 perch-core。 */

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

const ST_END = {
  idle: '空闲结束',
  appSwitch: '切换了应用',
  sleep: '电脑休眠',
  lock: '锁屏',
  quit: '退出栖迟',
  cap: '满 8 小时分段',
  manual: '手动结束',
};

window.PerchStudy = {
  cats: ST_CATS,
  cat: (key) => ST_CATS.find((c) => c.key === key),
  label: (key) => (ST_CATS.find((c) => c.key === key) || {}).label || key || '未分类',
  color: (key) => (ST_CATS.find((c) => c.key === key) || {}).color || 'var(--ink-soft)',
  endLabel: (key) => ST_END[key] || '',
  options(selected, includeIgnore = false) {
    const rows = ST_CATS.map((c) =>
      `<option value="${c.key}"${c.key === selected ? ' selected' : ''}>${c.label}</option>`);
    if (includeIgnore) {
      rows.push(`<option value="ignore"${selected === 'ignore' ? ' selected' : ''}>不计入</option>`);
    }
    return rows.join('');
  },
  minutes: (value) => {
    const minutes = Math.max(0, Math.round(Number(value) || 0));
    if (minutes < 60) return `${minutes} 分钟`;
    const hours = Math.floor(minutes / 60);
    const rest = minutes % 60;
    return rest ? `${hours} 小时 ${rest} 分` : `${hours} 小时`;
  },
  clock: (minuteFromFour) => {
    const total = (4 * 60 + Number(minuteFromFour || 0)) % (24 * 60);
    return `${String(Math.floor(total / 60)).padStart(2, '0')}:${String(total % 60).padStart(2, '0')}`;
  },
  time: (iso) => String(iso || '').slice(11, 16),
};