mod animations;
mod audio;
mod models;
mod screens;

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;

use crate::audio::{SoundCue, SoundEngine};
use crate::models::options::GameOptions;
use crate::models::seat::SeatRoster;
use crate::screens::active_table::ActiveTableController;
use crate::screens::animation_viewer::AnimationViewerController;
use crate::screens::deck_viewer::DeckViewerController;
use crate::screens::table_setup::TableSetupController;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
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

    ui.run()
}
