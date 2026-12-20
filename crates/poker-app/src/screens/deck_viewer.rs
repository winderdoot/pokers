use std::rc::Rc;

use slint::{Model, ModelRc, VecModel};

use crate::models::card::build_full_deck;
use crate::{AppWindow, CardData};

/// Coordinates interactions on the Deck Viewer screen (`ui/deck_viewer.slint`).
pub struct DeckViewerController {
    deck_model: Rc<VecModel<CardData>>,
}

impl Default for DeckViewerController {
    fn default() -> Self {
        Self::new()
    }
}

impl DeckViewerController {
    pub fn new() -> Self {
        Self {
            deck_model: Rc::new(VecModel::from(build_full_deck())),
        }
    }

    pub fn toggle_card(&self, index: usize) {
        if let Some(mut card) = self.deck_model.row_data(index) {
            card.face_up = !card.face_up;
            self.deck_model.set_row_data(index, card);
        }
    }

    pub fn set_all_face_up(&self, face_up: bool) {
        for idx in 0..self.deck_model.row_count() {
            if let Some(mut card) = self.deck_model.row_data(idx)
                && card.face_up != face_up
            {
                card.face_up = face_up;
                self.deck_model.set_row_data(idx, card);
            }
        }
    }

    pub fn bind(self, ui: &AppWindow) {
        ui.set_deck_cards(ModelRc::from(self.deck_model.clone()));

        let controller = Rc::new(self);

        {
            let controller = controller.clone();
            ui.on_toggle_deck_card(move |idx| {
                controller.toggle_card(idx as usize);
            });
        }

        {
            ui.on_set_all_deck_cards(move |face_up| {
                controller.set_all_face_up(face_up);
            });
        }
    }
}
