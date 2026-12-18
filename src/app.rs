//! Platform-agnostic pointer controller: pointer input → actions.
//! The platform shell feeds it logical coordinates and carries out the actions.
//! Keeping this pure makes the window behaviour unit-testable. One controller is
//! used per window (widget, gear menu, settings); only the widget is draggable.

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
    /// A press and release on the same target (`None`: on the background).
    Click(Option<Hit>),
}

#[derive(Debug, Clone, Copy)]
struct Press {
    hit: Option<Hit>,
    x: f32,
    y: f32,
}

#[derive(Debug)]
pub struct Controller {
    pub hover: Option<Hit>,
    draggable: bool,
    press: Option<Press>,
    cursor: (f32, f32),
}

impl Controller {
    pub fn new(draggable: bool) -> Controller {
        Controller {
            hover: None,
            draggable,
            press: None,
            cursor: (-1.0, -1.0),
        }
    }

    pub fn cursor(&self) -> (f32, f32) {
        self.cursor
    }

    pub fn pointer_moved(&mut self, x: f32, y: f32, scene: &Scene) -> Option<Action> {
        self.cursor = (x, y);
        if let Some(p) = self.press
            && self.draggable
        {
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

    /// A release on the target that was pressed is a click.
    pub fn pointer_up(&mut self, scene: &Scene) -> Option<Action> {
        let press = self.press.take()?;
        let (x, y) = self.cursor;
        let hit = scene.hit_test(x, y);
        if hit != press.hit {
            return None;
        }
        Some(Action::Click(hit))
    }

    /// The layout changed under the pointer (mode switch, new window content).
    pub fn reset(&mut self) {
        self.hover = None;
        self.press = None;
    }

    /// The OS drag loop swallowed the release, so the press state is cleared.
    pub fn drag_finished(&mut self) {
        self.press = None;
    }
}

/// What a click on the widget asks the shell to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetCommand {
    SetMode(WindowMode),
    ShowMenu,
    Refresh,
    /// Run the setup action offered on this provider's row (Connect, Sign in, …).
    Setup(ProviderId),
    /// Show or hide a provider's session list.
    ToggleSessions(ProviderId),
    /// Ask to stop a session (by PID): its line turns into a confirmation.
    AskStop(u32),
    /// The user confirmed: stop the session.
    Stop(u32),
    CancelStop,
    OpenFolder(u32),
    /// Pin or unpin a session's context card. Any other click closes it.
    ToggleContext(u32),
    /// A click on nothing in particular: closes a pinned context card.
    Dismiss,
}

pub fn widget_click(mode: WindowMode, hit: Option<Hit>) -> Option<WidgetCommand> {
    match (hit, mode) {
        (Some(Hit::Settings), _) => Some(WidgetCommand::ShowMenu),
        (Some(Hit::Refresh), _) => Some(WidgetCommand::Refresh),
        (Some(Hit::Minimize), WindowMode::Expanded) => Some(WidgetCommand::SetMode(WindowMode::Compact)),
        (Some(Hit::Setup(id)), _) => Some(WidgetCommand::Setup(id)),
        (Some(Hit::Sessions(id)), WindowMode::Expanded) => Some(WidgetCommand::ToggleSessions(id)),
        (Some(Hit::SessionStop(pid)), WindowMode::Expanded) => Some(WidgetCommand::AskStop(pid)),
        (Some(Hit::SessionConfirm(pid)), WindowMode::Expanded) => Some(WidgetCommand::Stop(pid)),
        (Some(Hit::SessionCancel), WindowMode::Expanded) => Some(WidgetCommand::CancelStop),
        (Some(Hit::SessionFolder(pid)), WindowMode::Expanded) => Some(WidgetCommand::OpenFolder(pid)),
        (Some(Hit::SessionContext(pid)), WindowMode::Expanded) => Some(WidgetCommand::ToggleContext(pid)),
        (Some(Hit::SessionRow(_)) | None, WindowMode::Expanded) => Some(WidgetCommand::Dismiss),
        (Some(Hit::Expand) | None, WindowMode::Compact) => Some(WidgetCommand::SetMode(WindowMode::Expanded)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Settings;
    use crate::core::state::Snapshot;
    use crate::ui::scene::{ApproxMeasure, shadow_margin};
    use crate::ui::theme::{DARK, EXPANDED_WIDTH};
    use crate::ui::view::ViewModel;
    use crate::ui::widget::{self, WidgetState};

    fn scenes() -> (Scene, Scene) {
        let s = Settings::default();
        let vm = ViewModel::build(
            &Snapshot::empty(crate::core::scheduler::initial_statuses(&s)),
            &s,
            std::time::SystemTime::now(),
            0,
        );
        (
            widget::build(&vm, &WidgetState::new(WindowMode::Expanded), &DARK, &ApproxMeasure),
            widget::build(&vm, &WidgetState::new(WindowMode::Compact), &DARK, &ApproxMeasure),
        )
    }

    fn minimize_xy() -> (f32, f32) {
        let mg = shadow_margin();
        (mg + EXPANDED_WIDTH - 22.0, mg + 24.0)
    }

    fn click(c: &mut Controller, scene: &Scene, x: f32, y: f32) -> Option<Action> {
        c.pointer_moved(x, y, scene);
        c.pointer_down(scene);
        c.pointer_up(scene)
    }

    #[test]
    fn minimize_then_expand_round_trip() {
        let (exp, comp) = scenes();
        let mut c = Controller::new(true);
        let (x, y) = minimize_xy();
        let a = click(&mut c, &exp, x, y);
        assert_eq!(a, Some(Action::Click(Some(Hit::Minimize))));
        assert_eq!(
            widget_click(WindowMode::Expanded, Some(Hit::Minimize)),
            Some(WidgetCommand::SetMode(WindowMode::Compact))
        );
        c.reset();
        // Clicking anywhere on the pill expands it ("click to expand").
        let pad = shadow_margin().max(4.0);
        let Some(Action::Click(hit)) = click(&mut c, &comp, pad + 14.0, pad + 17.0) else {
            panic!("pill click");
        };
        assert_eq!(
            widget_click(WindowMode::Compact, hit),
            Some(WidgetCommand::SetMode(WindowMode::Expanded))
        );
    }

    #[test]
    fn buttons() {
        let (exp, _) = scenes();
        let mut c = Controller::new(true);
        let (x, y) = minimize_xy();
        assert_eq!(
            click(&mut c, &exp, x - 36.0, y),
            Some(Action::Click(Some(Hit::Settings)))
        );
        assert_eq!(
            widget_click(WindowMode::Expanded, Some(Hit::Settings)),
            Some(WidgetCommand::ShowMenu)
        );
        assert_eq!(
            click(&mut c, &exp, x - 72.0, y),
            Some(Action::Click(Some(Hit::Refresh)))
        );
        assert_eq!(
            widget_click(WindowMode::Expanded, Some(Hit::Refresh)),
            Some(WidgetCommand::Refresh)
        );
        assert_eq!(
            widget_click(WindowMode::Expanded, None),
            Some(WidgetCommand::Dismiss),
            "body click in expanded mode only closes a pinned card"
        );
    }

    #[test]
    fn drag_is_not_a_click() {
        let (_, comp) = scenes();
        let mut c = Controller::new(true);
        c.pointer_moved(40.0, 20.0, &comp);
        c.pointer_down(&comp);
        assert_eq!(c.pointer_moved(41.0, 21.0, &comp), None, "jitter below threshold");
        assert_eq!(c.pointer_moved(60.0, 20.0, &comp), Some(Action::StartDrag));
        assert_eq!(c.pointer_up(&comp), None, "release after drag is not a click");
    }

    #[test]
    fn non_draggable_windows_never_drag() {
        let (exp, _) = scenes();
        let mut c = Controller::new(false);
        let (x, y) = minimize_xy();
        c.pointer_moved(x, y, &exp);
        c.pointer_down(&exp);
        assert_ne!(c.pointer_moved(x - 30.0, y, &exp), Some(Action::StartDrag));
    }

    #[test]
    fn press_and_release_on_different_targets_is_ignored() {
        let (exp, _) = scenes();
        let mut c = Controller::new(true);
        let (x, y) = minimize_xy();
        c.pointer_moved(x, y, &exp);
        c.pointer_down(&exp);
        c.cursor = (x - 36.0, y); // moved within threshold onto another button
        assert_eq!(c.pointer_up(&exp), None);
    }

    #[test]
    fn hover_tracking() {
        let (exp, _) = scenes();
        let mut c = Controller::new(true);
        let (x, y) = minimize_xy();
        assert_eq!(c.pointer_moved(x, y, &exp), Some(Action::Redraw));
        assert_eq!(c.hover, Some(Hit::Minimize));
        assert_eq!(c.pointer_moved(x - 1.0, y, &exp), None);
        assert_eq!(c.pointer_left(), Some(Action::Redraw));
        assert_eq!(c.hover, None);
    }

    #[test]
    fn session_clicks() {
        let e = WindowMode::Expanded;
        assert_eq!(
            widget_click(e, Some(Hit::Sessions(ProviderId::Claude))),
            Some(WidgetCommand::ToggleSessions(ProviderId::Claude))
        );
        assert_eq!(
            widget_click(e, Some(Hit::SessionStop(7))),
            Some(WidgetCommand::AskStop(7))
        );
        assert_eq!(
            widget_click(e, Some(Hit::SessionConfirm(7))),
            Some(WidgetCommand::Stop(7))
        );
        assert_eq!(
            widget_click(e, Some(Hit::SessionCancel)),
            Some(WidgetCommand::CancelStop)
        );
        assert_eq!(
            widget_click(e, Some(Hit::SessionFolder(7))),
            Some(WidgetCommand::OpenFolder(7))
        );
        assert_eq!(
            widget_click(e, Some(Hit::SessionContext(7))),
            Some(WidgetCommand::ToggleContext(7))
        );
        assert_eq!(
            widget_click(e, Some(Hit::SessionRow(7))),
            Some(WidgetCommand::Dismiss),
            "the line itself only closes a pinned card"
        );
    }
}
