use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use crate::AppWindow;
use crate::models::seat::{SeatRole, SeatRoster};

/// Coordinates interactions on the Interactive Table Setup screen (`ui/table_setup.slint`).
pub struct TableSetupController {
    roster: Rc<RefCell<SeatRoster>>,
}

impl TableSetupController {
    pub fn new(roster: Rc<RefCell<SeatRoster>>) -> Self {
        Self { roster }
    }

    pub fn bind(self, ui: &AppWindow) {
        self.roster.borrow().sync_to_ui(ui);

        // + Add Empty Seat
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            ui.on_add_seat(move || {
                let mut roster_mut = roster.borrow_mut();
                if roster_mut.add_empty_seat()
                    && let Some(ui) = ui_weak.upgrade()
                {
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }

        // Remove Seat
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            ui.on_remove_seat(move |idx| {
                let mut roster_mut = roster.borrow_mut();
                if roster_mut.remove_seat(idx as usize)
                    && let Some(ui) = ui_weak.upgrade()
                {
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }

        // Select Seat (opens popover and populates edit-name)
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            ui.on_select_seat(move |idx| {
                let roster_ref = roster.borrow();
                if let Some(seat) = roster_ref.seat(idx as usize)
                    && let Some(ui) = ui_weak.upgrade()
                {
                    ui.set_selected_seat_index(idx);
                    ui.set_edit_name(SharedString::from(seat.name.as_str()));
                }
            });
        }

        // Assign Seat Role & Name
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster;
            ui.on_assign_seat(move |idx, role, name| {
                let mut roster_mut = roster.borrow_mut();
                let parsed_role = SeatRole::from_slint_str(role.as_str());
                if let Some(final_name) =
                    roster_mut.assign_seat(idx as usize, parsed_role, name.as_str())
                    && let Some(ui) = ui_weak.upgrade()
                {
                    ui.set_edit_name(SharedString::from(final_name.as_str()));
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }
    }
}
