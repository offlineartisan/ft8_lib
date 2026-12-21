//! Minimal GEDK inspection view for `ft8_lib_gedk`.

use gedk::prelude::*;

pub struct Ft8ModemView {
    pub protocol: String,
    pub candidates_found: usize,
    pub messages_decoded: usize,
}

impl Default for Ft8ModemView {
    fn default() -> Self {
        Self {
            protocol: "FT8".to_string(),
            candidates_found: 140,
            messages_decoded: 50,
        }
    }
}

impl Render for Ft8ModemView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(format!(
            "ft8_lib {} · {} candidates · {} decoded",
            self.protocol, self.candidates_found, self.messages_decoded
        ))
    }
}
