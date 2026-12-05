//! 番茄钟走时口径：专注/休息两相，结束就停，不自动连播（DESIGN §16.7）。
//!
//! 走时按「到点时刻」算，不靠界面每秒自减：工作台、悬浮窗、顶栏谁先来读，
//! 都得到同一个剩余秒数；界面全关着的那段时间也不会走丢。计时状态只在本进程内，
//! 应用退出就归零——不写进 `tools.json`，也不参与同步。

use serde::Serialize;

use crate::toolbox::Pomodoro;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Work,
    Break,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Work => "专注",
            Phase::Break => "休息",
        }
    }

    fn next(self) -> Phase {
        match self {
            Phase::Work => Phase::Break,
            Phase::Break => Phase::Work,
        }
    }
}

/// 给界面看的快照。`remainingSeconds` 已经按当前时刻算好。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClockView {
    pub phase: Phase,
    pub running: bool,
    pub remaining_seconds: u32,
    pub work_minutes: u32,
    pub break_minutes: u32,
}

#[derive(Debug, Clone)]
pub struct Clock {
    phase: Phase,
    running: bool,
    remaining_seconds: u32,
    deadline_ms: Option<u64>,
    work_minutes: u32,
    break_minutes: u32,
}

impl Clock {
    pub fn new(work_minutes: i32, break_minutes: i32) -> Clock {
        let pomodoro = Pomodoro {
            work_minutes,
            break_minutes,
        }
        .clamp();
        let work = pomodoro.work_minutes as u32;
        Clock {
            phase: Phase::Work,
            running: false,
            remaining_seconds: work * 60,
            deadline_ms: None,
            work_minutes: work,
            break_minutes: pomodoro.break_minutes as u32,
        }
    }

    /// 改时长同时复位：正在走的那一轮按旧时长算已经说不清了，不如从专注重新开始。
    pub fn set_durations(&mut self, work_minutes: i32, break_minutes: i32) {
        let next = Clock::new(work_minutes, break_minutes);
        self.work_minutes = next.work_minutes;
        self.break_minutes = next.break_minutes;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Work;
        self.running = false;
        self.deadline_ms = None;
        self.remaining_seconds = self.work_minutes * 60;
    }

    pub fn start(&mut self, now_ms: u64) {
        if self.running {
            return;
        }
        self.settle(now_ms);
        if self.remaining_seconds == 0 {
            self.remaining_seconds = self.duration_seconds(self.phase);
        }
        self.deadline_ms = Some(now_ms + u64::from(self.remaining_seconds) * 1000);
        self.running = true;
    }

    pub fn pause(&mut self, now_ms: u64) {
        if !self.running {
            return;
        }
        self.settle(now_ms);
        self.running = false;
        self.deadline_ms = None;
    }

    /// 读到点时先结算。跨过结束时刻只切一次相然后停下——不自动接着走下一轮。
    pub fn view(&mut self, now_ms: u64) -> ClockView {
        self.settle(now_ms);
        ClockView {
            phase: self.phase,
            running: self.running,
            remaining_seconds: self.remaining_seconds,
            work_minutes: self.work_minutes,
            break_minutes: self.break_minutes,
        }
    }

    /// 这一轮刚走完时返回走完的那一相，供调用方决定要不要提示。
    pub fn take_completed(&mut self, now_ms: u64) -> Option<Phase> {
        let before = self.phase;
        let was_running = self.running;
        self.settle(now_ms);
        if was_running && !self.running && self.phase != before {
            Some(before)
        } else {
            None
        }
    }

    fn settle(&mut self, now_ms: u64) {
        let Some(deadline) = self.deadline_ms else {
            return;
        };
        if now_ms < deadline {
            self.remaining_seconds = seconds_left(deadline - now_ms);
            return;
        }
        self.phase = self.phase.next();
        self.running = false;
        self.deadline_ms = None;
        self.remaining_seconds = self.duration_seconds(self.phase);
    }

    fn duration_seconds(&self, phase: Phase) -> u32 {
        match phase {
            Phase::Work => self.work_minutes * 60,
            Phase::Break => self.break_minutes * 60,
        }
    }
}

/// 向上取整：还剩 0.2 秒也要显示 1 秒，别提前跳零。
fn seconds_left(ms: u64) -> u32 {
    ms.div_ceil(1000).min(u64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;

    #[test]
    fn a_started_clock_counts_down_against_the_deadline() {
        let mut clock = Clock::new(25, 5);
        clock.start(1_000);
        let view = clock.view(1_000 + 61 * 1000);
        assert!(view.running);
        assert_eq!(view.phase, Phase::Work);
        assert_eq!(view.remaining_seconds, 25 * 60 - 61);
    }

    #[test]
    fn finishing_work_switches_to_a_paused_break_and_stays_there() {
        let mut clock = Clock::new(25, 5);
        clock.start(0);
        let view = clock.view(25 * MINUTE + 5_000);
        assert_eq!(view.phase, Phase::Break);
        assert!(!view.running);
        assert_eq!(view.remaining_seconds, 5 * 60);
        // 再等一小时也不会自己开始休息或回到专注。
        let later = clock.view(90 * MINUTE);
        assert_eq!(later.phase, Phase::Break);
        assert!(!later.running);
        assert_eq!(later.remaining_seconds, 5 * 60);
    }

    #[test]
    fn the_phase_completes_exactly_at_the_deadline() {
        let mut clock = Clock::new(1, 1);
        clock.start(0);
        let before = clock.view(MINUTE - 1);
        assert!(before.running);
        assert_eq!(before.remaining_seconds, 1);
        let at = clock.view(MINUTE);
        assert_eq!(at.phase, Phase::Break);
        assert!(!at.running);
    }

    #[test]
    fn pause_keeps_the_rounded_remainder_and_resume_continues_it() {
        let mut clock = Clock::new(10, 5);
        clock.start(0);
        clock.pause(2 * MINUTE + 500);
        let paused = clock.view(9 * MINUTE);
        assert!(!paused.running);
        assert_eq!(paused.remaining_seconds, 10 * 60 - 120);
        clock.start(10 * MINUTE);
        let resumed = clock.view(11 * MINUTE);
        assert!(resumed.running);
        assert_eq!(resumed.remaining_seconds, 10 * 60 - 120 - 60);
    }

    #[test]
    fn reset_returns_to_a_full_work_round() {
        let mut clock = Clock::new(25, 5);
        clock.start(0);
        clock.pause(5 * MINUTE);
        clock.reset();
        let view = clock.view(0);
        assert_eq!(view.phase, Phase::Work);
        assert!(!view.running);
        assert_eq!(view.remaining_seconds, 25 * 60);
    }

    #[test]
    fn durations_are_clamped_and_reset_the_round() {
        let mut clock = Clock::new(25, 5);
        clock.start(0);
        clock.set_durations(0, 999);
        let view = clock.view(0);
        assert_eq!(view.work_minutes, 1);
        assert_eq!(view.break_minutes, 60);
        assert_eq!(view.remaining_seconds, 60);
        assert!(!view.running);
    }

    #[test]
    fn completion_is_reported_once_per_round() {
        let mut clock = Clock::new(1, 1);
        clock.start(0);
        assert_eq!(clock.take_completed(MINUTE), Some(Phase::Work));
        assert_eq!(clock.take_completed(MINUTE + 1), None);
        clock.start(MINUTE + 2);
        assert_eq!(clock.take_completed(2 * MINUTE + 2), Some(Phase::Break));
    }
}
