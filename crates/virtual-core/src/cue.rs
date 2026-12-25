//! Cue lists: the prepared order of a show, and the runner that steps through
//! it. Pure data and arithmetic. The runner decides *when* a cue fires; what a
//! cue does is carried out by the app through its journaled command paths.
//!
//! Timing rule: the runner only sees the seconds and beats it is given, so the
//! same presses at the same times always fire the same cues at the same times,
//! whatever the frame rate.

use serde::{Deserialize, Serialize};

use crate::{Quantization, TempoClock};

pub const MAX_CUES: usize = 500;
pub const MAX_CUE_ACTIONS: usize = 16;
/// Longest fade or automatic follow, in seconds.
pub const MAX_CUE_SECONDS: f32 = 3600.0;
/// A second Go this soon after the first is taken as a bounced button.
pub const GO_GUARD: f64 = 0.25;

/// The operator's cue controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueControl {
    Go,
    /// Move the standby cue without firing anything.
    Next,
    Previous,
    /// Freeze waits, follows and fades; again to resume.
    Hold,
    /// Drop what is waiting or fading. What has happened stays.
    Cancel,
}

impl CueControl {
    pub const ALL: [Self; 5] = [
        Self::Go,
        Self::Next,
        Self::Previous,
        Self::Hold,
        Self::Cancel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Go => "Go",
            Self::Next => "Next",
            Self::Previous => "Previous",
            Self::Hold => "Hold",
            Self::Cancel => "Cancel",
        }
    }

    /// Stable name for OSC addresses and journal paths.
    pub fn id(self) -> &'static str {
        match self {
            Self::Go => "go",
            Self::Next => "next",
            Self::Previous => "previous",
            Self::Hold => "hold",
            Self::Cancel => "cancel",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|control| control.id() == id)
    }
}

/// One thing a cue does. All of a cue's actions happen together.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "do")]
pub enum CueAction {
    LaunchClip {
        deck: u8,
        slot: u8,
    },
    LaunchScene {
        slot: u8,
    },
    /// Put a saved generator look on a deck.
    GeneratorLook {
        deck: u8,
        id: u64,
    },
    /// Recall a mix snapshot over the cue's fade time.
    Snapshot {
        id: u64,
    },
    Blackout {
        on: bool,
    },
    Freeze {
        on: bool,
    },
    Tempo {
        bpm: f64,
    },
    /// Give the decks to the timeline and play it, from a frame or from where
    /// it stands.
    TimelinePlay {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<u64>,
    },
    /// Stop the timeline and give the decks back.
    TimelineStop,
}

impl CueAction {
    fn valid(&self) -> bool {
        match self {
            Self::LaunchClip { deck, slot } => *deck < 4 && *slot < 8,
            Self::LaunchScene { slot } => *slot < 8,
            Self::GeneratorLook { deck, id } => *deck < 4 && *id > 0,
            Self::Snapshot { id } => *id > 0,
            Self::Tempo { bpm } => bpm.is_finite() && (20.0..=400.0).contains(bpm),
            _ => true,
        }
    }
}

/// When a cue fires once it has been called.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueStart {
    #[default]
    Immediate,
    Beat,
    Bar,
}

impl CueStart {
    pub const ALL: [Self; 3] = [Self::Immediate, Self::Beat, Self::Bar];

    pub fn label(self) -> &'static str {
        match self {
            Self::Immediate => "At once",
            Self::Beat => "On the beat",
            Self::Bar => "On the bar",
        }
    }

    fn quantization(self) -> Quantization {
        match self {
            Self::Immediate => Quantization::Immediate,
            Self::Beat => Quantization::Beat,
            Self::Bar => Quantization::Bar,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub id: u64,
    /// What the operator calls it: "12", "12.5", "A3".
    pub number: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub start: CueStart,
    /// Seconds a snapshot takes to arrive.
    #[serde(default)]
    pub fade: f32,
    /// Call the next cue by itself, this many seconds after this one fires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<f32>,
    /// Also fire when the armed timeline plays through this frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_frame: Option<u64>,
    #[serde(default)]
    pub actions: Vec<CueAction>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CueList {
    pub cues: Vec<Cue>,
}

impl CueList {
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    pub fn get(&self, id: u64) -> Option<&Cue> {
        self.cues.iter().find(|cue| cue.id == id)
    }

    pub fn position(&self, id: u64) -> Option<usize> {
        self.cues.iter().position(|cue| cue.id == id)
    }

    /// The nearest enabled cue after (or before) a position in the list.
    fn step(&self, from: Option<usize>, forward: bool) -> Option<u64> {
        let enabled = |cue: &&Cue| cue.enabled;
        match (from, forward) {
            (None, true) => self.cues.iter().find(enabled),
            (None, false) => self.cues.iter().rfind(enabled),
            (Some(at), true) => self.cues.iter().skip(at + 1).find(enabled),
            (Some(at), false) => self.cues[..at.min(self.cues.len())].iter().rfind(enabled),
        }
        .map(|cue| cue.id)
    }

    /// Add an empty cue after `after`, or at the end. Numbered between its
    /// neighbours, so no other cue is renumbered.
    pub fn insert(&mut self, after: Option<u64>) -> Option<u64> {
        if self.cues.len() >= MAX_CUES {
            return None;
        }
        let at = after
            .and_then(|id| self.position(id))
            .map_or(self.cues.len(), |at| at + 1);
        let id = self.fresh_id();
        let number = self.number_at(at);
        self.cues.insert(
            at,
            Cue {
                id,
                number,
                name: "New cue".into(),
                notes: String::new(),
                enabled: true,
                start: CueStart::Immediate,
                fade: 0.0,
                follow: None,
                at_frame: None,
                actions: Vec::new(),
            },
        );
        Some(id)
    }

    pub fn duplicate(&mut self, id: u64) -> Option<u64> {
        let source = self.get(id)?.clone();
        let copy = self.insert(Some(id))?;
        let cue = self.cues.iter_mut().find(|cue| cue.id == copy)?;
        *cue = Cue {
            id: copy,
            number: std::mem::take(&mut cue.number),
            ..source
        };
        Some(copy)
    }

    fn fresh_id(&self) -> u64 {
        self.cues.iter().map(|cue| cue.id).max().unwrap_or(0) + 1
    }

    fn number_at(&self, at: usize) -> String {
        let value = |index: usize| self.cues.get(index)?.number.parse::<f64>().ok();
        let before = at.checked_sub(1).and_then(value).unwrap_or(0.0);
        let after = value(at).filter(|after| *after > before);
        let whole = before.floor() + 1.0;
        let number = match after {
            Some(after) if whole >= after => (before + after) / 2.0,
            _ => whole,
        };
        let text = format!("{number:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let seconds = |value: f32| value.is_finite() && (0.0..=MAX_CUE_SECONDS).contains(&value);
        if self.cues.len() > MAX_CUES {
            return Err("the cue list is too long");
        }
        let mut ids = std::collections::BTreeSet::new();
        for cue in &self.cues {
            if cue.id == 0 || !ids.insert(cue.id) {
                return Err("cue ids are invalid");
            }
            if cue.number.len() > 16 || cue.name.len() > 256 || cue.notes.len() > 4096 {
                return Err("a cue's text is too long");
            }
            if !seconds(cue.fade) || cue.follow.is_some_and(|follow| !seconds(follow)) {
                return Err("a cue's timing is invalid");
            }
            if cue.actions.len() > MAX_CUE_ACTIONS || !cue.actions.iter().all(CueAction::valid) {
                return Err("a cue's actions are invalid");
            }
        }
        Ok(())
    }
}

/// A cue that has been called and waits for its beat or bar.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Waiting {
    cue: u64,
    start: CueStart,
    beat: f64,
}

/// What the runner is doing, for display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CueActivity {
    Idle,
    /// This cue fires on the coming beat or bar.
    Waiting(u64),
    /// The standby cue is called in this many seconds.
    Following(f64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CueRunner {
    standby: Option<u64>,
    /// The cue that fired last.
    current: Option<u64>,
    waiting: Option<Waiting>,
    /// Running time at which the standby cue is called.
    follow_at: Option<f64>,
    held: bool,
    /// Seconds spent running: it stops while held.
    running: f64,
    last_seconds: Option<f64>,
    last_go: Option<f64>,
}

impl CueRunner {
    /// The cue the next Go fires.
    pub fn standby(&self) -> Option<u64> {
        self.standby
    }

    pub fn current(&self) -> Option<u64> {
        self.current
    }

    pub fn held(&self) -> bool {
        self.held
    }

    pub fn activity(&self) -> CueActivity {
        if let Some(waiting) = self.waiting {
            CueActivity::Waiting(waiting.cue)
        } else if let Some(at) = self.follow_at {
            CueActivity::Following((at - self.running).max(0.0))
        } else {
            CueActivity::Idle
        }
    }

    /// Put a cue on standby.
    pub fn stand_by(&mut self, list: &CueList, id: u64) {
        if list.get(id).is_some_and(|cue| cue.enabled) {
            self.standby = Some(id);
        }
    }

    /// Keep the runner on cues that exist after the list was edited.
    pub fn settle(&mut self, list: &CueList) {
        let exists = |id: &u64| list.get(*id).is_some();
        self.current = self.current.filter(exists);
        self.waiting = self.waiting.filter(|waiting| exists(&waiting.cue));
        if self
            .standby
            .and_then(|id| list.get(id))
            .is_none_or(|cue| !cue.enabled)
        {
            // Never loop back to the top by itself once the list is done.
            let from = self
                .standby
                .and_then(|id| list.position(id))
                .or_else(|| self.current.and_then(|id| list.position(id)));
            self.standby = list.step(from, true);
        }
        if self.standby.is_none() {
            self.follow_at = None;
        }
    }

    pub fn control(
        &mut self,
        control: CueControl,
        list: &CueList,
        clock: TempoClock,
        seconds: f64,
    ) -> Result<(), &'static str> {
        match control {
            CueControl::Go => self.go(list, clock, seconds),
            CueControl::Next | CueControl::Previous => {
                let from = self.standby.and_then(|id| list.position(id));
                let forward = control == CueControl::Next;
                // Previous from the end of the list goes to its last cue.
                let to = if from.is_none() && forward && self.current.is_some() {
                    None
                } else {
                    list.step(from, forward)
                };
                self.standby = Some(to.ok_or(if forward {
                    "This is the last cue"
                } else {
                    "This is the first cue"
                })?);
                Ok(())
            }
            CueControl::Hold => {
                self.held = !self.held;
                if !self.held {
                    self.resync(clock, seconds);
                }
                Ok(())
            }
            CueControl::Cancel => {
                if let Some(waiting) = self.waiting.take() {
                    self.standby = Some(waiting.cue);
                }
                self.follow_at = None;
                self.held = false;
                Ok(())
            }
        }
    }

    /// Fire the standby cue, through its own beat or bar. While held it
    /// resumes instead.
    fn go(&mut self, list: &CueList, clock: TempoClock, seconds: f64) -> Result<(), &'static str> {
        if self
            .last_go
            .is_some_and(|last| (0.0..GO_GUARD).contains(&(seconds - last)))
        {
            return Err("Go pressed twice; the second press was ignored");
        }
        self.last_go = Some(seconds);
        if self.held {
            self.held = false;
            self.resync(clock, seconds);
            return Ok(());
        }
        if self.waiting.is_some() {
            return Err("A cue is waiting for its beat; Cancel drops it");
        }
        self.call(list, clock, seconds)
    }

    /// Call the standby cue. Every way of firing a cue but the timeline's own
    /// goes through here, so none of them can skip a cue's beat or bar.
    fn call(
        &mut self,
        list: &CueList,
        clock: TempoClock,
        seconds: f64,
    ) -> Result<(), &'static str> {
        let cue = self
            .standby
            .and_then(|id| list.get(id))
            .ok_or("No cue is standing by")?;
        self.waiting = Some(Waiting {
            cue: cue.id,
            start: cue.start,
            beat: clock.launch_beat(cue.start.quantization(), seconds),
        });
        self.follow_at = None;
        self.standby = list.step(list.position(cue.id), true);
        Ok(())
    }

    /// Aim a waiting cue at the next boundary from here: after a hold, or
    /// after the beat clock jumped to follow another device.
    pub fn resync(&mut self, clock: TempoClock, seconds: f64) {
        if let Some(waiting) = &mut self.waiting {
            waiting.beat = clock.launch_beat(waiting.start.quantization(), seconds);
        }
    }

    /// The cues that fire now, in order. `played` is the stretch of timeline
    /// that armed playback has just run through: `from..to`.
    pub fn tick(
        &mut self,
        list: &CueList,
        clock: TempoClock,
        seconds: f64,
        played: Option<(u64, u64)>,
    ) -> Vec<u64> {
        let elapsed = self
            .last_seconds
            .replace(seconds)
            .map_or(0.0, |last| (seconds - last).max(0.0));
        if self.held {
            return Vec::new();
        }
        self.running += elapsed;
        let mut fired = Vec::new();
        if let Some((from, to)) = played {
            for cue in &list.cues {
                if cue.enabled && cue.at_frame.is_some_and(|at| (from..to).contains(&at)) {
                    fired.push(cue.id);
                    self.fire(list, cue.id, self.running);
                    self.standby = list.step(list.position(cue.id), true);
                }
            }
        }
        // A chain of immediate follows runs through at once, but never more
        // than the whole list.
        for _ in 0..=list.cues.len() {
            if self.waiting.is_none() {
                let Some(at) = self.follow_at.filter(|at| self.running >= *at) else {
                    break;
                };
                if self.call(list, clock, seconds).is_err() {
                    self.follow_at = None;
                    break;
                }
                if let Some(waiting) = self
                    .waiting
                    .filter(|waiting| waiting.start == CueStart::Immediate)
                {
                    // Count from when it was due, not from when this redraw
                    // noticed, so follows do not drift.
                    self.waiting = None;
                    fired.push(waiting.cue);
                    self.fire(list, waiting.cue, at);
                    continue;
                }
            }
            let Some(waiting) = self
                .waiting
                .filter(|waiting| clock.beat_at(seconds) + 1e-9 >= waiting.beat)
            else {
                break;
            };
            self.waiting = None;
            fired.push(waiting.cue);
            self.fire(list, waiting.cue, self.running);
        }
        fired
    }

    fn fire(&mut self, list: &CueList, id: u64, at: f64) {
        self.current = Some(id);
        self.follow_at = list
            .get(id)
            .and_then(|cue| cue.follow)
            .map(|follow| at + f64::from(follow));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [u64; 0] = [];

    fn list(count: usize) -> CueList {
        let mut list = CueList::default();
        for _ in 0..count {
            list.insert(None).unwrap();
        }
        list
    }

    /// 120 bpm: a beat every half second, a bar every two.
    fn clock() -> TempoClock {
        TempoClock::new(120.0, 4)
    }

    struct Rig {
        list: CueList,
        runner: CueRunner,
        now: f64,
        step: f64,
        fired: Vec<(u64, f64)>,
    }

    impl Rig {
        fn new(list: CueList) -> Self {
            let mut runner = CueRunner::default();
            runner.settle(&list);
            Self {
                list,
                runner,
                now: 0.0,
                step: 1.0 / 60.0,
                fired: Vec::new(),
            }
        }

        fn press(&mut self, control: CueControl) -> Result<(), &'static str> {
            self.runner.control(control, &self.list, clock(), self.now)
        }

        fn run(&mut self, until: f64) {
            while self.now < until {
                self.now = (self.now + self.step).min(until);
                for id in self.runner.tick(&self.list, clock(), self.now, None) {
                    self.fired.push((id, self.now));
                }
            }
        }

        fn ids(&self) -> Vec<u64> {
            self.fired.iter().map(|(id, _)| *id).collect()
        }
    }

    #[test]
    fn go_walks_the_list_and_next_and_previous_only_move_the_standby() {
        let mut rig = Rig::new(list(4));
        rig.list.cues[2].enabled = false;
        assert_eq!(rig.runner.standby(), Some(1));
        rig.press(CueControl::Go).unwrap();
        rig.run(0.5);
        assert_eq!((rig.ids(), rig.runner.standby()), (vec![1], Some(2)));
        rig.press(CueControl::Next).unwrap();
        assert_eq!(rig.runner.standby(), Some(4), "the disabled cue is skipped");
        assert!(rig.press(CueControl::Next).is_err());
        rig.press(CueControl::Previous).unwrap();
        rig.press(CueControl::Previous).unwrap();
        assert!(rig.press(CueControl::Previous).is_err());
        rig.run(1.0);
        assert_eq!(rig.ids(), [1], "moving the standby fires nothing");
        rig.press(CueControl::Next).unwrap();
        rig.press(CueControl::Go).unwrap();
        rig.run(1.5);
        rig.press(CueControl::Go).unwrap();
        rig.run(2.0);
        assert_eq!(rig.ids(), [1, 2, 4]);
        // The end of the list is the end: it does not start again.
        assert_eq!(rig.runner.standby(), None);
        assert!(rig.press(CueControl::Go).is_err());
        assert!(rig.press(CueControl::Next).is_err());
        rig.press(CueControl::Previous).unwrap();
        assert_eq!(rig.runner.standby(), Some(4));
    }

    #[test]
    fn no_way_of_calling_a_cue_skips_its_bar() {
        let mut cues = list(3);
        for cue in &mut cues.cues {
            cue.start = CueStart::Bar;
        }
        let mut rig = Rig::new(cues);
        rig.run(0.6);
        rig.press(CueControl::Go).unwrap();
        assert_eq!(rig.runner.activity(), CueActivity::Waiting(1));
        rig.run(1.0);
        // Impatience does not help, and neither does stepping past.
        assert!(rig.press(CueControl::Go).is_err());
        rig.press(CueControl::Next).unwrap();
        rig.run(1.4);
        assert!(rig.press(CueControl::Go).is_err());
        rig.run(3.0);
        assert_eq!(rig.fired.len(), 1);
        assert!((rig.fired[0].1 - 2.0).abs() < 0.02, "{:?}", rig.fired);
        // The cue stepped to waits for its own bar.
        rig.press(CueControl::Go).unwrap();
        rig.run(5.0);
        assert_eq!(rig.ids(), [1, 3]);
        assert!((rig.fired[1].1 - 4.0).abs() < 0.02, "{:?}", rig.fired);
    }

    #[test]
    fn hold_stops_waits_and_follows_and_cancel_puts_the_cue_back() {
        let mut cues = list(3);
        cues.cues[0].follow = Some(2.0);
        cues.cues[2].start = CueStart::Bar;
        let mut rig = Rig::new(cues);
        rig.press(CueControl::Go).unwrap();
        rig.run(1.0);
        assert_eq!(rig.ids(), [1]);
        let CueActivity::Following(left) = rig.runner.activity() else {
            panic!("a follow is counting down");
        };
        assert!((left - 1.0).abs() < 0.05);
        rig.press(CueControl::Hold).unwrap();
        rig.run(10.0);
        assert_eq!(rig.ids(), [1]);
        // Go while held resumes; it does not fire the next cue early.
        rig.press(CueControl::Go).unwrap();
        rig.run(10.5);
        assert_eq!(rig.ids(), [1]);
        rig.run(11.1);
        assert_eq!(rig.ids(), [1, 2]);
        // Held across its bar, a waiting cue takes the next one.
        rig.press(CueControl::Go).unwrap();
        rig.press(CueControl::Hold).unwrap();
        rig.run(13.0);
        rig.press(CueControl::Hold).unwrap();
        rig.run(13.9);
        assert_eq!(rig.ids(), [1, 2]);
        rig.press(CueControl::Cancel).unwrap();
        assert_eq!(rig.runner.standby(), Some(3));
        rig.run(20.0);
        assert_eq!(rig.ids(), [1, 2], "a cancelled cue never fires");
        assert_eq!(rig.runner.activity(), CueActivity::Idle);
    }

    #[test]
    fn follows_do_not_drift_and_do_not_depend_on_the_frame_rate() {
        let mut cues = list(6);
        for cue in &mut cues.cues[..5] {
            cue.follow = Some(0.7);
        }
        cues.cues[2].follow = Some(0.0);
        cues.cues[4].start = CueStart::Beat;
        let run = |step: f64| {
            let mut rig = Rig::new(cues.clone());
            rig.step = step;
            rig.press(CueControl::Go).unwrap();
            rig.run(6.0);
            rig.fired
        };
        let (fast, slow) = (run(1.0 / 120.0), run(1.0 / 24.0));
        assert_eq!(fast.len(), 6);
        for ((id, at), (same, about)) in fast.iter().zip(&slow) {
            assert_eq!(id, same);
            assert!((at - about).abs() <= 1.5 / 24.0, "cue {id}: {at} {about}");
        }
        // Cue 3 calls cue 4 at the same moment; cue 5 waits for a beat.
        assert_eq!(fast[2].1, fast[3].1);
        assert!((fast[4].1 % 0.5).min(0.5 - fast[4].1 % 0.5) < 0.02);
        // And the same run again is the same run.
        assert_eq!(run(1.0 / 60.0), run(1.0 / 60.0));
    }

    #[test]
    fn a_bounced_go_is_ignored_and_a_jumped_clock_is_followed() {
        let mut cues = list(3);
        cues.cues[1].start = CueStart::Bar;
        let mut rig = Rig::new(cues);
        rig.press(CueControl::Go).unwrap();
        rig.run(0.1);
        assert!(rig.press(CueControl::Go).is_err());
        rig.run(0.5);
        assert_eq!(rig.ids(), [1]);
        rig.press(CueControl::Go).unwrap();
        // Joining another device's clock moves the beat far ahead: without a
        // resync the cue would fire at once.
        let mut jumped = clock();
        jumped.anchor_beat(1001.0, rig.now);
        rig.runner.resync(jumped, rig.now);
        assert_eq!(
            rig.runner.tick(&rig.list, jumped, rig.now + 0.1, None),
            NONE
        );
        assert_eq!(rig.runner.tick(&rig.list, jumped, rig.now + 1.6, None), [2]);
    }

    #[test]
    fn the_timeline_fires_its_cues_as_it_plays_through_them() {
        let mut cues = list(4);
        cues.cues[1].at_frame = Some(100);
        cues.cues[2].at_frame = Some(100);
        cues.cues[3].at_frame = Some(200);
        let mut runner = CueRunner::default();
        runner.settle(&cues);
        let mut at = 0.0;
        let mut tick = |runner: &mut CueRunner, played| {
            at += 0.02;
            runner.tick(&cues, clock(), at, played)
        };
        assert_eq!(tick(&mut runner, Some((90, 100))), NONE);
        assert_eq!(tick(&mut runner, Some((100, 101))), [2, 3]);
        assert_eq!(tick(&mut runner, Some((101, 102))), NONE);
        assert_eq!(runner.standby(), Some(4));
        runner
            .control(CueControl::Hold, &cues, clock(), 1.0)
            .unwrap();
        assert_eq!(tick(&mut runner, Some((199, 201))), NONE);
    }

    #[test]
    fn editing_the_list_keeps_numbers_order_and_a_valid_standby() {
        let mut cues = list(3);
        assert_eq!(cues.cues[2].number, "3");
        let between = cues.insert(Some(1)).unwrap();
        assert_eq!(cues.get(between).unwrap().number, "1.5");
        let again = cues.insert(Some(1)).unwrap();
        assert_eq!(cues.get(again).unwrap().number, "1.25");
        cues.cues[0].number = "A".into();
        cues.cues[0]
            .actions
            .push(CueAction::LaunchScene { slot: 3 });
        let copy = cues.duplicate(1).unwrap();
        assert_ne!(copy, 1);
        assert_eq!(cues.get(copy).unwrap().actions, cues.cues[0].actions);
        assert_eq!(cues.position(copy), Some(1));
        cues.validate().unwrap();

        let mut runner = CueRunner::default();
        runner.settle(&cues);
        runner.stand_by(&cues, copy);
        cues.cues.remove(1);
        runner.settle(&cues);
        assert_eq!(
            runner.standby(),
            Some(1),
            "the list starts over: nothing has fired"
        );
        runner.stand_by(&cues, 99);
        assert_eq!(runner.standby(), Some(1));
        cues.cues.clear();
        runner.settle(&cues);
        assert_eq!(runner.standby(), None);
    }

    #[test]
    fn a_list_round_trips_and_damaged_ones_are_refused() {
        let mut cues = list(2);
        cues.cues[0].actions = vec![
            CueAction::LaunchClip { deck: 1, slot: 7 },
            CueAction::Snapshot { id: 4 },
            CueAction::TimelinePlay { from: Some(90) },
            CueAction::TimelineStop,
        ];
        cues.cues[0].follow = Some(1.5);
        let json = serde_json::to_value(&cues).unwrap();
        assert!(json.is_array());
        assert_eq!(json[1]["actions"], serde_json::json!([]));
        assert_eq!(serde_json::from_value::<CueList>(json).unwrap(), cues);
        for damage in [
            |cues: &mut CueList| cues.cues[1].id = 1,
            |cues: &mut CueList| cues.cues[0].id = 0,
            |cues: &mut CueList| cues.cues[0].fade = f32::NAN,
            |cues: &mut CueList| cues.cues[0].follow = Some(-1.0),
            |cues: &mut CueList| cues.cues[0].name = "x".repeat(300),
            |cues: &mut CueList| cues.cues[0].actions[0] = CueAction::LaunchScene { slot: 8 },
            |cues: &mut CueList| cues.cues[0].actions[0] = CueAction::Tempo { bpm: 0.0 },
        ] {
            let mut broken = cues.clone();
            damage(&mut broken);
            assert!(broken.validate().is_err());
        }
    }
}
