//! A local, keyboard-driven configuration editor shared by both CLI aliases.

mod document;

use clap::Args;
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
};
use document::{ConfigDocument, Field, Kind, Scope, MAX_INPUT_BYTES};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState,
        Wrap,
    },
    Frame,
};
use solascope_core::{truncate_text, Error, Result};
use std::{
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};

#[derive(Debug, Args)]
pub(crate) struct Options {
    /// Edit the selected project's settings instead of user defaults.
    #[arg(long, conflicts_with = "config")]
    pub project: bool,
}

pub(crate) fn run(options: &Options, root: Option<&Path>, config: Option<&Path>) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Error::InvalidInput("tui requires an interactive terminal on stdin and stdout; run solascope tui directly in your terminal".into()));
    }
    let cwd = std::env::current_dir()?;
    let selected = root
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("SOLASCOPE__PROJECT__ROOT").map(PathBuf::from))
        .unwrap_or_else(|| cwd.clone());
    let (path, scope) = if let Some(path) = config {
        (
            if path.is_absolute() {
                path.to_owned()
            } else {
                cwd.join(path)
            },
            Scope::Explicit,
        )
    } else if options.project {
        (solascope_config::project_config_path(root)?, Scope::Project)
    } else {
        (solascope_config::editable_user_config_path()?, Scope::User)
    };
    let mut app = App::new(ConfigDocument::open(path, &selected, scope)?);
    // Install the guard before initialization so errors after raw mode starts
    // still leave the terminal usable. Ratatui also installs a panic hook.
    let _guard = TerminalGuard;
    let mut terminal = ratatui::try_init()?;
    execute!(io::stdout(), event::EnableBracketedPaste)?;
    while !app.quit {
        terminal.draw(|frame| app.render(frame))?;
        match event::read()? {
            Event::Key(key) => app.key(key),
            Event::Paste(text) => app.paste(&text),
            Event::Resize(_, _) => {}
            _ => {}
        }
    }
    Ok(())
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), event::DisableBracketedPaste);
        ratatui::restore();
    }
}

// Balanced luminance keeps text legible on both black and white terminals;
// the surrounding surface and normal text inherit the user's terminal theme.
const ACCENT: Color = Color::Rgb(42, 129, 139);
const MUTED: Color = Color::Rgb(107, 120, 128);
const PENDING: Color = Color::Rgb(147, 112, 38);
const ERROR: Color = Color::Rgb(190, 83, 94);
const SELECTED: Color = Color::Rgb(35, 79, 99);
const SELECTED_TEXT: Color = Color::Rgb(242, 247, 248);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Sections,
    Fields,
}

struct Edit {
    field: Field,
    input: String,
    cursor: usize,
}

struct App {
    document: ConfigDocument,
    sections: Vec<String>,
    section: usize,
    row: usize,
    focus: Focus,
    section_state: ListState,
    table_state: TableState,
    edit: Option<Edit>,
    confirm_quit: bool,
    help: bool,
    message: String,
    failed: bool,
    quit: bool,
}

impl App {
    fn new(document: ConfigDocument) -> Self {
        let sections = document.sections();
        Self {
            document,
            sections,
            section: 0,
            row: 0,
            focus: Focus::Fields,
            section_state: ListState::default(),
            table_state: TableState::default(),
            edit: None,
            confirm_quit: false,
            help: false,
            message: "File values only. No model calls. Press ? for help.".into(),
            failed: false,
            quit: false,
        }
    }

    fn fields(&self) -> Vec<Field> {
        self.document
            .fields
            .iter()
            .filter(|field| field.section == self.sections[self.section])
            .cloned()
            .collect()
    }

    fn selected(&self) -> Option<Field> {
        self.fields().get(self.row).cloned()
    }

    fn notify(&mut self, message: impl Into<String>, failed: bool) {
        self.message = message.into();
        self.failed = failed;
    }

    fn change_section(&mut self, delta: isize) {
        self.section =
            (self.section as isize + delta).rem_euclid(self.sections.len() as isize) as usize;
        self.row = 0;
        self.table_state = TableState::default();
    }

    fn save(&mut self) -> bool {
        match self.document.save() {
            Ok(()) => {
                self.notify(
                    "Saved. Restart running MCP/watch services to reload settings.",
                    false,
                );
                true
            }
            Err(error) => {
                self.notify(error.to_string(), true);
                false
            }
        }
    }

    fn request_quit(&mut self) {
        if self.document.dirty() {
            self.confirm_quit = true;
        } else {
            self.quit = true;
        }
    }

    fn begin_edit(&mut self) {
        let Some(field) = self.selected() else { return };
        let input = self.document.input(&field);
        if input.len() > MAX_INPUT_BYTES {
            self.notify("This value exceeds the editor's 64 KiB input limit.", true);
            return;
        }
        if field.kind == Kind::Boolean {
            let value = if input.trim() == "true" {
                "false"
            } else {
                "true"
            };
            match self.document.set(&field, value) {
                Ok(()) => self.notify(
                    format!("Changed {}. Ctrl+S saves the file.", field.key()),
                    false,
                ),
                Err(error) => self.notify(error.to_string(), true),
            }
        } else {
            let cursor = input.len();
            self.edit = Some(Edit {
                field,
                input,
                cursor,
            });
        }
    }

    fn apply_edit(&mut self) -> bool {
        let Some(edit) = &self.edit else { return true };
        match self.document.set(&edit.field, &edit.input) {
            Ok(()) => {
                self.edit = None;
                self.notify("Changed in memory. Ctrl+S saves the file.", false);
                true
            }
            Err(error) => {
                self.notify(error.to_string(), true);
                false
            }
        }
    }

    fn paste(&mut self, text: &str) {
        let clean: String = text
            .chars()
            .filter_map(|ch| match ch {
                '\n' | '\r' | '\t' => Some(' '),
                ch if ch.is_control() => None,
                ch => Some(ch),
            })
            .collect();
        let Some(edit) = &mut self.edit else { return };
        if edit.input.len().saturating_add(clean.len()) > MAX_INPUT_BYTES {
            self.notify("Paste exceeds the editor's 64 KiB input limit.", true);
            return;
        }
        edit.input.insert_str(edit.cursor, &clean);
        edit.cursor += clean.len();
    }

    fn key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.help {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter) {
                self.help = false;
            }
            return;
        }
        if self.confirm_quit {
            match key.code {
                KeyCode::Char('s' | 'S') => {
                    if self.save() {
                        self.quit = true;
                    }
                    self.confirm_quit = false;
                }
                KeyCode::Char('d' | 'D') => self.quit = true,
                KeyCode::Esc => self.confirm_quit = false,
                _ => {}
            }
            return;
        }
        if self.edit.is_some() {
            if control && key.code == KeyCode::Char('s') {
                if self.apply_edit() {
                    self.save();
                }
                return;
            }
            if key.code == KeyCode::Esc || (control && key.code == KeyCode::Char('c')) {
                self.edit = None;
                self.notify("Edit canceled; the file was not changed.", false);
                return;
            }
            if key.code == KeyCode::Enter {
                self.apply_edit();
                return;
            }
            let edit = self.edit.as_mut().unwrap();
            match key.code {
                KeyCode::Char('u') if control => {
                    edit.input.clear();
                    edit.cursor = 0;
                }
                KeyCode::Char('a') if control => edit.cursor = 0,
                KeyCode::Char('e') if control => edit.cursor = edit.input.len(),
                KeyCode::Char(ch) if !control && !ch.is_control() => {
                    if edit.input.len() + ch.len_utf8() <= MAX_INPUT_BYTES {
                        edit.input.insert(edit.cursor, ch);
                        edit.cursor += ch.len_utf8();
                    }
                }
                KeyCode::Left => edit.cursor = previous_char(&edit.input, edit.cursor),
                KeyCode::Right => edit.cursor = next_char(&edit.input, edit.cursor),
                KeyCode::Home => edit.cursor = 0,
                KeyCode::End => edit.cursor = edit.input.len(),
                KeyCode::Backspace if edit.cursor > 0 => {
                    let start = previous_char(&edit.input, edit.cursor);
                    edit.input.replace_range(start..edit.cursor, "");
                    edit.cursor = start;
                }
                KeyCode::Delete if edit.cursor < edit.input.len() => {
                    let end = next_char(&edit.input, edit.cursor);
                    edit.input.replace_range(edit.cursor..end, "");
                }
                _ => {}
            }
            return;
        }
        if control {
            match key.code {
                KeyCode::Char('s') => {
                    self.save();
                }
                KeyCode::Char('c') => self.request_quit(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.request_quit(),
            KeyCode::Char('?') | KeyCode::F(1) => self.help = true,
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = if self.focus == Focus::Fields {
                    Focus::Sections
                } else {
                    Focus::Fields
                }
            }
            KeyCode::Left => self.focus = Focus::Sections,
            KeyCode::Right => self.focus = Focus::Fields,
            KeyCode::Char('[') => self.change_section(-1),
            KeyCode::Char(']') => self.change_section(1),
            KeyCode::Up | KeyCode::Char('k') => self.navigate(-1),
            KeyCode::Down | KeyCode::Char('j') => self.navigate(1),
            KeyCode::PageUp => self.navigate(-10),
            KeyCode::PageDown => self.navigate(10),
            KeyCode::Home => {
                if self.focus == Focus::Fields {
                    self.row = 0;
                } else {
                    self.section = 0;
                    self.row = 0;
                }
            }
            KeyCode::End => {
                if self.focus == Focus::Fields {
                    self.row = self.fields().len().saturating_sub(1);
                } else {
                    self.section = self.sections.len() - 1;
                    self.row = 0;
                }
            }
            KeyCode::Enter | KeyCode::Char('e' | ' ') => {
                if self.focus == Focus::Sections {
                    self.focus = Focus::Fields;
                } else {
                    self.begin_edit();
                }
            }
            KeyCode::Char('r') => {
                if let Some(field) = self.selected() {
                    self.document.remove(&field);
                    self.notify(
                        format!("Removed {} override. Ctrl+S saves the file.", field.key()),
                        false,
                    );
                }
            }
            _ => {}
        }
    }

    fn navigate(&mut self, delta: isize) {
        if self.focus == Focus::Sections {
            self.change_section(delta);
        } else {
            let count = self.fields().len();
            if count > 0 {
                self.row = (self.row as isize + delta).clamp(0, count as isize - 1) as usize;
            }
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();
        if area.width < 60 || area.height < 16 {
            frame.render_widget(Paragraph::new("SolaScope configuration\nResize to at least 60 × 16.\nCtrl+S saves; q exits (confirms unsaved edits)."), area);
            return;
        }
        let vertical = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(4),
                Constraint::Length(4),
                Constraint::Length(2),
            ])
            .split(area);
        let state = if self.document.dirty() {
            "Unsaved changes"
        } else if self.document.is_new() {
            "New file — save to create"
        } else {
            "Saved"
        };
        let title = Line::from(vec![
            Span::styled(
                "SolaScope",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw("  Configuration  "),
            Span::styled(
                state,
                Style::default().fg(if self.document.dirty() {
                    PENDING
                } else {
                    MUTED
                }),
            ),
        ]);
        let path = clean_display(&self.document.path.to_string_lossy());
        frame.render_widget(
            Paragraph::new(vec![
                title,
                Line::from(format!("{}   {}", self.document.scope.label(), path)),
            ]),
            vertical[0],
        );
        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(19), Constraint::Min(36)])
            .split(vertical[1]);
        let selection = Style::default().bg(SELECTED).fg(SELECTED_TEXT);
        let sections: Vec<ListItem> = self
            .sections
            .iter()
            .map(|section| ListItem::new(section_label(section)))
            .collect();
        self.section_state.select(Some(self.section));
        frame.render_stateful_widget(
            List::new(sections)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title("Sections")
                        .border_style(Style::default().fg(if self.focus == Focus::Sections {
                            ACCENT
                        } else {
                            MUTED
                        })),
                )
                .highlight_style(selection)
                .highlight_symbol("▸ "),
            body[0],
            &mut self.section_state,
        );
        let fields = self.fields();
        let rows: Vec<Row> = fields
            .iter()
            .map(|field| {
                let present = self.document.item(field).is_some();
                Row::new(vec![
                    Cell::from(truncate_text(&clean_display(&field.name), 160)),
                    Cell::from(truncate_text(
                        &clean_display(&self.document.display(field)),
                        160,
                    )),
                    Cell::from(if present {
                        "File"
                    } else if field.default.is_some() {
                        "Default"
                    } else {
                        "Unset"
                    }),
                ])
            })
            .collect();
        self.table_state.select(Some(self.row));
        frame.render_stateful_widget(
            Table::new(
                rows,
                [
                    Constraint::Percentage(35),
                    Constraint::Percentage(50),
                    Constraint::Percentage(15),
                ],
            )
            .header(Row::new(["Setting", "Value", "Source"]).style(Style::default().fg(MUTED)))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(section_label(&self.sections[self.section]))
                    .border_style(Style::default().fg(if self.focus == Focus::Fields {
                        ACCENT
                    } else {
                        MUTED
                    })),
            )
            .row_highlight_style(selection)
            .highlight_symbol("▸ "),
            body[1],
            &mut self.table_state,
        );
        let description = if self.failed {
            clean_display(&self.message)
        } else {
            self.selected()
                .map(|field| format!("{}: {}", clean_display(&field.key()), field.description()))
                .unwrap_or_default()
        };
        frame.render_widget(
            Paragraph::new(description)
                .style(Style::default().fg(if self.failed { ERROR } else { Color::Reset }))
                .wrap(Wrap { trim: false })
                .block(
                    Block::default()
                        .borders(Borders::TOP)
                        .border_style(Style::default().fg(MUTED)),
                ),
            vertical[2],
        );
        let status = Line::from(Span::styled(
            clean_display(&self.message),
            Style::default().fg(if self.failed { ERROR } else { MUTED }),
        ));
        frame.render_widget(
            Paragraph::new(vec![
                status,
                Line::from("Tab focus  ↑↓ move  Enter edit  Ctrl+S save  q quit  ? help"),
            ]),
            vertical[3],
        );
        if self.help {
            render_help(frame, area);
        }
        if self.confirm_quit {
            render_confirm(frame, area);
        }
        if let Some(edit) = &self.edit {
            render_edit(frame, area, edit);
        }
    }
}

fn previous_char(text: &str, cursor: usize) -> usize {
    cursor - text[..cursor].chars().next_back().map_or(0, char::len_utf8)
}
fn next_char(text: &str, cursor: usize) -> usize {
    cursor + text[cursor..].chars().next().map_or(0, char::len_utf8)
}
fn clean_display(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}
fn section_label(section: &str) -> String {
    let clean = clean_display(section);
    let mut chars = clean.chars();
    chars
        .next()
        .map(|ch| ch.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
fn popup(area: Rect, height: u16) -> Rect {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(10),
            Constraint::Percentage(80),
            Constraint::Percentage(10),
        ])
        .split(area);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Fill(1),
            Constraint::Length(height),
            Constraint::Fill(1),
        ])
        .split(columns[1]);
    rows[1]
}
fn render_help(frame: &mut Frame, area: Rect) {
    let area = popup(area, 13);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new("Tab / ← →     Focus sections or fields\n↑ ↓ / j k     Select a setting; [ ] changes section\nEnter / e     Edit a value; booleans toggle immediately\nr             Remove the file override (inherit / unset)\nCtrl+S        Validate and save the selected file\nq / Esc       Quit, confirming unsaved edits\n\nWhile editing: Enter applies, Esc cancels, Ctrl+U clears.\nText uses no quotes; arrays/tables use TOML syntax.\nDefault means built-in, not merged runtime settings.\nThis editor never writes .env or calls model services.")
        .block(Block::default().borders(Borders::ALL).title("Keyboard help — Esc closes").border_style(Style::default().fg(ACCENT))), area);
}
fn render_confirm(frame: &mut Frame, area: Rect) {
    let area = popup(area, 6);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new("There are unsaved file changes.\n\ns  Save and quit    d  Discard and quit    Esc  Keep editing")
        .wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title("Leave configuration editor?")
            .border_style(Style::default().fg(PENDING))), area);
}
fn render_edit(frame: &mut Frame, area: Rect, edit: &Edit) {
    let area = popup(area, 7);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .title(format!("Edit {}", clean_display(&edit.field.key())))
            .border_style(Style::default().fg(ACCENT)),
        area,
    );
    let inner = area.inner(ratatui::layout::Margin::new(2, 1));
    let hint = if edit.field.kind == Kind::Text {
        "Text value, without quotes"
    } else {
        "TOML value (numbers, arrays, inline tables)"
    };
    frame.render_widget(
        Paragraph::new(hint).style(Style::default().fg(MUTED)),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    let sensitive = edit.field.sensitive();
    let visible = if sensitive {
        "•".repeat(edit.input.chars().count())
    } else {
        clean_display(&edit.input)
    };
    let prefix = if sensitive {
        "•".repeat(edit.input[..edit.cursor].chars().count())
    } else {
        clean_display(&edit.input[..edit.cursor])
    };
    let cursor = Line::from(prefix).width().min(u16::MAX as usize) as u16;
    let scroll = cursor.saturating_sub(inner.width.saturating_sub(1));
    frame.render_widget(
        Paragraph::new(visible).scroll((0, scroll)),
        Rect::new(inner.x, inner.y + 2, inner.width, 1),
    );
    frame.set_cursor_position((inner.x + cursor.saturating_sub(scroll), inner.y + 2));
    frame.render_widget(
        Paragraph::new("Enter apply   Esc cancel   Ctrl+U clear   Ctrl+S apply and save")
            .style(Style::default().fg(MUTED)),
        Rect::new(inner.x, inner.y + 4, inner.width, 1),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn app() -> (tempfile::TempDir, App) {
        let root = tempfile::tempdir().unwrap();
        let document =
            ConfigDocument::isolated(root.path().join("config.toml"), root.path(), Scope::Project)
                .unwrap();
        (root, App::new(document))
    }
    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn select(app: &mut App, setting: &str) {
        let field = app
            .document
            .fields
            .iter()
            .find(|field| field.key() == setting)
            .unwrap()
            .clone();
        app.section = app
            .sections
            .iter()
            .position(|section| section == &field.section)
            .unwrap();
        app.row = app
            .fields()
            .iter()
            .position(|candidate| candidate.key() == setting)
            .unwrap();
    }
    fn screenshot(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.render(frame)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[test]
    fn text_palette_is_readable_on_light_and_dark_terminals() {
        fn luminance(color: Color) -> f64 {
            let Color::Rgb(r, g, b) = color else {
                unreachable!()
            };
            let linear = |component: u8| {
                let value = f64::from(component) / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        for color in [ACCENT, MUTED, PENDING, ERROR] {
            let value = luminance(color);
            assert!((value + 0.05) / 0.05 >= 4.5, "dark contrast: {color:?}");
            assert!(1.05 / (value + 0.05) >= 4.5, "light contrast: {color:?}");
        }
        assert!((luminance(SELECTED_TEXT) + 0.05) / (luminance(SELECTED) + 0.05) >= 4.5);
    }

    #[test]
    fn navigation_editing_save_and_quit_use_the_same_state_machine() {
        let (_root, mut app) = app();
        select(&mut app, "search.limit");
        app.key(key(KeyCode::Enter));
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.paste("12");
        app.key(key(KeyCode::Enter));
        assert!(app.document.dirty());
        app.key(key(KeyCode::Char('q')));
        assert!(app.confirm_quit && !app.quit);
        app.key(key(KeyCode::Esc));
        assert!(!app.confirm_quit);
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(!app.document.dirty() && app.document.path.is_file());
        app.key(key(KeyCode::Char('q')));
        assert!(app.quit);
    }

    #[test]
    fn unicode_cursor_cancel_and_release_events_do_not_corrupt_input() {
        let (_root, mut app) = app();
        select(&mut app, "embedding.model");
        app.key(key(KeyCode::Enter));
        app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.paste("模型🙂");
        app.key(key(KeyCode::Left));
        app.key(key(KeyCode::Backspace));
        assert_eq!(app.edit.as_ref().unwrap().input, "模🙂");
        let release = KeyEvent {
            kind: KeyEventKind::Release,
            ..key(KeyCode::Char('x'))
        };
        app.key(release);
        assert_eq!(app.edit.as_ref().unwrap().input, "模🙂");
        app.key(key(KeyCode::Esc));
        assert!(!app.document.dirty());
    }

    #[test]
    fn invalid_save_stays_open_and_discard_does_not_create_a_file() {
        let (_root, mut app) = app();
        select(&mut app, "search.limit");
        app.begin_edit();
        app.edit.as_mut().unwrap().input = "0".into();
        app.edit.as_mut().unwrap().cursor = 1;
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(app.failed && !app.quit && app.document.dirty());
        assert!(!app.document.path.exists());
        app.key(key(KeyCode::Char('q')));
        app.key(key(KeyCode::Char('d')));
        assert!(app.quit && !app.document.path.exists());
    }

    #[test]
    fn rendering_has_fields_help_validation_and_a_small_terminal_fallback() {
        let (_root, mut app) = app();
        let screen = screenshot(&mut app, 110, 32);
        assert!(
            screen.contains("SolaScope")
                && screen.contains("Embedding")
                && screen.contains("provider")
        );
        app.key(key(KeyCode::Char('?')));
        assert!(screenshot(&mut app, 110, 32).contains("Keyboard help"));
        app.key(key(KeyCode::Esc));
        select(&mut app, "search.limit");
        app.begin_edit();
        assert!(screenshot(&mut app, 110, 32).contains("Edit search.limit"));
        assert!(screenshot(&mut app, 40, 10).contains("Resize to at least"));
    }

    #[test]
    fn booleans_toggle_and_reset_removes_only_the_selected_override() {
        let (_root, mut app) = app();
        select(&mut app, "privacy.remote_opt_in");
        app.begin_edit();
        assert_eq!(app.document.input(&app.selected().unwrap()), "false");
        app.key(key(KeyCode::Char('r')));
        assert!(app.document.item(&app.selected().unwrap()).is_none());
    }
}
