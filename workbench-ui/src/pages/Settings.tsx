import { useEffect, useMemo, useState } from 'react';
import {
  AppRow,
  Prefs,
  StudyView,
  SuggestedTag,
  Tag,
  TagGroup,
  TagView,
  errorText,
  invoke,
  listen,
} from '../lib/perch';

type ThemeChoice = 'auto' | 'light' | 'dark';

type Section =
  | 'prefs'
  | 'appearance'
  | 'tracking'
  | 'focus'
  | 'tags'
  | 'hidden'
  | 'notify'
  | 'backup'
  | 'export';

interface Props {
  study: StudyView | null;
  prefs: Prefs;
  apps: AppRow[];
  theme: ThemeChoice;
  onTheme: (theme: ThemeChoice) => void;
  onSaved: () => void;
  notify: (message: string) => void;
}

interface BackupEntry {
  name: string;
  label: string;
  bytes: number;
  habits: number;
  notes: number;
  readable: boolean;
}

interface RestorePreview {
  origin: string;
  sourceKind: string;
  generatedAt?: string | null;
  schemaVersion: number;
  habits: number;
  archivedHabits: number;
  notes: number;
  checkins: number;
  moods: number;
  markers: number;
  tombstones: number;
  firstDay?: string | null;
  lastDay?: string | null;
}

interface RestoreApplied {
  origin: string;
  habits: number;
  notes: number;
}

interface ExportSaved {
  path: string;
  folder: string;
}

const SECTIONS: { key: Section; label: string; note: string }[] = [
  { key: 'prefs', label: '偏好', note: '每天开始时间、学习目标与开机启动' },
  { key: 'appearance', label: '外观', note: '跟随系统或固定明暗' },
  { key: 'tracking', label: '追踪设置', note: '离开判定、音频在座与纸质长按' },
  { key: 'focus', label: '专注应用', note: '概览里单独统计的应用' },
  { key: 'tags', label: '活动标签', note: '分组、标签与本地推荐' },
  { key: 'hidden', label: '隐藏应用', note: '不计入统计，也不在时间页显示' },
  { key: 'notify', label: '通知与提醒', note: '早晨浮出与新建安排的默认提醒' },
  { key: 'backup', label: '备份与恢复', note: '本机滚动备份与导出的 JSON' },
  { key: 'export', label: '导出数据', note: '记录、周回顾与全部数据' },
];

const THEMES: { key: ThemeChoice; label: string }[] = [
  { key: 'auto', label: '跟随系统' },
  { key: 'light', label: '浅色' },
  { key: 'dark', label: '深色' },
];

const TAG_COLORS = ['#6F8465', '#5F7D8C', '#B07A4E', '#A08A5A', '#8A7A6A', '#9A6F6A', '#8C7D90', '#7A7468'];

const KEY_NAMES: Record<number, string> = {
  32: '空格',
  13: 'Enter',
  9: 'Tab',
  8: 'Backspace',
  45: 'Insert',
  46: 'Delete',
  36: 'Home',
  35: 'End',
  33: 'PageUp',
  34: 'PageDown',
  37: '←',
  38: '↑',
  39: '→',
  40: '↓',
  192: '`',
  189: '-',
  187: '=',
  219: '[',
  221: ']',
  220: '\\',
  186: ';',
  222: "'",
  188: ',',
  190: '.',
  191: '/',
};

function keyName(vk: number): string {
  if (!vk) return '点击后按键';
  if (vk >= 112 && vk <= 135) return `F${vk - 111}`;
  if (vk >= 65 && vk <= 90) return String.fromCharCode(vk);
  if (vk >= 48 && vk <= 57) return String.fromCharCode(vk);
  return KEY_NAMES[vk] || `VK ${vk}`;
}

function uid(): string {
  return crypto.randomUUID();
}

export default function Settings({ study, prefs, apps, theme, onTheme, onSaved, notify }: Props) {
  const [section, setSection] = useState<Section>('prefs');

  const [goal, setGoal] = useState(0);
  const [holdKey, setHoldKey] = useState(0);
  const [holdMs, setHoldMs] = useState(600);
  const [capturing, setCapturing] = useState(false);
  const [saving, setSaving] = useState<'goal' | 'hold' | 'idle' | 'tag' | 'restore' | 'export' | null>(null);

  const [audio, setAudio] = useState(true);
  const [dayStart, setDayStart] = useState(4);
  const [idleMinutes, setIdleMinutes] = useState(5);
  const [focusApps, setFocusApps] = useState<string[]>([]);
  const [hiddenApps, setHiddenApps] = useState<string[]>([]);
  const [focusPick, setFocusPick] = useState('');
  const [hiddenPick, setHiddenPick] = useState('');
  const [reminderDefault, setReminderDefault] = useState(-1);
  const [morningRaise, setMorningRaise] = useState(true);

  const [tagView, setTagView] = useState<TagView | null>(null);
  const [tagError, setTagError] = useState('');
  const [editing, setEditing] = useState<Tag | null>(null);
  const [editName, setEditName] = useState('');
  const [editColor, setEditColor] = useState(TAG_COLORS[0]);
  const [editGroup, setEditGroup] = useState('');
  const [editApps, setEditApps] = useState<string[]>([]);
  const [appQuery, setAppQuery] = useState('');
  const [groupName, setGroupName] = useState('');
  const [suggestions, setSuggestions] = useState<SuggestedTag[] | null>(null);
  const [pickedSuggestions, setPickedSuggestions] = useState<boolean[]>([]);

  const [backups, setBackups] = useState<BackupEntry[]>([]);
  const [restorePreview, setRestorePreview] = useState<RestorePreview | null>(null);

  useEffect(() => {
    if (!study) return;
    setGoal(study.goalMinutes);
    setHoldKey(study.longpressVk);
    setHoldMs(study.longpressHoldMs);
  }, [study?.goalMinutes, study?.longpressVk, study?.longpressHoldMs]);

  useEffect(() => {
    setAudio(prefs.studyAudioPresence !== false);
    setDayStart(prefs.studyDayStartHour ?? 4);
    setIdleMinutes(Math.round((prefs.studyIdleSeconds ?? 300) / 60));
    setFocusApps(prefs.studyFocusApps ?? []);
    setHiddenApps(prefs.studyHiddenApps ?? []);
    setReminderDefault(prefs.studyReminderDefaultMinutes ?? -1);
    setMorningRaise(prefs.morningRaise !== false);
  }, [
    prefs.studyAudioPresence,
    prefs.studyDayStartHour,
    prefs.studyIdleSeconds,
    prefs.studyFocusApps,
    prefs.studyHiddenApps,
    prefs.studyReminderDefaultMinutes,
    prefs.morningRaise,
  ]);

  useEffect(() => {
    if (!capturing) return;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') {
        setCapturing(false);
        return;
      }
      setHoldKey(event.keyCode);
      setCapturing(false);
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [capturing]);

  useEffect(() => {
    if (section !== 'tags') return;
    let alive = true;
    invoke<TagView>('tags_get')
      .then((view) => {
        if (!alive) return;
        setTagView(view);
        setTagError(view.readOnly ?? '');
      })
      .catch((err) => {
        if (alive) setTagError(errorText(err));
      });
    const off = listen('perch:tags', () => {
      invoke<TagView>('tags_get')
        .then((view) => {
          if (alive) setTagView(view);
        })
        .catch(() => {});
    });
    return () => {
      alive = false;
      void off.then((fn) => fn());
    };
  }, [section]);

  useEffect(() => {
    if (section !== 'backup') return;
    void loadBackups();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [section]);

  const appMap = useMemo(() => new Map(apps.map((app) => [app.appKey, app])), [apps]);
  const pickable = useMemo(
    () =>
      [...apps].sort(
        (a, b) => b.windowMinutes - a.windowMinutes || a.name.localeCompare(b.name),
      ),
    [apps],
  );
  const claimed = useMemo(() => {
    const used = new Set<string>();
    for (const tag of tagView?.tags ?? []) for (const app of tag.apps) used.add(app);
    return used;
  }, [tagView]);

  const filteredApps = useMemo(() => {
    const needle = appQuery.trim().toLowerCase();
    if (!needle) return pickable;
    return pickable.filter((app) =>
      [app.name, app.appKey].some((text) => text.toLowerCase().includes(needle)),
    );
  }, [pickable, appQuery]);

  function appName(key: string): string {
    return appMap.get(key)?.name || key;
  }

  async function patchPrefs(patch: Record<string, unknown>, message?: string) {
    try {
      await invoke('prefs_set', patch);
      onSaved();
      if (message) notify(message);
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function saveGoal() {
    setSaving('goal');
    try {
      await invoke('study_goal_set', {
        minutes: Math.max(0, Math.min(1440, Math.round(goal) || 0)),
      });
      onSaved();
      notify('学习目标已保存');
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  async function saveHold() {
    setSaving('hold');
    try {
      await invoke('study_longpress_set', {
        vk: holdKey,
        holdMs: Math.max(200, Math.min(3000, Math.round(holdMs) || 600)),
      });
      onSaved();
      notify(holdKey ? '长按已保存' : '还没选按键，长按不会生效');
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  async function saveIdle() {
    const seconds = Math.max(60, Math.min(3600, Math.round(idleMinutes) * 60 || 300));
    setSaving('idle');
    try {
      await invoke('prefs_set', { studyIdleSeconds: seconds });
      setIdleMinutes(Math.round(seconds / 60));
      onSaved();
      notify(`离开判定已设为 ${Math.round(seconds / 60)} 分钟`);
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  async function toggleAudio(next: boolean) {
    setAudio(next);
    await patchPrefs({ studyAudioPresence: next });
  }

  async function toggleMorning(next: boolean) {
    setMorningRaise(next);
    await patchPrefs({ morningRaise: next });
  }

  async function toggleAutostart(next: boolean) {
    try {
      await invoke('autostart_set', { enabled: next });
      onSaved();
      notify(next ? '已设为开机启动' : '已取消开机启动');
    } catch (err) {
      notify(errorText(err));
    }
  }

  function addFocus() {
    const key = focusPick || pickable.find((app) => !focusApps.includes(app.appKey))?.appKey;
    if (!key || focusApps.includes(key)) return;
    setFocusApps((old) => [...old, key]);
    setFocusPick('');
    void patchPrefs({ studyFocusApps: [...focusApps, key] }, '已加入专注应用');
  }

  function removeFocus(key: string) {
    setFocusApps((old) => old.filter((item) => item !== key));
    void patchPrefs({ studyFocusApps: focusApps.filter((item) => item !== key) }, '已移出专注应用');
  }

  function addHidden() {
    const key = hiddenPick || pickable.find((app) => !hiddenApps.includes(app.appKey))?.appKey;
    if (!key || hiddenApps.includes(key)) return;
    setHiddenApps((old) => [...old, key]);
    setHiddenPick('');
    void patchPrefs({ studyHiddenApps: [...hiddenApps, key] }, '已隐藏这个应用');
  }

  function removeHidden(key: string) {
    setHiddenApps((old) => old.filter((item) => item !== key));
    void patchPrefs({ studyHiddenApps: hiddenApps.filter((item) => item !== key) }, '已取消隐藏');
  }

  async function loadBackups() {
    try {
      setBackups(await invoke<BackupEntry[]>('restore_backups'));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function previewBackup(name: string) {
    try {
      setRestorePreview(await invoke<RestorePreview>('restore_preview_backup', { name }));
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function pickBackupFile() {
    try {
      const preview = await invoke<RestorePreview | null>('restore_pick_file');
      if (preview) setRestorePreview(preview);
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function applyRestore() {
    if (!restorePreview) return;
    setSaving('restore');
    try {
      const applied = await invoke<RestoreApplied>('restore_apply');
      setRestorePreview(null);
      await loadBackups();
      onSaved();
      notify(`已恢复 ${applied.origin}：${applied.habits} 个习惯、${applied.notes} 条记录`);
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  function cancelRestore() {
    invoke('restore_cancel').catch(() => {});
    setRestorePreview(null);
  }

  async function exportMarkdown(kind: 'notes' | 'review') {
    setSaving('export');
    try {
      const preview = await invoke<{ text: string; name: string; folder: string }>('export_preview', {
        kind,
      });
      const saved = await invoke<ExportSaved>('export_save', {
        kind,
        name: preview.name,
        text: preview.text,
      });
      notify(`已导出到 ${saved.path}`);
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  async function exportAll() {
    setSaving('export');
    try {
      const saved = await invoke<ExportSaved>('export_json');
      notify(`全部数据已导出到 ${saved.path}`);
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  async function openExportFolder() {
    try {
      const folder = await invoke<string>('export_open_folder');
      notify(`已打开 ${folder}`);
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function saveBook(groups: TagGroup[], tags: Tag[], message: string) {
    setSaving('tag');
    try {
      const view = await invoke<TagView>('tags_save', { groups, tags });
      setTagView(view);
      setTagError(view.readOnly ?? '');
      onSaved();
      notify(message);
    } catch (err) {
      notify(errorText(err));
    } finally {
      setSaving(null);
    }
  }

  async function addGroup() {
    const name = groupName.trim();
    if (!name) return;
    const groups = [...(tagView?.groups ?? []), { id: uid(), name }];
    setGroupName('');
    await saveBook(groups, tagView?.tags ?? [], '已添加分组');
  }

  async function removeGroup(id: string) {
    const groups = tagView?.groups ?? [];
    if (groups.length <= 1) {
      notify('至少要留一个分组。');
      return;
    }
    const rest = groups.filter((group) => group.id !== id);
    const tags = tagView?.tags ?? [];
    await saveBook(rest, tags, '分组已删除，组内标签并到第一个分组');
  }

  function startNewTag() {
    setEditing({ id: '', groupId: tagView?.groups[0]?.id ?? '', name: '', color: TAG_COLORS[0], apps: [] });
    setEditName('');
    setEditColor(TAG_COLORS[tagView?.tags.length ? tagView.tags.length % TAG_COLORS.length : 0]);
    setEditGroup(tagView?.groups[0]?.id ?? '');
    setEditApps([]);
    setAppQuery('');
    setSuggestions(null);
  }

  function startEditTag(tag: Tag) {
    setEditing(tag);
    setEditName(tag.name);
    setEditColor(tag.color || TAG_COLORS[0]);
    setEditGroup(tag.groupId);
    setEditApps([...tag.apps]);
    setAppQuery('');
    setSuggestions(null);
  }

  async function saveTag() {
    if (!editing) return;
    const name = editName.trim();
    if (!name) {
      notify('标签要先有个名字。');
      return;
    }
    if (!editGroup) {
      notify('先建一个分组，再把标签放进去。');
      return;
    }
    const next: Tag = {
      id: editing.id || uid(),
      groupId: editGroup,
      name,
      color: editColor,
      apps: editApps,
    };
    const tags = editing.id
      ? (tagView?.tags ?? []).map((tag) => (tag.id === editing.id ? next : tag))
      : [...(tagView?.tags ?? []), next];
    setEditing(null);
    await saveBook(tagView?.groups ?? [], tags, '活动标签已保存');
  }

  async function deleteTag(id: string) {
    const tags = (tagView?.tags ?? []).filter((tag) => tag.id !== id);
    if (editing?.id === id) setEditing(null);
    await saveBook(tagView?.groups ?? [], tags, '标签已删除');
  }

  function toggleEditApp(key: string) {
    setEditApps((old) => (old.includes(key) ? old.filter((item) => item !== key) : [...old, key]));
  }

  async function recommend() {
    try {
      const list = await invoke<SuggestedTag[]>('tags_recommend');
      setSuggestions(list);
      setPickedSuggestions(list.map(() => true));
      if (list.length === 0) notify('没有可以自动分类的应用。');
    } catch (err) {
      notify(errorText(err));
    }
  }

  async function adoptSuggestions() {
    if (!suggestions) return;
    const groups: TagGroup[] = tagView?.groups.length
      ? tagView.groups
      : [{ id: uid(), name: '我的标签' }];
    const tags: Tag[] = (tagView?.tags ?? []).map((tag) => ({ ...tag, apps: [...tag.apps] }));
    suggestions.forEach((suggestion, index) => {
      if (!pickedSuggestions[index]) return;
      const already = new Set(tags.flatMap((tag) => tag.apps));
      const appsToAdd = suggestion.apps.filter((app) => !already.has(app));
      if (appsToAdd.length === 0) return;
      const same = tags.find((tag) => tag.name === suggestion.name);
      if (same) same.apps = [...same.apps, ...appsToAdd];
      else
        tags.push({
          id: uid(),
          groupId: groups[0].id,
          name: suggestion.name,
          color: suggestion.color,
          apps: appsToAdd,
        });
    });
    setSuggestions(null);
    await saveBook(groups, tags, '已采用推荐方案');
  }

  const current = SECTIONS.find((item) => item.key === section)!;

  return (
    <div className="pw-set">
      <nav className="pw-set-nav" aria-label="设置分区">
        {SECTIONS.map((item) => (
          <button
            key={item.key}
            type="button"
            className={section === item.key ? 'is-on' : ''}
            onClick={() => setSection(item.key)}
          >
            <strong>{item.label}</strong>
            <small>{item.note}</small>
          </button>
        ))}
      </nav>

      <div className="pw-set-body">
        {section === 'prefs' ? (
          <>
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>偏好</h2>
                  <p>目标与时间轴都可以按自己的作息改，不写死。</p>
                </div>
              </header>
              <label className="pw-field">
                <span>每日学习目标</span>
                <div className="pw-inline">
                  <input
                    className="pw-input"
                    type="number"
                    min={0}
                    max={1440}
                    step={15}
                    value={goal}
                    onChange={(event) => setGoal(Number(event.target.value))}
                  />
                  <em>分钟</em>
                </div>
              </label>
              <p className="pw-hint">0 表示不设目标，只记录总量。</p>

              <label className="pw-field">
                <span>每天开始时间</span>
                <select
                  className="pw-select"
                  value={dayStart}
                  onChange={(event) => {
                    const value = Number(event.target.value);
                    setDayStart(value);
                    void patchPrefs({ studyDayStartHour: value }, `概览从 ${String(value).padStart(2, '0')}:00 开始排`);
                  }}
                >
                  {Array.from({ length: 13 }, (_, hour) => (
                    <option key={hour} value={hour}>
                      {String(hour).padStart(2, '0')}:00
                    </option>
                  ))}
                </select>
              </label>
              <p className="pw-hint">
                只影响概览横轴与内环从哪一小时开始画；记录归到哪一天仍然按 04:00 日界算，不会因为改这里而挪动历史。
              </p>

              <label className="pw-switch">
                <span>
                  <strong>开机启动</strong>
                  <small>登录 Windows 后自动把卡片放到桌面右下角，不弹窗、不抢焦点。</small>
                </span>
                <input
                  type="checkbox"
                  checked={prefs.autostart === true}
                  onChange={(event) => void toggleAutostart(event.target.checked)}
                />
              </label>

              <div className="pw-form-foot">
                <button
                  type="button"
                  className="pw-btn pw-btn-primary"
                  onClick={saveGoal}
                  disabled={saving === 'goal'}
                >
                  {saving === 'goal' ? '保存中…' : '保存目标'}
                </button>
              </div>
              {study?.storageError ? <p className="pw-warn">学习数据是只读的：{study.storageError}</p> : null}
            </section>
          </>
        ) : null}

        {section === 'appearance' ? (
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>外观</h2>
                <p>工作台、卡片与快速记录窗共用同一套明暗。</p>
              </div>
            </header>
            <div className="pw-theme is-page" role="group" aria-label="外观">
              {THEMES.map((item) => (
                <button
                  key={item.key}
                  type="button"
                  className={theme === item.key ? 'is-on' : ''}
                  onClick={() => onTheme(item.key)}
                >
                  {item.label}
                </button>
              ))}
            </div>
            <p className="pw-hint">跟随系统时会随 Windows 的深浅色切换，不需要重启。</p>
          </section>
        ) : null}

        {section === 'tracking' ? (
          <div className="pw-settings-grid">
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>离开判定</h2>
                  <p>多久没有输入就结束当前学习段。</p>
                </div>
              </header>
              <label className="pw-field">
                <span>停止计时</span>
                <div className="pw-inline">
                  <input
                    className="pw-input"
                    type="number"
                    min={1}
                    max={60}
                    step={1}
                    value={idleMinutes}
                    onChange={(event) => setIdleMinutes(Number(event.target.value))}
                  />
                  <em>分钟</em>
                </div>
              </label>
              <div className="pw-presets">
                {[1, 3, 5, 10, 15].map((minute) => (
                  <button
                    key={minute}
                    type="button"
                    className={idleMinutes === minute ? 'is-on' : ''}
                    onClick={() => setIdleMinutes(minute)}
                  >
                    {minute} 分钟
                  </button>
                ))}
              </div>
              <p className="pw-hint">最短 1 分钟，最长 60 分钟。有声音在放时按下面的开关另算。</p>

              <label className="pw-switch">
                <span>
                  <strong>有声音在放也算在座</strong>
                  <small>看视频、听课时不会被空闲停打断。只看系统输出峰值，不录音。</small>
                </span>
                <input type="checkbox" checked={audio} onChange={(event) => void toggleAudio(event.target.checked)} />
              </label>

              <div className="pw-form-foot">
                <button
                  type="button"
                  className="pw-btn pw-btn-primary"
                  onClick={saveIdle}
                  disabled={saving === 'idle'}
                >
                  {saving === 'idle' ? '保存中…' : '保存离开判定'}
                </button>
              </div>
            </section>

            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>纸质学习长按</h2>
                  <p>按住一个键切换纸质计时；全局生效。</p>
                </div>
              </header>
              <div className="pw-field">
                <span>当前按键</span>
                <button
                  type="button"
                  className={`pw-key${capturing ? ' is-capturing' : ''}`}
                  onClick={() => setCapturing((value) => !value)}
                >
                  {capturing ? '按下要用的键…' : keyName(holdKey)}
                </button>
              </div>
              <label className="pw-field">
                <span>按住时长</span>
                <div className="pw-inline">
                  <input
                    className="pw-input"
                    type="number"
                    min={200}
                    max={3000}
                    step={50}
                    value={holdMs}
                    onChange={(event) => setHoldMs(Number(event.target.value))}
                  />
                  <em>毫秒</em>
                </div>
              </label>
              <p className="pw-hint">Esc 取消按键选择。长按期间不会输入到别的窗口。</p>
              <div className="pw-form-foot">
                <button type="button" className="pw-btn" onClick={saveHold} disabled={saving === 'hold'}>
                  {saving === 'hold' ? '保存中…' : '保存长按'}
                </button>
              </div>
            </section>
          </div>
        ) : null}

        {section === 'focus' ? (
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>专注应用</h2>
                <p>挑出来的应用会在概览里单独出一张卡片，按所选范围算时长。</p>
              </div>
              <span className="pw-count">{focusApps.length} 个</span>
            </header>
            {focusApps.length > 0 ? (
              <ul className="pw-chip-list">
                {focusApps.map((key) => (
                  <li key={key}>
                    <span className="pw-chip-dot" />
                    <span>{appName(key)}</span>
                    <small>{appMap.get(key)?.windowMinutes ?? 0} 分 / 7 天</small>
                    <button type="button" onClick={() => removeFocus(key)} aria-label={`移出 ${appName(key)}`}>
                      ×
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="pw-empty">还没有选专注应用。不选也没关系，概览只是少一张卡片。</p>
            )}
            <div className="pw-pick-bar">
              <select className="pw-select" value={focusPick} onChange={(event) => setFocusPick(event.target.value)}>
                <option value="">选择一个应用…</option>
                {pickable
                  .filter((app) => !focusApps.includes(app.appKey))
                  .map((app) => (
                    <option key={app.appKey} value={app.appKey}>
                      {app.name}
                    </option>
                  ))}
              </select>
              <button type="button" className="pw-btn" onClick={addFocus}>
                加入专注
              </button>
            </div>
            <p className="pw-hint">专注应用只是单独统计，不影响英语目标，也不改变分类。</p>
          </section>
        ) : null}

        {section === 'tags' ? (
          <div className="pw-stack">
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>活动标签</h2>
                  <p>概览中环按这里的标签着色；一个应用只归到一个标签。</p>
                </div>
                <button type="button" className="pw-btn" onClick={startNewTag}>
                  新建标签
                </button>
              </header>
              {tagError ? <p className="pw-warn">{tagError}</p> : null}

              <div className="pw-tag-groups">
                {(tagView?.groups ?? []).map((group) => (
                  <span className="pw-tag-group" key={group.id}>
                    {group.name}
                    <button type="button" onClick={() => void removeGroup(group.id)} aria-label={`删除分组 ${group.name}`}>
                      ×
                    </button>
                  </span>
                ))}
                <span className="pw-tag-add">
                  <input
                    className="pw-input"
                    value={groupName}
                    placeholder="新分组"
                    onChange={(event) => setGroupName(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter') void addGroup();
                    }}
                  />
                  <button type="button" className="pw-btn" onClick={() => void addGroup()}>
                    添加分组
                  </button>
                </span>
              </div>

              {(tagView?.tags ?? []).length > 0 ? (
                <ul className="pw-tag-list">
                  {(tagView?.tags ?? []).map((tag) => (
                    <li className={editing?.id === tag.id ? 'is-editing' : ''} key={tag.id}>
                      <span className="pw-tag-dot" style={{ background: tag.color }} />
                      <div className="pw-tag-body">
                        <strong>{tag.name}</strong>
                        <small>
                          {tag.apps.length > 0 ? tag.apps.map(appName).join('、') : '还没有应用'}
                        </small>
                      </div>
                      <span className="pw-tag-group-name">
                        {(tagView?.groups ?? []).find((group) => group.id === tag.groupId)?.name ?? ''}
                      </span>
                      <button type="button" className="pw-btn" onClick={() => startEditTag(tag)}>
                        编辑
                      </button>
                      <button type="button" className="pw-btn pw-btn-ghost is-danger" onClick={() => void deleteTag(tag.id)}>
                        删除
                      </button>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="pw-empty">还没有标签。可以自己建，也可以先看推荐方案。</p>
              )}
            </section>

            {editing ? (
              <section className="pw-card pw-tag-editor">
                <header className="pw-card-head">
                  <div>
                    <h2>{editing.id ? '编辑标签' : '新建标签'}</h2>
                    <p>名字、颜色、分组与应用归属都可以改。</p>
                  </div>
                </header>
                <div className="pw-tag-form">
                  <label className="pw-field">
                    <span>标签名</span>
                    <input
                      className="pw-input"
                      value={editName}
                      placeholder="比如 英语学习"
                      onChange={(event) => setEditName(event.target.value)}
                    />
                  </label>
                  <label className="pw-field">
                    <span>颜色</span>
                    <span className="pw-colors">
                      {TAG_COLORS.map((color) => (
                        <button
                          key={color}
                          type="button"
                          className={editColor === color ? 'is-on' : ''}
                          style={{ background: color }}
                          onClick={() => setEditColor(color)}
                          aria-label={`颜色 ${color}`}
                        />
                      ))}
                      <input
                        type="color"
                        value={/^#[0-9a-fA-F]{6}$/.test(editColor) ? editColor : TAG_COLORS[0]}
                        onChange={(event) => setEditColor(event.target.value)}
                      />
                    </span>
                  </label>
                  <label className="pw-field">
                    <span>分组</span>
                    <select
                      className="pw-select"
                      value={editGroup}
                      onChange={(event) => setEditGroup(event.target.value)}
                    >
                      {(tagView?.groups ?? []).map((group) => (
                        <option key={group.id} value={group.id}>
                          {group.name}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>
                <div className="pw-pick-head">
                  <span>应用归属</span>
                  <input
                    className="pw-input"
                    value={appQuery}
                    placeholder="搜索应用"
                    onChange={(event) => setAppQuery(event.target.value)}
                  />
                </div>
                <ul className="pw-app-picker">
                  {filteredApps.map((app) => (
                    <li key={app.appKey}>
                      <label>
                        <input
                          type="checkbox"
                          checked={editApps.includes(app.appKey)}
                          disabled={claimed.has(app.appKey) && !editApps.includes(app.appKey)}
                          onChange={() => toggleEditApp(app.appKey)}
                        />
                        <span>{app.name}</span>
                        <small>{app.appKey}</small>
                      </label>
                    </li>
                  ))}
                </ul>
                <p className="pw-hint">已经属于别的标签的应用是灰的；要让给这个标签，先去那边的标签里移出。</p>
                <div className="pw-form-foot">
                  <button type="button" className="pw-btn" onClick={() => setEditing(null)}>
                    取消
                  </button>
                  <button
                    type="button"
                    className="pw-btn pw-btn-primary"
                    onClick={() => void saveTag()}
                    disabled={saving === 'tag'}
                  >
                    {saving === 'tag' ? '保存中…' : '保存标签'}
                  </button>
                </div>
              </section>
            ) : null}

            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>推荐分类方案</h2>
                  <p>按本机的应用名与分类做关键词归类，不联网。</p>
                </div>
                <button type="button" className="pw-btn" onClick={() => void recommend()}>
                  推荐分类方案
                </button>
              </header>
              <p className="pw-hint">仅分类用途明确的应用，浏览器、聊天应用等不会分类。</p>
              {suggestions ? (
                suggestions.length > 0 ? (
                  <>
                    <ul className="pw-reco">
                      {suggestions.map((suggestion, index) => (
                        <li key={suggestion.name}>
                          <label>
                            <input
                              type="checkbox"
                              checked={pickedSuggestions[index] ?? false}
                              onChange={(event) =>
                                setPickedSuggestions((old) =>
                                  old.map((value, at) => (at === index ? event.target.checked : value)),
                                )
                              }
                            />
                            <span className="pw-tag-dot" style={{ background: suggestion.color }} />
                            <strong>{suggestion.name}</strong>
                            <small>{suggestion.apps.map(appName).join('、')}</small>
                          </label>
                        </li>
                      ))}
                    </ul>
                    <div className="pw-form-foot">
                      <button type="button" className="pw-btn pw-btn-primary" onClick={() => void adoptSuggestions()}>
                        采用推荐方案
                      </button>
                    </div>
                  </>
                ) : (
                  <p className="pw-empty">现有应用还没有能可靠归类的。可以自己创建标签。</p>
                )
              ) : (
                <div className="pw-form-foot">
                  <button type="button" className="pw-btn" onClick={startNewTag}>
                    自己创建标签
                  </button>
                </div>
              )}
            </section>
          </div>
        ) : null}

        {section === 'hidden' ? (
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>隐藏应用</h2>
                <p>隐藏后不再计入目标、分类、应用与小时分布，时间页也不显示。</p>
              </div>
              <span className="pw-count">{hiddenApps.length} 个</span>
            </header>
            {hiddenApps.length > 0 ? (
              <ul className="pw-chip-list">
                {hiddenApps.map((key) => (
                  <li key={key}>
                    <span className="pw-chip-dot is-muted" />
                    <span>{appName(key)}</span>
                    <button type="button" onClick={() => removeHidden(key)} aria-label={`取消隐藏 ${appName(key)}`}>
                      ×
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="pw-empty">没有隐藏的应用。记录里出现的都会正常统计。</p>
            )}
            <div className="pw-pick-bar">
              <select className="pw-select" value={hiddenPick} onChange={(event) => setHiddenPick(event.target.value)}>
                <option value="">选择一个应用…</option>
                {pickable
                  .filter((app) => !hiddenApps.includes(app.appKey))
                  .map((app) => (
                    <option key={app.appKey} value={app.appKey}>
                      {app.name}
                    </option>
                  ))}
              </select>
              <button type="button" className="pw-btn" onClick={addHidden}>
                隐藏
              </button>
            </div>
            <p className="pw-hint">隐藏是统计口径，不删记录；以后取消隐藏，历史时长会重新算进来。</p>
          </section>
        ) : null}

        {section === 'notify' ? (
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>通知与提醒</h2>
                <p>只在你明确设过的地方提醒，不催。</p>
              </div>
            </header>
            <label className="pw-switch">
              <span>
                <strong>早晨浮出</strong>
                <small>早上第一次解锁后把卡片短暂提到前台，让你看见昨晚与今天的入口。</small>
              </span>
              <input
                type="checkbox"
                checked={morningRaise}
                onChange={(event) => void toggleMorning(event.target.checked)}
              />
            </label>
            <label className="pw-field">
              <span>新建安排的默认提醒</span>
              <select
                className="pw-select"
                value={reminderDefault}
                onChange={(event) => {
                  const value = Number(event.target.value);
                  setReminderDefault(value);
                  void patchPrefs({ studyReminderDefaultMinutes: value });
                }}
              >
                <option value={-1}>不提醒</option>
                <option value={0}>准时</option>
                <option value={5}>提前 5 分钟</option>
                <option value={10}>提前 10 分钟</option>
                <option value={15}>提前 15 分钟</option>
                <option value={30}>提前 30 分钟</option>
              </select>
            </label>
            <p className="pw-hint">只影响新建的安排；已有安排仍按各自保存的提醒。</p>
          </section>
        ) : null}

        {section === 'backup' ? (
          <div className="pw-stack">
            <section className="pw-card">
              <header className="pw-card-head">
                <div>
                  <h2>本机备份</h2>
                  <p>每次保存都会留一份滚动备份，默认保留最近几份。</p>
                </div>
                <button type="button" className="pw-btn" onClick={() => void pickBackupFile()}>
                  从文件恢复…
                </button>
              </header>
              {backups.length > 0 ? (
                <ul className="pw-backups">
                  {backups.map((entry) => (
                    <li key={entry.name}>
                      <div>
                        <strong>{entry.label}</strong>
                        <small>
                          {entry.habits} 个习惯 · {entry.notes} 条记录 · {Math.max(1, Math.round(entry.bytes / 1024))} KB
                        </small>
                      </div>
                      <button
                        type="button"
                        className="pw-btn"
                        onClick={() => void previewBackup(entry.name)}
                        disabled={!entry.readable}
                      >
                        预览
                      </button>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="pw-empty">还没有本机备份。保存过记录之后这里会出现。</p>
              )}
            </section>

            {restorePreview ? (
              <section className="pw-card pw-restore">
                <header className="pw-card-head">
                  <div>
                    <h2>确认恢复</h2>
                    <p>{restorePreview.sourceKind === 'file' ? '这个文件' : '这份备份'}：{restorePreview.origin}</p>
                  </div>
                </header>
                <div className="pw-restore-grid">
                  <div>
                    <span>惯</span>
                    <strong>{restorePreview.habits}</strong>
                    <small>归档 {restorePreview.archivedHabits}</small>
                  </div>
                  <div>
                    <span>记录</span>
                    <strong>{restorePreview.notes}</strong>
                    <small>心情 {restorePreview.moods}</small>
                  </div>
                  <div>
                    <span>打卡</span>
                    <strong>{restorePreview.checkins}</strong>
                    <small>标记 {restorePreview.markers}</small>
                  </div>
                  <div>
                    <span>日期</span>
                    <strong>{restorePreview.lastDay ?? '—'}</strong>
                    <small>最早 {restorePreview.firstDay ?? '—'}</small>
                  </div>
                </div>
                <p className="pw-hint">恢复会替换当前的本机数据。学习计时与工具数据不受影响。</p>
                <div className="pw-form-foot">
                  <button type="button" className="pw-btn" onClick={cancelRestore}>
                    取消
                  </button>
                  <button
                    type="button"
                    className="pw-btn pw-btn-primary"
                    onClick={() => void applyRestore()}
                    disabled={saving === 'restore'}
                  >
                    {saving === 'restore' ? '恢复中…' : '确认恢复这份数据'}
                  </button>
                </div>
              </section>
            ) : null}
          </div>
        ) : null}

        {section === 'export' ? (
          <section className="pw-card">
            <header className="pw-card-head">
              <div>
                <h2>导出数据</h2>
                <p>导出是 Markdown 或 JSON 文件，落在「文档\栖迟导出」。</p>
              </div>
              <button type="button" className="pw-btn" onClick={() => void openExportFolder()}>
                打开导出文件夹
              </button>
            </header>
            <div className="pw-export-grid">
              <button type="button" className="pw-export" onClick={() => void exportMarkdown('notes')} disabled={saving === 'export'}>
                <strong>记录</strong>
                <small>全部记录与心情，Markdown</small>
              </button>
              <button type="button" className="pw-export" onClick={() => void exportMarkdown('review')} disabled={saving === 'export'}>
                <strong>周回顾</strong>
                <small>本周统计与文字回顾，Markdown</small>
              </button>
              <button type="button" className="pw-export" onClick={() => void exportAll()} disabled={saving === 'export'}>
                <strong>全部数据</strong>
                <small>data.json 的完整快照，JSON</small>
              </button>
            </div>
            <p className="pw-hint">导出的文件只在本机；同步是可选的明文 WebDAV，不在这里。</p>
          </section>
        ) : null}

        <p className="pw-set-foot">{current.note}</p>
      </div>
    </div>
  );
}
