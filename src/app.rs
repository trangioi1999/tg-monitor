//! Platform-agnostic widget controller: pointer input → actions.
//! The platform shell feeds it logical coordinates and carries out the actions.
//! Keeping this pure makes the window behaviour unit-testable.

use crate::core::config::WindowMode;
use crate::core::state::ProviderId;
use crate::ui::scene::{Hit, Scene};

/// Movement (logical px) that turns a press into a drag.
pub const DRAG_THRESHOLD: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Hover state changed. Re-render.
    Redraw,
    /// Hand the drag over to the OS window manager (button still held).
    StartDrag,
    SetMode(WindowMode),
    ShowSettingsMenu,
    /// Run the setup action offered on this provider's row (Connect, Sign in, …).
    Setup(ProviderId),
}

#[derive(Debug, Clone, Copy)]
struct Press {
    hit: Option<Hit>,
    x: f32,
    y: f32,
}

#[derive(Debug)]
pub struct Controller {
    pub mode: WindowMode,
    pub hover: Option<Hit>,
    press: Option<Press>,
    cursor: (f32, f32),
}

impl Controller {
    pub fn new(mode: WindowMode) -> Controller {
        Controller {
            mode,
            hover: None,
            press: None,
            cursor: (-1.0, -1.0),
        }
    }

    pub fn pointer_moved(&mut self, x: f32, y: f32, scene: &Scene) -> Option<Action> {
        self.cursor = (x, y);
        if let Some(p) = self.press {
            let moved = ((x - p.x).powi(2) + (y - p.y).powi(2)).sqrt();
            if moved >= DRAG_THRESHOLD {
                // Any press can become a drag, even one that started on a button,
                // as long as it moved far enough.
                self.press = None;
                return Some(Action::StartDrag);
            }
            return None;
        }
        let hover = scene.hit_test(x, y);
        if hover != self.hover {
            self.hover = hover;
            return Some(Action::Redraw);
        }
        None
    }

    pub fn pointer_left(&mut self) -> Option<Action> {
        self.press = None;
        self.cursor = (-1.0, -1.0);
        self.hover.take().map(|_| Action::Redraw)
    }

    pub fn pointer_down(&mut self, scene: &Scene) {
        let (x, y) = self.cursor;
        self.press = Some(Press {
            hit: scene.hit_test(x, y),
            x,
            y,
        });
    }

    /// A release without a drag is a click. In compact mode, a click on the pill expands it.
    pub fn pointer_up(&mut self, scene: &Scene) -> Option<Action> {
        let press = self.press.take()?;
        let (x, y) = self.cursor;
        let hit = scene.hit_test(x, y);
        if hit != press.hit {
            return None;
        }
        match (hit, self.mode) {
            (Some(Hit::Settings), _) => Some(Action::ShowSettingsMenu),
            (Some(Hit::Minimize), _) => self.set_mode(WindowMode::Compact),
            (Some(Hit::Setup(id)), _) => Some(Action::Setup(id)),
            (Some(Hit::Expand), _) | (None, WindowMode::Compact) => self.set_mode(WindowMode::Expanded),
            (None, WindowMode::Expanded) => None,
        }
    }

    pub fn set_mode(&mut self, mode: WindowMode) -> Option<Action> {
        if mode == self.mode {
            return None;
        }
        self.mode = mode;
        // The hit regions are different in the new layout.
        self.hover = None;
        Some(Action::SetMode(mode))
    }

    /// The OS drag loop swallowed the release, so the press state is cleared.
    pub fn drag_finished(&mut self) {
        self.press = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Settings;
    use crate::core::state::Snapshot;
    use crate::ui::scene::{ApproxMeasure, build};
    use crate::ui::view::ViewModel;

    fn scenes() -> (Scene, Scene) {
        let s = Settings::default();
        let vm = ViewModel::build(
            &Snapshot::empty(crate::core::scheduler::initial_statuses(&s)),
            &s,
            std::time::SystemTime::now(),
            0,
        );
        (
            build(WindowMode::Expanded, &vm, None, &ApproxMeasure),
            build(WindowMode::Compact, &vm, None, &ApproxMeasure),
        )
    }

    fn click(c: &mut Controller, scene: &Scene, x: f32, y: f32) -> Option<Action> {
        c.pointer_moved(x, y, scene);
        c.pointer_down(scene);
        c.pointer_up(scene)
    }

    #[test]
    fn minimize_then_expand_round_trip() {
        let (exp, comp) = scenes();
        let mut c = Controller::new(WindowMode::Expanded);
        assert_eq!(
            click(&mut c, &exp, exp.width - 21.0, 18.0),
            Some(Action::SetMode(WindowMode::Compact))
        );
        assert_eq!(c.mode, WindowMode::Compact);
        // Clicking anywhere on the pill expands it ("click to expand").
        assert_eq!(
            click(&mut c, &comp, 20.0, 16.0),
            Some(Action::SetMode(WindowMode::Expanded))
        );
        assert_eq!(c.mode, WindowMode::Expanded);
    }

    #[test]
    fn buttons() {
        let (exp, _) = scenes();
        let mut c = Controller::new(WindowMode::Expanded);
        assert_eq!(
            click(&mut c, &exp, exp.width - 47.0, 18.0),
            Some(Action::ShowSettingsMenu)
        );
        assert_eq!(
            click(&mut c, &exp, 120.0, 50.0),
            None,
            "body click in expanded mode does nothing"
        );
    }

    #[test]
    fn drag_is_not_a_click() {
        let (_, comp) = scenes();
        let mut c = Controller::new(WindowMode::Compact);
        c.pointer_moved(40.0, 20.0, &comp);
        c.pointer_down(&comp);
        assert_eq!(c.pointer_moved(41.0, 21.0, &comp), None, "jitter below threshold");
        assert_eq!(c.pointer_moved(60.0, 20.0, &comp), Some(Action::StartDrag));
        assert_eq!(c.pointer_up(&comp), None, "release after drag is not a click");
        assert_eq!(c.mode, WindowMode::Compact, "dragging the pill keeps it compact");
    }

    #[test]
    fn press_and_release_on_different_targets_is_ignored() {
        let (exp, _) = scenes();
        let mut c = Controller::new(WindowMode::Expanded);
        c.pointer_moved(exp.width - 21.0, 18.0, &exp);
        c.pointer_down(&exp);
        c.cursor = (exp.width - 47.0, 18.0); // moved within threshold onto another button
        assert_eq!(c.pointer_up(&exp), None);
    }

    #[test]
    fn hover_tracking() {
        let (exp, _) = scenes();
        let mut c = Controller::new(WindowMode::Expanded);
        assert_eq!(c.pointer_moved(exp.width - 21.0, 18.0, &exp), Some(Action::Redraw));
        assert_eq!(c.hover, Some(Hit::Minimize));
        assert_eq!(c.pointer_moved(exp.width - 22.0, 18.0, &exp), None);
        assert_eq!(c.pointer_left(), Some(Action::Redraw));
        assert_eq!(c.hover, None);
    }

    #[test]
    fn mode_change_preserves_nothing_but_mode() {
        let mut c = Controller::new(WindowMode::Expanded);
        c.hover = Some(Hit::Minimize);
        assert_eq!(
            c.set_mode(WindowMode::Compact),
            Some(Action::SetMode(WindowMode::Compact))
        );
        assert_eq!(c.hover, None);
        assert_eq!(c.set_mode(WindowMode::Compact), None, "no-op when unchanged");
    }
}
