use std::sync::Arc;

use gamepalate_app::{AppId, Gamepalate, MAX_NOTE_CHARS, note_text};
use iced::{
    Element, Event, Fill, Subscription, Task, event,
    keyboard::{self, Key, key::Named},
    widget::{
        Id, button, column, container, operation, row, stack, text, text_editor,
        text_editor::{Action, Binding, Content, Cursor, Edit, Position, Status},
        tooltip,
    },
    window,
};

use super::{
    game::VOTE_HEIGHT,
    save_menu::{Placing, anchored},
};
use crate::{font, format, style};

const WIDTH: f32 = 280.0;
const FIELD: Id = Id::new("note-menu-field");
const FIELD_HEIGHT: f32 = 96.0;
const DOT: f32 = 9.0;

/// The note of a game as the screen knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Current<'a> {
    pub text: Option<&'a str>,
    /// The note is written before the vote and goes with it: Discover, on a game without a vote.
    pub waits: bool,
}

/// The note menu: the tooltip of the button that becomes a field with a click or N. Each screen
/// with a row of votes keeps one in `note_menu` and wraps its messages in `Message::NoteMenu`.
#[derive(Default)]
pub struct NoteMenu {
    open: Option<Open>,
}

struct Open {
    game: AppId,
    content: Content,
}

#[derive(Clone, Debug)]
pub enum Message {
    Edit(Action),
    Submit,
    Close,
}

impl NoteMenu {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The game the field is open for.
    pub fn game(&self) -> Option<AppId> {
        self.open.as_ref().map(|open| open.game)
    }

    /// Opens the field with the note the game has, the cursor at its end.
    pub fn open(&mut self, game: AppId, note: Option<&str>) -> Task<Message> {
        let mut content = Content::with_text(note.unwrap_or(""));
        end_of(&mut content);
        self.open = Some(Open { game, content });

        operation::focus(FIELD)
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    /// Closes the field if the screen moved to another game.
    pub fn keep_for(&mut self, game: Option<AppId>) {
        if self.game() != game {
            self.open = None;
        }
    }

    /// The text to save, as it was typed, when Enter closed the field.
    pub fn update(&mut self, message: Message) -> Option<String> {
        let open = self.open.as_mut()?;
        match message {
            Message::Close => self.open = None,
            Message::Submit => {
                let text = open.content.text();
                self.open = None;
                return Some(text);
            }
            Message::Edit(action) => {
                let before = open.content.text();
                let pasted = matches!(action, Action::Edit(Edit::Paste(_)));
                let edits = action.is_edit();
                let cursor = open.content.cursor();
                open.content.perform(action);
                if edits && let Some(fixed) = fitted(&before, &open.content.text(), pasted) {
                    let refused = fixed == before;
                    open.content = Content::with_text(&fixed);
                    if refused {
                        open.content.move_to(cursor);
                    } else {
                        end_of(&mut open.content);
                    }
                }
            }
        }

        None
    }

    /// The button, with the tooltip over it, or the field in its place when it is open. `map`
    /// turns the menu's messages into the screen's.
    pub fn note<'a, M: Clone + 'a>(
        &'a self,
        current: Current<'a>,
        on_press: Option<M>,
        map: impl Fn(Message) -> M + Clone + 'a,
    ) -> Element<'a, M> {
        let has_note = current.text.is_some();
        let glyph = container(
            text(font::EDIT_NOTE)
                .font(font::ICONS)
                .size(font::icon(11.0)),
        )
        .center_x(Fill)
        .center_y(Fill);
        let dot = (has_note && current.waits).then(|| {
            container(container("").width(DOT).height(DOT).style(style::note_dot))
                .align_right(Fill)
                .align_top(Fill)
                .padding(2)
        });
        let button = button(stack![glyph].push(dot))
            .width(VOTE_HEIGHT)
            .height(VOTE_HEIGHT)
            .padding(0)
            .style(style::vote(has_note, style::Segment::Alone))
            .on_press_maybe(on_press);

        match &self.open {
            Some(open) => anchored(
                button.into(),
                Some(self.field(open, current.waits).map(map.clone())),
                map(Message::Close),
                Placing::Above,
            ),
            None => tooltip(button, tip(current), tooltip::Position::Top).into(),
        }
    }

    fn field<'a>(&'a self, open: &'a Open, waits: bool) -> Element<'a, Message> {
        let count = open.content.text().chars().count();
        let editor = text_editor(&open.content)
            .id(FIELD)
            .placeholder("Add a note")
            .on_action(Message::Edit)
            .key_binding(key_binding)
            .size(font::BAR_SIZE)
            .padding(0)
            .min_height(font::BAR_SIZE * 1.4)
            .max_height(FIELD_HEIGHT)
            .style(style::bare_editor);
        let hint = if waits {
            format::NOTE_WAITS
        } else {
            format::NOTE_HINT
        };
        let footer = row![
            text(hint).size(font::NOTE_SIZE).style(style::muted),
            container(
                text(format!("{count}/{MAX_NOTE_CHARS}"))
                    .size(font::NOTE_SIZE)
                    .style(style::muted)
            )
            .align_right(Fill),
        ]
        .align_y(iced::Center);

        container(column![editor, style::separator(), footer].spacing(8))
            .width(WIDTH)
            .padding([10, 12])
            .style(style::popup)
            .into()
    }
}

fn tip<'a, M: 'a>(current: Current<'a>) -> Element<'a, M> {
    let body: Element<'a, M> = match current.text {
        Some(note) => {
            let waits = current.waits.then(|| {
                text(format::NOTE_WAITS)
                    .size(font::NOTE_SIZE)
                    .style(style::muted)
            });
            column![]
                .push(waits)
                .push(text(note).size(font::NOTE_SIZE))
                .spacing(2)
                .into()
        }
        None => text(format::ADD_NOTE_TIP).size(font::NOTE_SIZE).into(),
    };

    container(body)
        .max_width(WIDTH)
        .padding([6, 10])
        .style(style::popup)
        .into()
}

/// Enter saves instead of breaking the line; the rest is the editor's own.
fn key_binding(press: text_editor::KeyPress) -> Option<Binding<Message>> {
    if matches!(press.key.as_ref(), Key::Named(Named::Enter))
        && matches!(press.status, Status::Focused { .. })
    {
        return Some(Binding::Custom(Message::Submit));
    }

    Binding::from_key_press(press)
}

/// Writes `text` as the note of the game's vote, in a task that answers with `done`. The toast to
/// show is the first of the pair: the note saved, or taken off when nothing is left of the text.
pub fn write<M: Send + 'static>(
    gamepalate: &Arc<Gamepalate>,
    id: AppId,
    text: String,
    done: impl Fn(Result<(), String>) -> M + Send + 'static,
) -> (&'static str, Task<M>) {
    let toast = format::note_toast(note_text(&text).is_some());
    let gamepalate = Arc::clone(gamepalate);
    let task = Task::perform(
        async move {
            gamepalate
                .set_note(id, Some(text))
                .map_err(|error| error.to_string())
        },
        done,
    );

    (toast, task)
}

/// The keys of the open field. Esc closes it whatever took it; the page's own keys are quiet
/// meanwhile, so a digit or an S in the field is a character.
pub fn keys() -> Subscription<Message> {
    event::listen_with(escape)
}

fn escape(event: Event, _: event::Status, _: window::Id) -> Option<Message> {
    matches!(
        event,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        })
    )
    .then_some(Message::Close)
}

fn end_of(content: &mut Content) {
    let line = content.line_count().saturating_sub(1);
    let column = content.line(line).map_or(0, |line| line.text.len());
    content.move_to(Cursor {
        position: Position { line, column },
        selection: None,
    });
}

/// What an edit that made `before` into `after` leaves: None when `after` is fine, the text to
/// put in its place when a paste brought line breaks or went past the limit, or `before` back
/// when typing went past it. A note is one line.
fn fitted(before: &str, after: &str, pasted: bool) -> Option<String> {
    let line = after.replace(['\r', '\n'], " ");
    if line.chars().count() <= MAX_NOTE_CHARS {
        return (line != after).then_some(line);
    }
    if pasted {
        Some(line.chars().take(MAX_NOTE_CHARS).collect())
    } else {
        Some(before.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn menu(text: &str) -> NoteMenu {
        let mut menu = NoteMenu::default();
        let _ = menu.open(AppId(7), Some(text));
        menu
    }

    fn type_in(menu: &mut NoteMenu, text: &str) {
        for character in text.chars() {
            menu.update(Message::Edit(Action::Edit(Edit::Insert(character))));
        }
    }

    fn text_of(menu: &NoteMenu) -> String {
        menu.open.as_ref().unwrap().content.text()
    }

    #[test]
    fn the_field_opens_with_the_note_and_enter_gives_it_back_and_closes() {
        let mut menu = menu("wait for a sale");
        assert_eq!(menu.game(), Some(AppId(7)));
        type_in(&mut menu, "!");
        assert_eq!(
            menu.update(Message::Submit),
            Some("wait for a sale!".to_string())
        );
        assert!(!menu.is_open());
    }

    #[test]
    fn esc_closes_without_saving_and_a_closed_menu_gives_nothing() {
        let mut menu = menu("a");
        assert_eq!(menu.update(Message::Close), None);
        assert!(!menu.is_open());
        assert_eq!(menu.update(Message::Submit), None);
    }

    #[test]
    fn the_field_takes_no_more_than_the_limit() {
        let mut menu = menu(&"a".repeat(MAX_NOTE_CHARS - 1));
        type_in(&mut menu, "bcd");
        assert_eq!(
            text_of(&menu),
            format!("{}b", "a".repeat(MAX_NOTE_CHARS - 1))
        );
    }

    #[test]
    fn a_character_refused_at_the_limit_leaves_the_cursor_where_it_was() {
        let mut menu = menu(&"a".repeat(MAX_NOTE_CHARS));
        menu.update(Message::Edit(Action::Move(
            text_editor::Motion::DocumentStart,
        )));
        type_in(&mut menu, "b");
        menu.update(Message::Edit(Action::Edit(Edit::Delete)));
        type_in(&mut menu, "c");
        assert_eq!(
            text_of(&menu),
            format!("c{}", "a".repeat(MAX_NOTE_CHARS - 1))
        );
    }

    #[test]
    fn a_paste_is_one_line_and_cut_at_the_limit() {
        let mut menu = menu("");
        let pasted = format!("one\ntwo\r\n{}", "x".repeat(300));
        menu.update(Message::Edit(Action::Edit(Edit::Paste(Arc::new(pasted)))));
        let text = text_of(&menu);
        assert_eq!(text.chars().count(), MAX_NOTE_CHARS);
        assert!(text.starts_with("one two  x"));
    }

    #[test]
    fn the_limit_counts_characters_and_not_bytes() {
        assert_eq!(fitted("", &"é".repeat(MAX_NOTE_CHARS), false), None);
        assert_eq!(
            fitted("é", &"é".repeat(MAX_NOTE_CHARS + 1), false),
            Some("é".to_string())
        );
    }

    #[test]
    fn the_cursor_starts_at_the_end_of_the_note() {
        let mut menu = menu("ab");
        type_in(&mut menu, "c");
        assert_eq!(text_of(&menu), "abc");
    }

    #[test]
    fn the_field_closes_when_the_screen_moves_to_another_game() {
        let mut menu = menu("a");
        menu.keep_for(Some(AppId(7)));
        assert!(menu.is_open());
        menu.keep_for(Some(AppId(8)));
        assert!(!menu.is_open());
    }

    fn pressed(key: Key, status: event::Status) -> Option<Message> {
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        });
        escape(event, status, window::Id::unique())
    }

    #[test]
    fn only_esc_is_heard_and_even_when_the_field_took_it() {
        assert!(matches!(
            pressed(Key::Named(Named::Escape), event::Status::Captured),
            Some(Message::Close)
        ));
        for key in ["1", "2", "3", "s", "n"] {
            assert!(pressed(Key::Character(key.into()), event::Status::Ignored).is_none());
        }
    }

    #[test]
    fn enter_in_the_focused_editor_saves() {
        let press = |status| text_editor::KeyPress {
            key: Key::Named(Named::Enter),
            modified_key: Key::Named(Named::Enter),
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            status,
        };
        assert!(matches!(
            key_binding(press(Status::Focused { is_hovered: false })),
            Some(Binding::Custom(Message::Submit))
        ));
        assert!(key_binding(press(Status::Active)).is_none());
    }

    #[test]
    fn the_button_is_there_with_and_without_a_note() {
        let note = |text, waits| Current { text, waits };
        for current in [
            note(None, true),
            note(Some("a"), true),
            note(Some("a"), false),
        ] {
            let _: Element<'_, ()> = NoteMenu::default().note(current, Some(()), |_| ());
        }
        let menu = menu("a");
        let _: Element<'_, ()> = menu.note(note(Some("a"), false), Some(()), |_| ());
    }
}
