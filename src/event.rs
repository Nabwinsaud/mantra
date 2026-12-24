use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::{
    action::{Action, Motion, Operator},
    app::{Focus, Keymap, Mode},
};

#[cfg(test)]
pub fn map_key_event(
    key: KeyEvent,
    sequence: &mut Option<char>,
    mode: Mode,
    focus: Focus,
    help_visible: bool,
    overlay_active: bool,
) -> Option<Action> {
    map_key(
        key,
        sequence,
        mode,
        focus,
        help_visible,
        overlay_active,
        Keymap::Vim,
    )
}

/// Standard-keymap shortcuts that work from every panel.
fn standard_global_key(key: KeyEvent) -> Option<Action> {
    if !key.modifiers.contains(KeyModifiers::CONTROL) {
        return None;
    }
    match key.code {
        KeyCode::Char('w') => Some(Action::RequestCloseQueryTab),
        KeyCode::Char('o') => Some(Action::OpenSavedQueryFinder),
        KeyCode::Char('r') => Some(Action::OpenHistoryFinder),
        KeyCode::Char('t') => Some(Action::OpenTableFinder),
        KeyCode::Char('p') => Some(Action::OpenCommandPalette),
        KeyCode::Char('n') => Some(Action::NewQueryTab),
        _ => None,
    }
}

/// Standard-keymap shortcuts in the SQL editor, which is always in INSERT mode there.
fn standard_editor_key(key: KeyEvent) -> Option<Action> {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => Some(Action::DismissCompletion),
        KeyCode::Char('z') if control => Some(Action::Undo),
        KeyCode::Char('Z') if control => Some(Action::Redo),
        KeyCode::Char('y') if control => Some(Action::Redo),
        // VS Code habits: Ctrl-W closes the tab, Ctrl-/ toggles a comment.
        KeyCode::Char('w') if control => Some(Action::RequestCloseQueryTab),
        KeyCode::Char('/' | '_' | '7') if control => Some(Action::ToggleComment),
        KeyCode::Up => Some(Action::CompletionUpOrMoveUp),
        KeyCode::Down => Some(Action::CompletionDownOrMoveDown),
        _ => standard_global_key(key),
    }
}

/// Rows one page key moves in results; about one screen on a typical terminal.
const RESULT_PAGE: isize = 20;

pub fn map_key(
    key: KeyEvent,
    sequence: &mut Option<char>,
    mode: Mode,
    focus: Focus,
    help_visible: bool,
    overlay_active: bool,
    keymap: Keymap,
) -> Option<Action> {
    if key.kind != KeyEventKind::Press {
        return None;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        *sequence = None;
        return Some(Action::Interrupt);
    }

    if help_visible {
        *sequence = None;
        return match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::F(1) => {
                Some(Action::ToggleHelp)
            }
            _ => None,
        };
    }

    if overlay_active {
        *sequence = None;
        return match (key.modifiers, key.code) {
            (modifiers, KeyCode::Enter) if modifiers.contains(KeyModifiers::CONTROL) => None,
            (_, KeyCode::Esc) => Some(Action::OverlayCancel),
            (_, KeyCode::Enter) => Some(Action::OverlayAccept),
            (_, KeyCode::Backspace) => Some(Action::OverlayBackspace),
            (modifiers, KeyCode::Char('n')) if modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::OverlayNext)
            }
            (modifiers, KeyCode::Char('p')) if modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::OverlayPrevious)
            }
            (modifiers, KeyCode::Char('d')) if modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::OverlayDelete)
            }
            (modifiers, KeyCode::Char('u')) if modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::OverlayClear)
            }
            (_, KeyCode::Down) => Some(Action::OverlayNext),
            (_, KeyCode::Up) => Some(Action::OverlayPrevious),
            (modifiers, KeyCode::Char(character))
                if modifiers
                    .intersection(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    .is_empty() =>
            {
                Some(Action::OverlayInsert(character))
            }
            _ => None,
        };
    }

    let mode = if focus == Focus::Editor {
        mode
    } else {
        Mode::Normal
    };
    // Function keys reach the app in every terminal; Ctrl-Enter needs the kitty keyboard
    // protocol, which macOS Terminal.app and default iTerm2 do not speak.
    // Ctrl-Shift-P (VS Code habit) opens the palette from anywhere, INSERT mode included.
    // Terminals with the kitty protocol report it as `P` (sometimes `p` + SHIFT).
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && (key.code == KeyCode::Char('P')
            || (key.code == KeyCode::Char('p') && key.modifiers.contains(KeyModifiers::SHIFT)))
    {
        *sequence = None;
        return Some(Action::OpenCommandPalette);
    }
    let function_key = match key.code {
        KeyCode::F(1) => Some(Action::ToggleHelp),
        KeyCode::F(5) => Some(Action::RunQuery),
        KeyCode::F(6) => Some(Action::RunBufferTransaction),
        KeyCode::F(7) => Some(Action::ExplainQuery),
        _ => None,
    };
    if function_key.is_some() {
        *sequence = None;
        return function_key;
    }
    if keymap == Keymap::Standard {
        let action = if focus == Focus::Editor {
            standard_editor_key(key)
        } else {
            standard_global_key(key)
        };
        if action.is_some() {
            *sequence = None;
            return action;
        }
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        let shared = match key.code {
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(Action::RunBufferTransaction)
            }
            KeyCode::Enter => Some(Action::RunQuery),
            KeyCode::Char('h') | KeyCode::Left => Some(Action::FocusLeft),
            KeyCode::Char('l') | KeyCode::Right => Some(Action::FocusRight),
            KeyCode::Char('k') | KeyCode::Up => Some(Action::FocusUp),
            KeyCode::Char('j') | KeyCode::Down => Some(Action::FocusDown),
            KeyCode::Char('s') => Some(Action::SaveQuery),
            // Ctrl-W deletes a word in vim INSERT mode, so it closes tabs everywhere else.
            KeyCode::Char('w') if mode != Mode::Insert => Some(Action::RequestCloseQueryTab),
            _ => None,
        };
        if shared.is_some() {
            *sequence = None;
            return shared;
        }
    }
    if mode == Mode::Normal {
        if matches!(*sequence, Some(' ' | 'f' | 'b' | 'D')) {
            return map_leader_key(key, sequence);
        }
        if key.code == KeyCode::Char(' ') && key.modifiers.is_empty() {
            *sequence = Some(' ');
            return None;
        }
    }

    if mode == Mode::Insert && key.code == KeyCode::Tab && key.modifiers.is_empty() {
        return Some(Action::AcceptCompletionOrIndent);
    }

    if mode == Mode::Insert
        && key.code == KeyCode::Backspace
        && key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return Some(Action::DeleteWordBackward);
    }

    if mode == Mode::Insert && key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('w') => Some(Action::DeleteWordBackward),
            // macOS terminals send Cmd-Left/Right/Backspace as Ctrl-A/E/U.
            KeyCode::Char('a') => Some(Action::MoveLineStart),
            KeyCode::Char('e') => Some(Action::MoveLineEnd),
            KeyCode::Char('u') => Some(Action::DeleteToLineStart),
            // Ctrl-/ arrives as `/`, `_` or `7` depending on the terminal.
            KeyCode::Char('/' | '_' | '7') => Some(Action::ToggleComment),
            KeyCode::Char(' ') => Some(Action::TriggerCompletion),
            KeyCode::Char('n') => Some(Action::NextCompletion),
            KeyCode::Char('p') => Some(Action::PreviousCompletion),
            _ => None,
        };
    }

    if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
        return Some(
            if key.modifiers.contains(KeyModifiers::SHIFT) || key.code == KeyCode::BackTab {
                Action::FocusPrevious
            } else {
                Action::FocusNext
            },
        );
    }

    if focus != Focus::Editor
        && key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        *sequence = None;
        return match key.code {
            KeyCode::Char('n') if key.modifiers == KeyModifiers::CONTROL => Some(Action::MoveDown),
            KeyCode::Char('p') if key.modifiers == KeyModifiers::CONTROL => Some(Action::MoveUp),
            KeyCode::Char(page @ ('d' | 'u' | 'f' | 'b'))
                if focus == Focus::Results && key.modifiers == KeyModifiers::CONTROL =>
            {
                Some(Action::MoveResultRows(match page {
                    'd' => RESULT_PAGE / 2,
                    'u' => -RESULT_PAGE / 2,
                    'f' => RESULT_PAGE,
                    _ => -RESULT_PAGE,
                }))
            }
            _ => None,
        };
    }

    if focus == Focus::Results {
        if let Some(pending) = sequence.take() {
            match (pending, key.code) {
                ('y', KeyCode::Char('y')) => return Some(Action::YankResultRow),
                ('y', KeyCode::Char('a')) => return Some(Action::YankTableAiPrompt),
                ('y', KeyCode::Char('c')) => return Some(Action::YankResultColumn),
                ('d', KeyCode::Char('d')) => return Some(Action::RequestDeleteResultRow),
                ('g', KeyCode::Char('g')) => return Some(Action::MoveResultRows(isize::MIN)),
                _ => {}
            }
        }
        return match key.code {
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::MoveDown)
            }
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::MoveUp)
            }
            KeyCode::Char('G') | KeyCode::End => Some(Action::MoveResultRows(isize::MAX)),
            KeyCode::Home => Some(Action::MoveResultRows(isize::MIN)),
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                *sequence = Some('g');
                None
            }
            KeyCode::PageDown => Some(Action::MoveResultRows(RESULT_PAGE)),
            KeyCode::PageUp => Some(Action::MoveResultRows(-RESULT_PAGE)),
            KeyCode::Char('p') if key.modifiers.is_empty() => Some(Action::PreviewInspectedTable),
            KeyCode::Char('[') => Some(Action::PreviousInspectorSection),
            KeyCode::Char(']') => Some(Action::NextInspectorSection),
            KeyCode::Char('y') => {
                *sequence = Some('y');
                Some(Action::YankResultCell)
            }
            KeyCode::Char('d') => {
                *sequence = Some('d');
                None
            }
            KeyCode::Char('e') => Some(Action::EditResultCell),
            KeyCode::Char('r') => Some(Action::ViewResultRecord),
            KeyCode::Char('s') => Some(Action::SortResults),
            KeyCode::Char('/') => Some(Action::StartResultFilter),
            KeyCode::Char('x') => Some(Action::OpenExportMenu),
            KeyCode::Enter | KeyCode::Char('v') => Some(Action::ViewResultCell),
            KeyCode::Left | KeyCode::Char('h') => Some(Action::MoveLeft),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::MoveDown),
            KeyCode::Up | KeyCode::Char('k') => Some(Action::MoveUp),
            KeyCode::Right | KeyCode::Char('l') => Some(Action::MoveRight),
            KeyCode::Char('1') => Some(Action::FocusExplorer),
            KeyCode::Char('2') => Some(Action::FocusEditor),
            KeyCode::Char('3') => Some(Action::FocusResults),
            KeyCode::Esc => Some(Action::CloseInspector),
            KeyCode::Char(':') => Some(Action::OpenCommandPalette),
            KeyCode::Char('?') | KeyCode::F(1) => Some(Action::ToggleHelp),
            KeyCode::Char('q') => Some(Action::Quit),
            _ => None,
        };
    }

    if focus == Focus::Explorer {
        *sequence = None;
        return match key.code {
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::MoveDown)
            }
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::MoveUp)
            }
            KeyCode::Left | KeyCode::Char('h') => Some(Action::MoveLeft),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::MoveDown),
            KeyCode::Up | KeyCode::Char('k') => Some(Action::MoveUp),
            KeyCode::Right | KeyCode::Char('l') => Some(Action::MoveRight),
            KeyCode::Enter => Some(Action::Activate),
            KeyCode::Char('s') => Some(Action::InspectSelectedTable),
            KeyCode::Char(':') => Some(Action::OpenCommandPalette),
            KeyCode::Char('1') => Some(Action::FocusExplorer),
            KeyCode::Char('2') => Some(Action::FocusEditor),
            KeyCode::Char('3') => Some(Action::FocusResults),
            KeyCode::Char('?') | KeyCode::F(1) => Some(Action::ToggleHelp),
            KeyCode::Char('q') => Some(Action::Quit),
            _ => None,
        };
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('r') if mode == Mode::Normal => Some(Action::Redo),
            KeyCode::Char('/' | '_' | '7') if focus == Focus::Editor => Some(Action::ToggleComment),
            KeyCode::Char('n') if focus == Focus::Editor => Some(Action::NewQueryTab),
            KeyCode::Char('n') => Some(Action::MoveDown),
            KeyCode::Char('p') => Some(Action::MoveUp),
            _ => None,
        };
    }

    if mode == Mode::Insert {
        return match key.code {
            KeyCode::Esc => Some(Action::EnterNormalMode),
            KeyCode::Enter => Some(Action::AcceptCompletion),
            KeyCode::Backspace => Some(Action::Backspace),
            KeyCode::Delete => Some(Action::DeleteCharacter),
            KeyCode::Home => Some(Action::MoveLineStart),
            KeyCode::End => Some(Action::MoveLineEnd),
            KeyCode::Left if key.modifiers.contains(KeyModifiers::ALT) => {
                Some(Action::MoveWordBackward)
            }
            KeyCode::Right if key.modifiers.contains(KeyModifiers::ALT) => {
                Some(Action::MoveWordForward)
            }
            // Option-Left/Right arrive as Alt-B/F in most macOS terminals.
            KeyCode::Char('b') if key.modifiers.contains(KeyModifiers::ALT) => {
                Some(Action::MoveWordBackward)
            }
            KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::ALT) => {
                Some(Action::MoveWordForward)
            }
            KeyCode::Left => Some(Action::MoveLeft),
            KeyCode::Right => Some(Action::MoveRight),
            KeyCode::Up => Some(Action::MoveUp),
            KeyCode::Down => Some(Action::MoveDown),
            KeyCode::Char(character)
                if key
                    .modifiers
                    .intersection(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    .is_empty() =>
            {
                Some(Action::Insert(character))
            }
            _ => None,
        };
    }

    if mode == Mode::Visual {
        *sequence = None;
        return match key.code {
            KeyCode::Esc | KeyCode::Char('v') => Some(Action::EnterNormalMode),
            KeyCode::Char('d') | KeyCode::Char('x') => Some(Action::DeleteSelection),
            KeyCode::Char('y') => Some(Action::YankSelection),
            KeyCode::Left | KeyCode::Char('h') => Some(Action::MoveLeft),
            KeyCode::Down | KeyCode::Char('j') => Some(Action::MoveDown),
            KeyCode::Up | KeyCode::Char('k') => Some(Action::MoveUp),
            KeyCode::Right | KeyCode::Char('l') => Some(Action::MoveRight),
            KeyCode::Char('w') => Some(Action::MoveWordForward),
            KeyCode::Char('b') => Some(Action::MoveWordBackward),
            KeyCode::Char('e') => Some(Action::MoveWordEnd),
            KeyCode::Char('0') => Some(Action::MoveLineStart),
            KeyCode::Char('$') => Some(Action::MoveLineEnd),
            _ => None,
        };
    }

    if let Some(pending) = sequence.take() {
        if let Some(operator) = operator_of(pending) {
            return operator_key(operator, pending, key.code, sequence);
        }
        if let Some((operator, scope)) = text_object_of(pending) {
            return match (scope, key.code) {
                ('i', KeyCode::Char('w')) => Some(Action::Operate(operator, Motion::InnerWord)),
                ('a', KeyCode::Char('w')) => Some(Action::Operate(operator, Motion::AWord)),
                ('g', KeyCode::Char('g')) => Some(Action::Operate(operator, Motion::ToStart)),
                _ => None,
            };
        }
        return match (pending, key.code) {
            ('g', KeyCode::Char('g')) => Some(Action::GoToFirstLine),
            ('g', KeyCode::Char('t')) => Some(Action::NextQueryTab),
            ('g', KeyCode::Char('T')) => Some(Action::PreviousQueryTab),
            ('g', KeyCode::Char('c')) => {
                *sequence = Some('#');
                None
            }
            ('#', KeyCode::Char('c')) => Some(Action::ToggleComment),
            _ => None,
        };
    }

    match key.code {
        KeyCode::Char(' ') => {
            *sequence = Some(' ');
            None
        }
        KeyCode::Char('i') => Some(Action::EnterInsertMode),
        KeyCode::Char(':') => Some(Action::OpenCommandPalette),
        KeyCode::Char('v') => Some(Action::EnterVisualMode),
        KeyCode::Char('u') => Some(Action::Undo),
        KeyCode::Char('o') => Some(Action::OpenLineBelow),
        KeyCode::Char('O') => Some(Action::OpenLineAbove),
        KeyCode::Char('a') => Some(Action::AppendAfterCursor),
        KeyCode::Char('A') => Some(Action::AppendLineEnd),
        KeyCode::Char('I') => Some(Action::InsertLineStart),
        KeyCode::Char('x') => Some(Action::DeleteCharacter),
        KeyCode::Char('0') => Some(Action::MoveLineStart),
        KeyCode::Char('^') => Some(Action::MoveFirstNonBlank),
        KeyCode::Char('$') => Some(Action::MoveLineEnd),
        KeyCode::Char('w') => Some(Action::MoveWordForward),
        KeyCode::Char('b') => Some(Action::MoveWordBackward),
        KeyCode::Char('e') => Some(Action::MoveWordEnd),
        KeyCode::Char('G') => Some(Action::GoToLastLine),
        KeyCode::Char('[') => Some(Action::PreviousInspectorSection),
        KeyCode::Char(']') => Some(Action::NextInspectorSection),
        KeyCode::Char('p') if focus == Focus::Editor => Some(Action::PasteAfter),
        KeyCode::Char('P') if focus == Focus::Editor => Some(Action::PasteBefore),
        KeyCode::Char('p') => Some(Action::PreviewInspectedTable),
        KeyCode::Char('D') => Some(Action::Operate(Operator::Delete, Motion::LineEnd)),
        KeyCode::Char('C') => Some(Action::Operate(Operator::Change, Motion::LineEnd)),
        KeyCode::Char('Y') => Some(Action::Operate(Operator::Yank, Motion::Line)),
        KeyCode::Char(pending @ ('c' | 'y')) if focus == Focus::Editor => {
            *sequence = Some(pending);
            None
        }
        KeyCode::Esc => Some(Action::CloseInspector),
        KeyCode::Char('g') => {
            *sequence = Some('g');
            None
        }
        KeyCode::Char('d') => {
            *sequence = Some('d');
            None
        }
        KeyCode::Char('1') => Some(Action::FocusExplorer),
        KeyCode::Char('2') => Some(Action::FocusEditor),
        KeyCode::Char('3') => Some(Action::FocusResults),
        KeyCode::Enter => Some(Action::Activate),
        KeyCode::Char('?') | KeyCode::F(1) => Some(Action::ToggleHelp),
        KeyCode::Char('q') => Some(Action::Quit),
        KeyCode::Left | KeyCode::Char('h') => Some(Action::MoveLeft),
        KeyCode::Down | KeyCode::Char('j') => Some(Action::MoveDown),
        KeyCode::Up | KeyCode::Char('k') => Some(Action::MoveUp),
        KeyCode::Right | KeyCode::Char('l') => Some(Action::MoveRight),
        _ => None,
    }
}

/// The pending key of a vim operator: `d`, `c`, `y`.
fn operator_of(pending: char) -> Option<Operator> {
    match pending {
        'd' => Some(Operator::Delete),
        'c' => Some(Operator::Change),
        'y' => Some(Operator::Yank),
        _ => None,
    }
}

// An operator followed by `i`, `a` or `g` waits for one more key; these private-use
// characters remember which operator and which of the three.
const TEXT_OBJECTS: [(char, Operator, char); 9] = [
    ('\u{e000}', Operator::Delete, 'i'),
    ('\u{e001}', Operator::Delete, 'a'),
    ('\u{e002}', Operator::Delete, 'g'),
    ('\u{e003}', Operator::Change, 'i'),
    ('\u{e004}', Operator::Change, 'a'),
    ('\u{e005}', Operator::Change, 'g'),
    ('\u{e006}', Operator::Yank, 'i'),
    ('\u{e007}', Operator::Yank, 'a'),
    ('\u{e008}', Operator::Yank, 'g'),
];

fn text_object_of(pending: char) -> Option<(Operator, char)> {
    TEXT_OBJECTS
        .iter()
        .find(|(code, _, _)| *code == pending)
        .map(|(_, operator, scope)| (*operator, *scope))
}

/// The key after `d`, `c` or `y`: a motion, the same key again for the whole line, or the
/// start of a text object (`iw`, `aw`) or `gg`.
fn operator_key(
    operator: Operator,
    pending: char,
    code: KeyCode,
    sequence: &mut Option<char>,
) -> Option<Action> {
    let motion = match code {
        KeyCode::Char(character) if character == pending => Motion::Line,
        KeyCode::Char('w') => Motion::WordForward,
        KeyCode::Char('e') => Motion::WordEnd,
        KeyCode::Char('b') => Motion::WordBackward,
        KeyCode::Char('$') => Motion::LineEnd,
        KeyCode::Char('0') => Motion::LineStart,
        KeyCode::Char('G') => Motion::ToEnd,
        KeyCode::Char(scope @ ('i' | 'a' | 'g')) => {
            *sequence = TEXT_OBJECTS
                .iter()
                .find(|(_, candidate, object)| *candidate == operator && *object == scope)
                .map(|(code, _, _)| *code);
            return None;
        }
        _ => return None,
    };
    Some(Action::Operate(operator, motion))
}

fn map_leader_key(key: KeyEvent, sequence: &mut Option<char>) -> Option<Action> {
    let pending = sequence.take()?;
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return None;
    }
    match (pending, key.code) {
        (' ', KeyCode::Char('f')) => {
            *sequence = Some('f');
            None
        }
        (' ', KeyCode::Char('b')) => {
            *sequence = Some('b');
            None
        }
        (' ', KeyCode::Char('d')) => {
            *sequence = Some('D');
            None
        }
        (' ', KeyCode::Char('r')) => Some(Action::RunQuery),
        (' ', KeyCode::Char('R')) => Some(Action::RunBufferTransaction),
        (' ', KeyCode::Char('t')) => Some(Action::OpenThemePicker),
        (' ', KeyCode::Char('F')) => Some(Action::FormatStatement),
        (' ', KeyCode::Char('x')) => Some(Action::ExplainQuery),
        (' ', KeyCode::Char('X')) => Some(Action::ExplainAnalyzeQuery),
        ('D', KeyCode::Char('h')) => Some(Action::HealthCheck),
        (' ', KeyCode::Char('n')) => Some(Action::NewQueryTab),
        (' ', KeyCode::Char('e')) => Some(Action::ToggleExplorer),
        (' ', KeyCode::Char('c')) => Some(Action::Reconnect),
        (' ', KeyCode::Char(' ')) => Some(Action::OpenCommandPalette),
        (' ', KeyCode::Char('C')) => Some(Action::OpenConnections),
        (' ', KeyCode::Char('?')) => Some(Action::ToggleHelp),
        ('f', KeyCode::Char('f')) => Some(Action::OpenSavedQueryFinder),
        ('f', KeyCode::Char('h')) => Some(Action::OpenHistoryFinder),
        ('f', KeyCode::Char('s')) => Some(Action::SaveQueryAs),
        ('f', KeyCode::Char('t')) => Some(Action::OpenTableFinder),
        ('f', KeyCode::Char('g')) => Some(Action::OpenCommandPalette),
        ('D', KeyCode::Char('v')) => Some(Action::OpenSchemaDiagram),
        ('b', KeyCode::Char('d')) => Some(Action::RequestCloseQueryTab),
        ('b', KeyCode::Char('n')) => Some(Action::NextQueryTab),
        ('b', KeyCode::Char('p')) => Some(Action::PreviousQueryTab),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vim_operators_motions_and_text_objects() {
        let keys = |typed: &str| {
            let mut sequence = None;
            let mut last = None;
            for character in typed.chars() {
                last = map_key(
                    KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                    Keymap::Vim,
                );
            }
            last
        };
        let operate = |operator, motion| Some(Action::Operate(operator, motion));
        assert_eq!(keys("dd"), operate(Operator::Delete, Motion::Line));
        assert_eq!(keys("dw"), operate(Operator::Delete, Motion::WordForward));
        assert_eq!(keys("dG"), operate(Operator::Delete, Motion::ToEnd));
        assert_eq!(keys("dgg"), operate(Operator::Delete, Motion::ToStart));
        assert_eq!(keys("ciw"), operate(Operator::Change, Motion::InnerWord));
        assert_eq!(keys("daw"), operate(Operator::Delete, Motion::AWord));
        assert_eq!(keys("yy"), operate(Operator::Yank, Motion::Line));
        assert_eq!(keys("c$"), operate(Operator::Change, Motion::LineEnd));
        assert_eq!(keys("D"), operate(Operator::Delete, Motion::LineEnd));
        assert_eq!(keys("C"), operate(Operator::Change, Motion::LineEnd));
        assert_eq!(keys("p"), Some(Action::PasteAfter));
        for keymap in [Keymap::Vim, Keymap::Standard] {
            let press = |code, modifiers| KeyEvent::new(code, modifiers);
            let map = |key, sequence: &mut Option<char>| {
                map_key(
                    key,
                    sequence,
                    Mode::Normal,
                    Focus::Results,
                    false,
                    false,
                    keymap,
                )
            };
            let mut sequence = None;
            for (key, rows) in [
                (press(KeyCode::Char('G'), KeyModifiers::SHIFT), isize::MAX),
                (press(KeyCode::End, KeyModifiers::NONE), isize::MAX),
                (press(KeyCode::Home, KeyModifiers::NONE), isize::MIN),
                (press(KeyCode::PageDown, KeyModifiers::NONE), RESULT_PAGE),
                (
                    press(KeyCode::Char('d'), KeyModifiers::CONTROL),
                    RESULT_PAGE / 2,
                ),
                (
                    press(KeyCode::Char('u'), KeyModifiers::CONTROL),
                    -RESULT_PAGE / 2,
                ),
            ] {
                assert_eq!(
                    map(key, &mut sequence),
                    Some(Action::MoveResultRows(rows)),
                    "{keymap:?} {key:?}"
                );
            }
            let g = press(KeyCode::Char('g'), KeyModifiers::NONE);
            assert_eq!(map(g, &mut sequence), None);
            assert_eq!(
                map(g, &mut sequence),
                Some(Action::MoveResultRows(isize::MIN)),
                "{keymap:?} gg"
            );
        }
        for keymap in [Keymap::Vim, Keymap::Standard] {
            let mut sequence = None;
            let press = |code, modifiers| KeyEvent::new(code, modifiers);
            for (key, action) in [
                (
                    press(KeyCode::Char('a'), KeyModifiers::CONTROL),
                    Action::MoveLineStart,
                ),
                (
                    press(KeyCode::Char('e'), KeyModifiers::CONTROL),
                    Action::MoveLineEnd,
                ),
                (
                    press(KeyCode::Char('u'), KeyModifiers::CONTROL),
                    Action::DeleteToLineStart,
                ),
                (
                    press(KeyCode::Char('b'), KeyModifiers::ALT),
                    Action::MoveWordBackward,
                ),
                (
                    press(KeyCode::Char('f'), KeyModifiers::ALT),
                    Action::MoveWordForward,
                ),
            ] {
                let mapped = map_key(
                    key,
                    &mut sequence,
                    Mode::Insert,
                    Focus::Editor,
                    false,
                    false,
                    keymap,
                );
                assert_eq!(mapped, Some(action), "{keymap:?} {key:?}");
            }
        }
        assert_eq!(keys("P"), Some(Action::PasteBefore));
        assert_eq!(keys("gcc"), Some(Action::ToggleComment));
        assert_eq!(keys("gg"), Some(Action::GoToFirstLine));
        assert_eq!(keys(" F"), Some(Action::FormatStatement));
    }

    #[test]
    fn control_w_closes_tabs_and_f5_runs_in_every_terminal() {
        let press = |code, modifiers, mode, keymap| {
            map_key(
                KeyEvent::new(code, modifiers),
                &mut None,
                mode,
                Focus::Editor,
                false,
                false,
                keymap,
            )
        };
        assert_eq!(
            press(
                KeyCode::Char('w'),
                KeyModifiers::CONTROL,
                Mode::Insert,
                Keymap::Standard
            ),
            Some(Action::RequestCloseQueryTab)
        );
        assert_eq!(
            press(
                KeyCode::Char('w'),
                KeyModifiers::CONTROL,
                Mode::Insert,
                Keymap::Vim
            ),
            Some(Action::DeleteWordBackward)
        );
        assert_eq!(
            press(
                KeyCode::Backspace,
                KeyModifiers::ALT,
                Mode::Insert,
                Keymap::Standard
            ),
            Some(Action::DeleteWordBackward)
        );
        for mode in [Mode::Insert, Mode::Normal] {
            assert_eq!(
                press(KeyCode::Char('/'), KeyModifiers::CONTROL, mode, Keymap::Vim),
                Some(Action::ToggleComment)
            );
        }
        for keymap in [Keymap::Vim, Keymap::Standard] {
            for focus in [Focus::Explorer, Focus::Editor, Focus::Results] {
                for mode in [Mode::Normal, Mode::Insert] {
                    for key in [
                        KeyEvent::new(KeyCode::Char('P'), KeyModifiers::CONTROL),
                        KeyEvent::new(
                            KeyCode::Char('P'),
                            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                        ),
                        KeyEvent::new(
                            KeyCode::Char('p'),
                            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                        ),
                    ] {
                        assert_eq!(
                            map_key(key, &mut None, mode, focus, false, false, keymap),
                            Some(Action::OpenCommandPalette)
                        );
                    }
                }
            }
        }
        let mut sequence = Some('f');
        assert_eq!(
            map_key(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
                Keymap::Vim,
            ),
            Some(Action::OpenCommandPalette)
        );
        // Vim keeps plain Ctrl-P as "up"; Ctrl-Shift-P (above) is its palette key.
        for focus in [Focus::Explorer, Focus::Editor, Focus::Results] {
            assert_eq!(
                map_key(
                    KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
                    &mut None,
                    Mode::Normal,
                    focus,
                    false,
                    false,
                    Keymap::Vim,
                ),
                Some(Action::MoveUp)
            );
            assert_eq!(
                map_key(
                    KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
                    &mut None,
                    Mode::Insert,
                    focus,
                    false,
                    false,
                    Keymap::Standard,
                ),
                Some(Action::OpenCommandPalette)
            );
        }
        assert_eq!(
            map_key(
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
                &mut None,
                Mode::Insert,
                Focus::Editor,
                false,
                false,
                Keymap::Vim,
            ),
            Some(Action::PreviousCompletion)
        );
        assert_eq!(
            map_key(
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                &mut None,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
                Keymap::Vim,
            ),
            Some(Action::RequestCloseQueryTab)
        );
        assert_eq!(
            map_key(
                KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE),
                &mut None,
                Mode::Insert,
                Focus::Editor,
                false,
                false,
                Keymap::Standard,
            ),
            Some(Action::RunQuery)
        );
    }

    #[test]
    fn standard_shortcuts_work_from_every_panel() {
        for focus in [Focus::Explorer, Focus::Editor, Focus::Results] {
            for (key, expected) in [
                ('n', Action::NewQueryTab),
                ('p', Action::OpenCommandPalette),
                ('w', Action::RequestCloseQueryTab),
                ('t', Action::OpenTableFinder),
            ] {
                assert_eq!(
                    map_key(
                        KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL),
                        &mut None,
                        Mode::Normal,
                        focus,
                        false,
                        false,
                        Keymap::Standard,
                    ),
                    Some(expected),
                    "{focus:?} Ctrl-{key}"
                );
            }
        }
        // Undo stays with the editor so it never changes a buffer you cannot see.
        assert_eq!(
            map_key(
                KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL),
                &mut None,
                Mode::Normal,
                Focus::Results,
                false,
                false,
                Keymap::Standard,
            ),
            None
        );
    }

    #[test]
    fn all_leader_commands_work_from_every_panel() {
        for focus in [Focus::Explorer, Focus::Editor, Focus::Results] {
            for (keys, expected) in [
                (" r", Action::RunQuery),
                (" R", Action::RunBufferTransaction),
                (" e", Action::ToggleExplorer),
                (" c", Action::Reconnect),
                (" C", Action::OpenConnections),
                ("  ", Action::OpenCommandPalette),
                (" ft", Action::OpenTableFinder),
                (" ff", Action::OpenSavedQueryFinder),
                (" fh", Action::OpenHistoryFinder),
                (" fs", Action::SaveQueryAs),
                (" dv", Action::OpenSchemaDiagram),
                (" bn", Action::NextQueryTab),
                (" bp", Action::PreviousQueryTab),
                (" bd", Action::RequestCloseQueryTab),
                (" n", Action::NewQueryTab),
                (" ?", Action::ToggleHelp),
            ] {
                let mut sequence = None;
                let mut result = None;
                for character in keys.chars() {
                    result = map_key_event(
                        KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
                        &mut sequence,
                        Mode::Normal,
                        focus,
                        false,
                        false,
                    );
                }
                assert_eq!(result, Some(expected), "{focus:?} {keys}");
                assert_eq!(sequence, None);
            }
        }
    }

    #[test]
    fn focus_shortcuts_work_in_every_mode_and_panel() {
        for focus in [Focus::Explorer, Focus::Editor, Focus::Results] {
            for mode in [Mode::Normal, Mode::Insert, Mode::Visual] {
                for (key, expected) in [
                    ('h', Action::FocusLeft),
                    ('j', Action::FocusDown),
                    ('k', Action::FocusUp),
                    ('l', Action::FocusRight),
                ] {
                    assert_eq!(
                        map_key_event(
                            KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL),
                            &mut None,
                            mode,
                            focus,
                            false,
                            false
                        ),
                        Some(expected)
                    );
                }
            }
        }
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                &mut None,
                Mode::Insert,
                Focus::Results,
                false,
                false
            ),
            Some(Action::FocusNext)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT),
                &mut None,
                Mode::Insert,
                Focus::Editor,
                false,
                false
            ),
            Some(Action::FocusPrevious)
        );
    }

    #[test]
    fn overlays_block_execution_and_escape_cancels_leaders() {
        for (help, overlay) in [(true, false), (false, true)] {
            assert_ne!(
                map_key_event(
                    KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
                    &mut None,
                    Mode::Normal,
                    Focus::Results,
                    help,
                    overlay
                ),
                Some(Action::RunQuery)
            );
        }
        let mut sequence = Some('f');
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false
            ),
            None
        );
        assert_eq!(sequence, None);
    }

    #[test]
    fn leader_r_runs_query_in_normal_mode() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            None
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::RunQuery)
        );
    }

    #[test]
    fn printable_keys_insert_only_in_insert_mode() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Insert,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::Insert('x'))
        );
    }

    #[test]
    fn visual_mode_maps_selection_commands() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::EnterVisualMode)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Visual,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::DeleteSelection)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Visual,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::YankSelection)
        );
    }

    #[test]
    fn leader_e_toggles_explorer_from_every_normal_focus() {
        for focus in [Focus::Explorer, Focus::Editor, Focus::Results] {
            let mut sequence = None;
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    focus,
                    false,
                    false,
                ),
                None
            );
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    focus,
                    false,
                    false,
                ),
                Some(Action::ToggleExplorer)
            );
        }
    }

    #[test]
    fn control_n_selects_next_completion() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Insert,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::NextCompletion)
        );
    }

    #[test]
    fn control_space_triggers_completion() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Insert,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::TriggerCompletion)
        );
    }

    #[test]
    fn dd_deletes_current_line() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            None
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::Operate(Operator::Delete, Motion::Line))
        );
    }

    #[test]
    fn inspector_shortcuts_work_with_results_focused() {
        for (key, modifiers, expected) in [
            ('p', KeyModifiers::NONE, Action::PreviewInspectedTable),
            ('[', KeyModifiers::NONE, Action::PreviousInspectorSection),
            (']', KeyModifiers::NONE, Action::NextInspectorSection),
            ('p', KeyModifiers::CONTROL, Action::MoveUp),
            ('n', KeyModifiers::CONTROL, Action::MoveDown),
        ] {
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(key), modifiers),
                    &mut None,
                    Mode::Normal,
                    Focus::Results,
                    false,
                    false,
                ),
                Some(expected),
            );
        }
    }

    #[test]
    fn result_commands_never_mutate_the_editor() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            None
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::RequestDeleteResultRow)
        );
        assert_ne!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::EnterInsertMode)
        );
    }

    #[test]
    fn result_yank_supports_cell_and_row() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::YankResultCell)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::YankResultRow)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::EditResultCell)
        );

        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::YankResultCell)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Results,
                false,
                false,
            ),
            Some(Action::YankTableAiPrompt)
        );
    }

    #[test]
    fn control_enter_runs_query() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::RunQuery)
        );
    }

    #[test]
    fn control_shift_enter_runs_buffer_as_transaction() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL | KeyModifiers::SHIFT,),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::RunBufferTransaction)
        );
    }

    #[test]
    fn leader_uppercase_r_runs_buffer_as_transaction() {
        let mut sequence = Some(' ');
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::RunBufferTransaction)
        );
    }

    #[test]
    fn control_s_saves_query_from_insert_mode() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Insert,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::SaveQuery)
        );
    }

    #[test]
    fn leader_f_opens_saved_queries_and_history() {
        for (last_key, expected) in [
            ('f', Action::OpenSavedQueryFinder),
            ('h', Action::OpenHistoryFinder),
            ('s', Action::SaveQueryAs),
        ] {
            let mut sequence = None;
            for key in [' ', 'f'] {
                assert_eq!(
                    map_key_event(
                        KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                        &mut sequence,
                        Mode::Normal,
                        Focus::Editor,
                        false,
                        false,
                    ),
                    None
                );
            }
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(last_key), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                ),
                Some(expected)
            );
        }
    }

    #[test]
    fn leader_dv_opens_schema_diagram() {
        let mut sequence = None;
        for key in [' ', 'd'] {
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                ),
                None
            );
        }
        assert_eq!(sequence, Some('D'));
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::OpenSchemaDiagram)
        );
    }

    #[test]
    fn leader_opens_table_finder_and_toggles_explorer() {
        let mut sequence = None;
        for key in [' ', 'f'] {
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                ),
                None
            );
        }
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::OpenTableFinder)
        );

        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            None
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::ToggleExplorer)
        );
    }

    #[test]
    fn overlay_captures_search_input_and_navigation() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                true,
            ),
            Some(Action::OverlayInsert('u'))
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                true,
            ),
            Some(Action::OverlayNext)
        );
    }

    #[test]
    fn gt_cycles_query_tabs() {
        for (last_key, expected) in [('t', Action::NextQueryTab), ('T', Action::PreviousQueryTab)] {
            let mut sequence = None;
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                ),
                None
            );
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(last_key), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                ),
                Some(expected)
            );
        }
    }

    #[test]
    fn control_n_opens_a_buffer_only_from_normal_editor_mode() {
        let mut sequence = None;
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::NewQueryTab)
        );
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL),
                &mut sequence,
                Mode::Normal,
                Focus::Explorer,
                false,
                false,
            ),
            Some(Action::MoveDown)
        );
    }

    #[test]
    fn leader_bd_requests_closing_the_current_buffer() {
        let mut sequence = None;
        for key in [' ', 'b'] {
            assert_eq!(
                map_key_event(
                    KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                    &mut sequence,
                    Mode::Normal,
                    Focus::Editor,
                    false,
                    false,
                ),
                None
            );
        }
        assert_eq!(
            map_key_event(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                &mut sequence,
                Mode::Normal,
                Focus::Editor,
                false,
                false,
            ),
            Some(Action::RequestCloseQueryTab)
        );
    }
}
