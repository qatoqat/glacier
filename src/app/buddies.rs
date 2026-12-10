//! The Disney Friends page API answered natively, for the buddy panel in glacier's UI.

use super::App;
use crate::friends::Call;

impl App {
    /// Makes the calls `friends` answered with.
    pub(super) fn game_calls(&mut self, calls: Vec<Call>) {
        for (name, args) in calls {
            self.game_call(name, args);
        }
    }
}
