//! Lightweight multi-stage animation timeline supporting timed and click-gated steps.

/// Controls how a [`Stage`] progresses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StageMode {
    /// Plays for `duration_secs` and auto-advances when finished.
    /// If `skippable` is true, a user click immediately skips this single stage.
    Timed { duration_secs: f32, skippable: bool },
    /// Pauses indefinitely until the user clicks to advance.
    WaitForClick,
}

/// A single step in a [`StageTimeline`].
#[derive(Debug, Clone, PartialEq)]
pub struct Stage<T> {
    pub payload: T,
    pub mode: StageMode,
}

impl<T> Stage<T> {
    pub fn timed(payload: T, duration_secs: f32) -> Self {
        Self {
            payload,
            mode: StageMode::Timed {
                duration_secs: duration_secs.max(0.001),
                skippable: true,
            },
        }
    }

    pub fn wait_for_click(payload: T) -> Self {
        Self {
            payload,
            mode: StageMode::WaitForClick,
        }
    }
}

/// Deterministic, step-driven sequencer for multi-stage UI animations.
#[derive(Debug, Clone)]
pub struct StageTimeline<T> {
    stages: Vec<Stage<T>>,
    current_idx: usize,
    stage_elapsed: f32,
}

impl<T> Default for StageTimeline<T> {
    fn default() -> Self {
        Self {
            stages: Vec::new(),
            current_idx: 0,
            stage_elapsed: 0.0,
        }
    }
}

impl<T> StageTimeline<T> {
    pub fn from_stages(stages: Vec<Stage<T>>) -> Self {
        Self {
            stages,
            current_idx: 0,
            stage_elapsed: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.stages.clear();
        self.current_idx = 0;
        self.stage_elapsed = 0.0;
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    pub fn is_finished(&self) -> bool {
        !self.stages.is_empty() && self.current_idx >= self.stages.len()
    }

    pub fn is_waiting_for_click(&self) -> bool {
        matches!(
            self.stages.get(self.current_idx).map(|s| s.mode),
            Some(StageMode::WaitForClick)
        )
    }

    pub fn is_animating(&self) -> bool {
        matches!(
            self.stages.get(self.current_idx).map(|s| s.mode),
            Some(StageMode::Timed { .. })
        )
    }

    pub fn can_advance_on_click(&self) -> bool {
        matches!(
            self.stages.get(self.current_idx).map(|s| s.mode),
            Some(StageMode::WaitForClick) | Some(StageMode::Timed { skippable: true, .. })
        )
    }

    pub fn stage_index(&self) -> usize {
        self.current_idx
    }

    /// Returns the active stage payload and its normalized progress (`0.0..=1.0`).
    pub fn current(&self) -> Option<(&T, f32)> {
        let stage = self.stages.get(self.current_idx)?;
        let progress = match stage.mode {
            StageMode::Timed { duration_secs, .. } => {
                (self.stage_elapsed / duration_secs.max(0.001)).clamp(0.0, 1.0)
            }
            StageMode::WaitForClick => 0.0,
        };
        Some((&stage.payload, progress))
    }

    /// Returns all stages that have already completed.
    pub fn completed_stages(&self) -> &[Stage<T>] {
        let end = self.current_idx.min(self.stages.len());
        &self.stages[..end]
    }

    /// Advances the active timed stage by `dt_secs`.
    ///
    /// Returns `true` if a timed stage is still actively animating after this tick.
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        if dt_secs <= 0.0 {
            return self.is_animating();
        }
        let Some(stage) = self.stages.get(self.current_idx) else {
            return false;
        };
        let StageMode::Timed { duration_secs, .. } = stage.mode else {
            return false;
        };

        self.stage_elapsed += dt_secs;
        if self.stage_elapsed >= duration_secs {
            self.current_idx += 1;
            self.stage_elapsed = 0.0;
        }
        self.is_animating()
    }

    /// Advances out of a `WaitForClick` stage or skips a single skippable `Timed` stage.
    ///
    /// Returns `true` if the timeline moved to the next stage.
    pub fn advance_on_click(&mut self) -> bool {
        if !self.can_advance_on_click() {
            return false;
        }
        self.current_idx += 1;
        self.stage_elapsed = 0.0;
        true
    }

    /// Replaces all stages *after* the currently active stage while preserving
    /// completed stages and the current stage's progress.
    pub fn replace_upcoming_stages(&mut self, upcoming: Vec<Stage<T>>) {
        if self.current_idx >= self.stages.len() {
            return;
        }
        self.stages.truncate(self.current_idx + 1);
        self.stages.extend(upcoming);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_and_click_gated_stages_progress_cleanly() {
        let mut tl = StageTimeline::from_stages(vec![
            Stage::timed("move", 0.5),
            Stage::wait_for_click("prompt"),
            Stage::timed("reveal_1", 2.0),
            Stage::timed("reveal_2", 2.0),
        ]);

        assert!(tl.is_animating());
        assert_eq!(tl.current(), Some((&"move", 0.0)));

        // Halfway through move
        assert!(tl.tick(0.25));
        assert_eq!(tl.current(), Some((&"move", 0.5)));

        // Finish move -> lands on WaitForClick and stops animating
        assert!(!tl.tick(0.30));
        assert!(tl.is_waiting_for_click());
        assert_eq!(tl.current(), Some((&"prompt", 0.0)));

        // Ticking while waiting does nothing
        assert!(!tl.tick(5.0));
        assert_eq!(tl.current(), Some((&"prompt", 0.0)));

        // Click advances into reveal_1
        assert!(tl.advance_on_click());
        assert!(tl.is_animating());
        assert_eq!(tl.current(), Some((&"reveal_1", 0.0)));

        // Click mid-way through reveal_1 skips only reveal_1 -> lands on reveal_2
        assert!(tl.tick(0.5));
        assert!(tl.advance_on_click());
        assert_eq!(tl.current(), Some((&"reveal_2", 0.0)));
        assert_eq!(tl.completed_stages().len(), 3);

        // Complete reveal_2 -> finished
        assert!(!tl.tick(2.1));
        assert!(tl.is_finished());
        assert_eq!(tl.current(), None);
        assert!(!tl.advance_on_click());
    }
}
