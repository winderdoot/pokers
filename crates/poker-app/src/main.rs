mod animations;
mod models;
mod screens;

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;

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

    TableSetupController::new(roster.clone()).bind(&ui);
    ActiveTableController::new(roster, options).bind(&ui);
    DeckViewerController::new().bind(&ui);
    AnimationViewerController::new().bind(&ui);

    ui.run()
}
