import { useEffect, useState } from 'react';
import { invoke, Prefs, StudyView, errorText } from '../lib/perch';

interface Props {
  study: StudyView | null;
  prefs: Prefs;
  onSaved: () => void;
  notify: (message: string) => void;
}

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

export default function Settings({ study, prefs, onSaved, notify }: Props) {
  const [goal, setGoal] = useState(0);
  const [audio, setAudio] = useState(true);
  const [holdKey, setHoldKey] = useState(0);
  const [holdMs, setHoldMs] = useState(600);
  const [capturing, setCapturing] = useState(false);
  const [saving, setSaving] = useState<'study' | 'hold' | null>(null);

  useEffect(() => {
    if (!study) return;
    setGoal(study.goalMinutes);
    setHoldKey(study.longpressVk);
    setHoldMs(study.longpressHoldMs);
  }, [study?.goalMinutes, study?.longpressVk, study?.longpressHoldMs]);

  useEffect(() => {
    setAudio(prefs.studyAudioPresence !== false);
  }, [prefs.studyAudioPresence]);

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

  async function saveStudy() {
    setSaving('study');
    try {
      await invoke('study_goal_set', { minutes: Math.max(0, Math.min(1440, Math.round(goal) || 0)) });
      await invoke('prefs_set', { studyAudioPresence: audio });
      onSaved();
      notify('学习设置已保存');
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

  return (
    <div className="pw-stack">
      <div className="pw-settings-grid">
        <section className="pw-card">
          <header className="pw-card-head">
            <div>
              <h2>学习</h2>
              <p>只记录，不催促；目标随时可以改。</p>
            </div>
          </header>
          <label className="pw-field">
            <span>每日目标</span>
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

          <label className="pw-switch">
            <span>
              <strong>有声音在放也算在座</strong>
              <small>看视频、听课时不会被 5 分钟空闲停打断。只看系统输出峰值，不录音。</small>
            </span>
            <input type="checkbox" checked={audio} onChange={(event) => setAudio(event.target.checked)} />
          </label>

          <div className="pw-form-foot">
            <button type="button" className="pw-btn pw-btn-primary" onClick={saveStudy} disabled={saving === 'study'}>
              {saving === 'study' ? '保存中…' : '保存学习设置'}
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

      <section className="pw-card">
        <header className="pw-card-head">
          <div>
            <h2>数据与隐私</h2>
            <p>学习记录只在本机；同步是可选的明文 WebDAV。</p>
          </div>
        </header>
        <p className="pw-hint">
          应用名称与图标只保存在本机，不参与同步。数据文件在 `%LOCALAPPDATA%\Perch`，本地设置单独存。
        </p>
        {study?.storageError ? <p className="pw-warn">学习数据是只读的：{study.storageError}</p> : null}
      </section>
    </div>
  );
}
