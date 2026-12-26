mod animations;
mod audio;
mod models;
mod screens;

use std::cell::RefCell;
use std::rc::Rc;

use poker_engine::Bot;
use slint::ComponentHandle;

use crate::audio::{SoundCue, SoundEngine};
use crate::models::options::GameOptions;
use crate::models::seat::SeatRoster;
use crate::screens::active_table::ActiveTableController;
use crate::screens::animation_viewer::AnimationViewerController;
use crate::screens::deck_viewer::DeckViewerController;
use crate::screens::simulation::SimulationController;
use crate::screens::table_setup::TableSetupController;

slint::include_modules!();

/// Plug-in factory allowing external repositories (e.g. a private bot repo) to inject
/// custom [`Bot`] implementations into the Simulation Lab GUI without modifying `poker-app`.
#[derive(Clone, Copy)]
pub struct ExternalBotFactory {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub build: fn() -> Box<dyn Bot>,
}

/// Launches the Slint desktop application with optional externally supplied bots registered
/// in the Simulation Lab.
pub fn run_app(extra_bots: Vec<ExternalBotFactory>) -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let roster = Rc::new(RefCell::new(SeatRoster::default_two_player()));
    let options = Rc::new(RefCell::new(GameOptions::default()));
    let initial_sound = options.borrow().sound_volume;
    // Decode and slice all configured sound assets once at app launch.
    let sound = Rc::new(SoundEngine::new(
        initial_sound.volume(),
        initial_sound.is_muted(),
    ));

    {
        let sound = sound.clone();
        ui.global::<UiAudio>().on_button_clicked(move || {
            sound.play(SoundCue::UiButtonClick);
        });
    }

    TableSetupController::new(roster.clone()).bind(&ui);
    ActiveTableController::new(roster, options, sound.clone()).bind(&ui);
    DeckViewerController::new(sound.clone()).bind(&ui);
    AnimationViewerController::new(sound).bind(&ui);
    SimulationController::new(extra_bots).bind(&ui);

    ui.run()
}
