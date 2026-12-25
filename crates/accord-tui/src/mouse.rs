//! What the mouse does: scrolls what it's over, and picks what's clicked as
//! the keys would.

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
};

use crate::app::{Action, App, Focus, Mode, Row};

/// Lines a notch of the wheel scrolls.
const NOTCH: usize = 3;

/// Where things are on screen, as last drawn.
#[derive(Default)]
pub struct Areas {
    pub sidebar: Rect,
    /// The messages, and which one each line of theirs is of.
    pub messages: Rect,
    pub lines: Vec<usize>,
    pub composer: Rect,
    /// The list of the menu or switcher over them.
    pub list: Rect,
}

/// Only pointing: nothing to do, though terminals tell of every step.
pub fn idle(kind: MouseEventKind) -> bool {
    !matches!(
        kind,
        MouseEventKind::Down(_) | MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
    )
}

/// The row of a bordered list at `at`, scrolled down by `top`.
fn row(area: Rect, top: usize, at: Position) -> Option<usize> {
    let inside = area.contains(at) && at.y > area.y && at.y + 1 < area.bottom();
    inside.then(|| usize::from(at.y - area.y - 1) + top)
}

impl App {
    pub fn mouse(&mut self, mouse: MouseEvent) -> Option<Action> {
        if self.linking.is_some() {
            return None;
        }
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp => self.wheel(at, true),
            MouseEventKind::ScrollDown => self.wheel(at, false),
            MouseEventKind::Down(button) => self.click(at, button == MouseButton::Right),
            _ => None,
        }
    }

    fn press(&mut self, code: KeyCode) -> Option<Action> {
        self.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn wheel(&mut self, at: Position, up: bool) -> Option<Action> {
        match self.focus {
            Focus::Menu | Focus::Switcher => {
                return self.press(if up { KeyCode::Up } else { KeyCode::Down });
            }
            Focus::Viewer | Focus::Stage => {}
            _ if self.areas.sidebar.contains(at) => {
                let room = usize::from(self.areas.sidebar.height.saturating_sub(2));
                let last = self.rows.len().saturating_sub(room);
                let top = self.tops[0].get();
                self.tops[0].set(match up {
                    true => top.saturating_sub(NOTCH),
                    false => (top + NOTCH).min(last),
                });
                self.wheeled = true;
            }
            _ if up => return self.scroll_up(NOTCH),
            _ => self.scroll = self.scroll.saturating_sub(NOTCH),
        }
        None
    }

    fn click(&mut self, at: Position, right: bool) -> Option<Action> {
        match self.focus {
            Focus::Menu => {
                if !self.areas.list.contains(at) {
                    return self.press(KeyCode::Esc);
                }
                let menu = self.menus.last_mut()?;
                let row = row(self.areas.list, menu.top.get(), at)?;
                if !menu.pick_row(row) {
                    return None;
                }
                self.press(KeyCode::Enter)
            }
            Focus::Switcher => {
                if !self.areas.list.contains(at) {
                    return self.press(KeyCode::Esc);
                }
                let row = row(self.areas.list, self.tops[1].get(), at)?;
                if row >= self.found().len() {
                    return None;
                }
                self.switcher_row = row;
                self.press(KeyCode::Enter)
            }
            Focus::Viewer => self.press(KeyCode::Esc),
            Focus::Stage => None,
            _ if self.areas.sidebar.contains(at) => {
                let row = row(self.areas.sidebar, self.tops[0].get(), at)?;
                if matches!(self.rows.get(row)?, Row::Heading(_) | Row::Person(_)) {
                    return None;
                }
                self.leave_messages();
                self.focus = Focus::Sidebar;
                self.row = row;
                self.press(KeyCode::Enter)
            }
            _ if self.areas.messages.contains(at) => {
                let line = usize::from(at.y - self.areas.messages.y);
                let line = self.areas.lines.get(line).copied();
                let message = line.filter(|at| *at < self.messages.len())?;
                // What's typed would be taken for another message's.
                if matches!(self.mode, Mode::Edit(_)) {
                    self.notice = Some("Esc stops editing first.".into());
                    return None;
                }
                let again = self.selected.as_ref() == Some(&self.messages[message].id);
                self.select(message);
                self.focus = Focus::Messages;
                match again || right {
                    true => self.press(KeyCode::Enter),
                    false => None,
                }
            }
            _ if self.areas.composer.contains(at) => {
                self.leave_messages();
                self.focus = Focus::Composer;
                // Its top edge offers the way down while scrolled up.
                if at.y == self.areas.composer.y {
                    self.scroll = 0;
                }
                right.then_some(Action::Paste)
            }
            _ => None,
        }
    }
}
