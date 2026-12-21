use std::cell::RefCell;
use std::rc::Rc;

use poker_bots::{FreeModelEntry, LlmPersona, default_free_models, fetch_free_models};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::models::seat::{SeatRole, SeatRoster};
use crate::{AppWindow, FreeModelItem};

fn models_to_slint(models: &[FreeModelEntry]) -> ModelRc<FreeModelItem> {
    let items: Vec<FreeModelItem> = models
        .iter()
        .map(|m| FreeModelItem {
            id: SharedString::from(m.id.as_str()),
            label: SharedString::from(m.display_name.as_str()),
            tier: SharedString::from(m.tier.badge()),
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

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
        ui.set_free_models(models_to_slint(&default_free_models()));

        // Auto-fetch live `:free` models from OpenRouter on startup so retired slugs don't linger.
        spawn_free_model_refresh(ui.as_weak());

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

        // Select Seat (opens popover and populates edit-name & edit-llm-model)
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
                    ui.set_edit_llm_model(SharedString::from(seat.llm_model_id.as_str()));
                }
            });
        }

        // Assign Seat Role & Name
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            ui.on_assign_seat(move |idx, role, name| {
                let mut roster_mut = roster.borrow_mut();
                let parsed_role = SeatRole::from_slint_str(role.as_str());
                if let Some(final_name) =
                    roster_mut.assign_seat(idx as usize, parsed_role, name.as_str())
                    && let Some(ui) = ui_weak.upgrade()
                {
                    ui.set_edit_name(SharedString::from(final_name.as_str()));
                    if let Some(seat) = roster_mut.seat(idx as usize) {
                        ui.set_edit_llm_model(SharedString::from(seat.llm_model_id.as_str()));
                    }
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }

        // Configure Seat LLM Model & Persona
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster;
            ui.on_set_seat_llm_config(move |idx, model_id, persona_str| {
                let mut roster_mut = roster.borrow_mut();
                let persona = LlmPersona::from_str_id(persona_str.as_str());
                if roster_mut.set_seat_llm_config(idx as usize, model_id.as_str(), persona)
                    && let Some(ui) = ui_weak.upgrade()
                {
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }

        // Refresh live `:free` models from OpenRouter on a background thread
        {
            let ui_weak = ui.as_weak();
            ui.on_refresh_free_models(move || {
                spawn_free_model_refresh(ui_weak.clone());
            });
        }
    }
}

fn spawn_free_model_refresh(ui_weak: slint::Weak<AppWindow>) {
    if let Some(ui) = ui_weak.upgrade() {
        ui.set_free_models_status(SharedString::from("Fetching live :free models..."));
    }
    std::thread::spawn(move || {
        let result = fetch_free_models();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui_weak.upgrade() {
                match result {
                    Ok(models) => {
                        let count = models.len();
                        ui.set_free_models(models_to_slint(&models));
                        ui.set_free_models_status(SharedString::from(format!(
                            "Loaded {count} live :free models"
                        )));
                    }
                    Err(err) => {
                        ui.set_free_models_status(SharedString::from(format!(
                            "Offline/fallback ({err})"
                        )));
                    }
                }
            }
        });
    });
}
