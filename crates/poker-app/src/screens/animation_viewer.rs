use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::animations::{self, CardAnimation};
use crate::audio::SoundEngine;
use crate::{AnimatedCardData, AnimationItem, AppWindow};

const FRAME_INTERVAL_MS: u64 = 16;

struct PlaybackState {
    selected_index: usize,
    started_at: Option<Instant>,
    next_cue_index: usize,
    timer: Timer,
}

/// Coordinates the Animation Viewer screen (`ui/animation_viewer.slint`) and drives
/// reusable `CardAnimation` implementations at ~60 FPS.
pub struct AnimationViewerController {
    catalog: Rc<Vec<Box<dyn CardAnimation>>>,
    card_model: Rc<VecModel<AnimatedCardData>>,
    playback: Rc<RefCell<PlaybackState>>,
    sound: Rc<SoundEngine>,
}

impl Default for AnimationViewerController {
    fn default() -> Self {
        Self::new(Rc::new(SoundEngine::noop()))
    }
}

impl AnimationViewerController {
    pub fn new(sound: Rc<SoundEngine>) -> Self {
        let catalog = animations::catalog();
        let initial_cards = catalog
            .first()
            .map(|anim| animations::sample_frame(anim.as_ref(), 0.0))
            .unwrap_or_default();

        Self {
            catalog: Rc::new(catalog),
            card_model: Rc::new(VecModel::from(initial_cards)),
            playback: Rc::new(RefCell::new(PlaybackState {
                selected_index: 0,
                started_at: None,
                next_cue_index: 0,
                timer: Timer::default(),
            })),
            sound,
        }
    }

    fn animation_items(&self) -> ModelRc<AnimationItem> {
        let items: Vec<AnimationItem> = self
            .catalog
            .iter()
            .map(|anim| AnimationItem {
                id: SharedString::from(anim.id()),
                name: SharedString::from(anim.name()),
                description: SharedString::from(anim.description()),
            })
            .collect();
        ModelRc::new(VecModel::from(items))
    }

    fn apply_frame(
        card_model: &VecModel<AnimatedCardData>,
        animation: &dyn CardAnimation,
        elapsed_secs: f32,
    ) {
        let frame = animations::sample_frame(animation, elapsed_secs);
        if card_model.row_count() == frame.len() {
            for (idx, card) in frame.into_iter().enumerate() {
                card_model.set_row_data(idx, card);
            }
        } else {
            card_model.set_vec(frame);
        }
    }

    fn start_playback(
        catalog: Rc<Vec<Box<dyn CardAnimation>>>,
        card_model: Rc<VecModel<AnimatedCardData>>,
        playback: Rc<RefCell<PlaybackState>>,
        sound: Rc<SoundEngine>,
        ui: &AppWindow,
    ) {
        let selected_index = playback.borrow().selected_index;
        let Some(anim) = catalog.get(selected_index) else {
            return;
        };

        let cues = anim.sound_cues();
        let mut next_cue_index = 0;
        while next_cue_index < cues.len() && cues[next_cue_index].0 <= 0.0 {
            sound.play(cues[next_cue_index].1);
            next_cue_index += 1;
        }

        Self::apply_frame(&card_model, anim.as_ref(), 0.0);
        ui.set_animation_playing(true);
        ui.set_animation_progress(0.0);

        let started_at = Instant::now();
        {
            let mut pb = playback.borrow_mut();
            pb.timer.stop();
            pb.started_at = Some(started_at);
            pb.next_cue_index = next_cue_index;
        }

        let ui_weak = ui.as_weak();
        let catalog_tick = catalog.clone();
        let card_model_tick = card_model.clone();
        let playback_tick = playback.clone();
        let sound_tick = sound;

        playback.borrow().timer.start(
            TimerMode::Repeated,
            Duration::from_millis(FRAME_INTERVAL_MS),
            move || {
                let Some(ui) = ui_weak.upgrade() else {
                    playback_tick.borrow().timer.stop();
                    return;
                };

                let (selected_index, elapsed, mut next_cue_idx) = {
                    let pb = playback_tick.borrow();
                    let elapsed = pb
                        .started_at
                        .map(|t| t.elapsed().as_secs_f32())
                        .unwrap_or(0.0);
                    (pb.selected_index, elapsed, pb.next_cue_index)
                };

                let Some(anim) = catalog_tick.get(selected_index) else {
                    playback_tick.borrow().timer.stop();
                    return;
                };

                let cues = anim.sound_cues();
                while next_cue_idx < cues.len() && elapsed >= cues[next_cue_idx].0 {
                    sound_tick.play(cues[next_cue_idx].1);
                    next_cue_idx += 1;
                }
                playback_tick.borrow_mut().next_cue_index = next_cue_idx;

                let duration = anim.duration_secs().max(0.001);
                let progress = (elapsed / duration).clamp(0.0, 1.0);
                Self::apply_frame(&card_model_tick, anim.as_ref(), elapsed.min(duration));
                ui.set_animation_progress(progress);

                if elapsed >= duration {
                    let mut pb = playback_tick.borrow_mut();
                    pb.timer.stop();
                    pb.started_at = None;
                    pb.next_cue_index = 0;
                    ui.set_animation_playing(false);
                }
            },
        );
    }

    fn stop_and_reset(
        catalog: &[Box<dyn CardAnimation>],
        card_model: &VecModel<AnimatedCardData>,
        playback: &RefCell<PlaybackState>,
        ui: &AppWindow,
    ) {
        let selected_index = {
            let mut pb = playback.borrow_mut();
            pb.timer.stop();
            pb.started_at = None;
            pb.selected_index
        };

        if let Some(anim) = catalog.get(selected_index) {
            Self::apply_frame(card_model, anim.as_ref(), 0.0);
        }
        ui.set_animation_playing(false);
        ui.set_animation_progress(0.0);
    }

    pub fn bind(self, ui: &AppWindow) {
        ui.set_animations(self.animation_items());
        ui.set_animated_cards(ModelRc::from(self.card_model.clone()));
        ui.set_selected_animation_index(0);
        ui.set_animation_playing(false);
        ui.set_animation_progress(0.0);

        // Select animation (updates selection & plays immediately)
        {
            let ui_weak = ui.as_weak();
            let catalog = self.catalog.clone();
            let card_model = self.card_model.clone();
            let playback = self.playback.clone();
            let sound = self.sound.clone();
            ui.on_select_animation(move |idx| {
                let idx_usize = idx as usize;
                if idx_usize >= catalog.len() {
                    return;
                }
                playback.borrow_mut().selected_index = idx_usize;
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_selected_animation_index(idx);
                    Self::start_playback(
                        catalog.clone(),
                        card_model.clone(),
                        playback.clone(),
                        sound.clone(),
                        &ui,
                    );
                }
            });
        }

        // Play / Replay current animation
        {
            let ui_weak = ui.as_weak();
            let catalog = self.catalog.clone();
            let card_model = self.card_model.clone();
            let playback = self.playback.clone();
            let sound = self.sound.clone();
            ui.on_play_animation(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    Self::start_playback(
                        catalog.clone(),
                        card_model.clone(),
                        playback.clone(),
                        sound.clone(),
                        &ui,
                    );
                }
            });
        }

        // Reset animation to frame 0
        {
            let ui_weak = ui.as_weak();
            let catalog = self.catalog;
            let card_model = self.card_model;
            let playback = self.playback;
            ui.on_reset_animation(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    Self::stop_and_reset(&catalog, &card_model, &playback, &ui);
                }
            });
        }
    }
}
