use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::client::StatusResponse;

/// Severity level for activity log events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// A single event in the activity log.
#[derive(Debug, Clone)]
pub struct ActivityEvent {
    pub timestamp: String,
    pub message: String,
    pub level: EventLevel,
}

/// Available views in the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    Dashboard,
    WorkerDetail,
    Ideas,
    Registry,
    History,
    Failures,
    Research,
    MergeQueue,
}

impl View {
    /// Numeric tag used by the background HTTP poller (via AtomicU8).
    pub fn as_u8(self) -> u8 {
        match self {
            View::Dashboard => 1,
            View::WorkerDetail => 2,
            View::Ideas => 3,
            View::Registry => 4,
            View::History => 5,
            View::Failures => 6,
            View::Research => 7,
            View::MergeQueue => 8,
        }
    }
}

/// Commands that can be dispatched to the daemon or handled by the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCommand {
    Run,
    Pause,
    Stop,
    NextProject,
    PrevProject,
}

/// State for inline text input (e.g., adding an idea).
#[derive(Debug, Clone)]
pub struct InputState {
    pub prompt: String,
    pub buffer: String,
    pub cursor: usize,
    pub field_index: usize,
    pub fields: Vec<String>,
}

/// Actions the TUI can dispatch to the daemon.
#[derive(Debug, Clone)]
pub enum UserAction {
    SetPriority { idea_id: String, priority: i32 },
    DeleteIdea { idea_id: String },
    AddIdea { title: String, description: String },
    RetryIdea { idea_id: String },
    SetAxisWeight { axis: String, weight: u32 },
    ToggleMergeMode,
    ApproveMerge { idea_id: String },
    RejectMerge { idea_id: String },
}

/// Main application state for the TUI.
pub struct App {
    /// Currently active view.
    pub current_view: View,
    /// Set to `true` when the user wants to quit.
    pub should_quit: bool,
    /// Latest status fetched from the daemon (if any).
    pub status: Option<StatusResponse>,
    /// True when ':' command bar is active.
    pub command_mode: bool,
    /// Current command text being typed.
    pub command_input: String,
    /// True when '?' help overlay is shown.
    pub help_visible: bool,
    /// Per-view scroll offsets.
    scroll_offsets: HashMap<View, usize>,
    /// Whether the daemon connection is healthy.
    pub connection_ok: bool,
    /// Activity log (ring buffer, max 200 events).
    pub activity_log: Vec<ActivityEvent>,
    /// Ideas fetched from the daemon.
    pub ideas: Vec<serde_json::Value>,
    /// Agents fetched from the daemon registry.
    pub agents: Vec<serde_json::Value>,
    /// History text fetched from the daemon.
    pub history_text: String,
    /// Failure records fetched from the daemon.
    pub failures: Vec<serde_json::Value>,
    /// Active input mode state (None when not in input mode).
    pub input_mode: Option<InputState>,
    /// Steering axes fetched from the daemon.
    pub steering: Vec<serde_json::Value>,
    /// Current merge mode ("Auto" or "Manual").
    pub merge_mode: String,
    /// Pending actions to dispatch to the daemon.
    pub pending_actions: Vec<UserAction>,
    /// Name of the currently connected project.
    pub project_name: String,
    /// Total number of registered projects.
    pub project_count: usize,
    /// Current project index (1-based for display).
    pub project_index: usize,
}

impl App {
    /// Create a new app with default state (Dashboard view, not quitting).
    pub fn new() -> Self {
        Self {
            current_view: View::Dashboard,
            should_quit: false,
            status: None,
            command_mode: false,
            command_input: String::new(),
            help_visible: false,
            scroll_offsets: HashMap::new(),
            connection_ok: false,
            activity_log: Vec::new(),
            ideas: Vec::new(),
            agents: Vec::new(),
            history_text: String::new(),
            failures: Vec::new(),
            input_mode: None,
            steering: Vec::new(),
            merge_mode: "Auto".to_string(),
            pending_actions: Vec::new(),
            project_name: String::new(),
            project_count: 0,
            project_index: 0,
        }
    }

    /// Get the scroll offset for the current view.
    pub fn scroll_offset(&self) -> usize {
        self.scroll_offsets.get(&self.current_view).copied().unwrap_or(0)
    }

    /// Push an activity event, keeping the buffer at 200 max.
    pub fn push_activity(&mut self, event: ActivityEvent) {
        self.activity_log.push(event);
        if self.activity_log.len() > 200 {
            self.activity_log.remove(0);
        }
    }

    /// Reset all data state (called on project switch).
    pub fn reset_state(&mut self) {
        self.status = None;
        self.ideas.clear();
        self.agents.clear();
        self.history_text.clear();
        self.failures.clear();
        self.steering.clear();
        self.merge_mode = "Auto".to_string();
        self.scroll_offsets.clear();
        self.input_mode = None;
        self.pending_actions.clear();
        self.command_mode = false;
        self.command_input.clear();
        self.connection_ok = false;
        self.activity_log.clear();
        self.current_view = View::Dashboard;
    }

    /// Switch to a different view (preserves per-view scroll position).
    pub fn switch_view(&mut self, view: View) {
        self.current_view = view;
    }

    /// Cycle to the next view (Tab behavior).
    pub fn next_view(&mut self) {
        use View::*;
        let next = match self.current_view {
            Dashboard => WorkerDetail,
            WorkerDetail => Ideas,
            Ideas => Registry,
            Registry => History,
            History => Failures,
            Failures => Research,
            Research => MergeQueue,
            MergeQueue => Dashboard,
        };
        self.switch_view(next);
    }

    /// Cycle to the previous view (Shift+Tab behavior).
    pub fn prev_view(&mut self) {
        use View::*;
        let prev = match self.current_view {
            Dashboard => MergeQueue,
            WorkerDetail => Dashboard,
            Ideas => WorkerDetail,
            Registry => Ideas,
            History => Registry,
            Failures => History,
            Research => Failures,
            MergeQueue => Research,
        };
        self.switch_view(prev);
    }

    /// Scroll up by one line (vim 'k').
    pub fn scroll_up(&mut self) {
        let offset = self.scroll_offsets.entry(self.current_view).or_insert(0);
        *offset = offset.saturating_sub(1);
    }

    /// Scroll down by one line (vim 'j').
    pub fn scroll_down(&mut self) {
        let offset = self.scroll_offsets.entry(self.current_view).or_insert(0);
        *offset = offset.saturating_add(1);
    }

    /// Execute the current command and clear command mode.
    ///
    /// Returns an optional `AppCommand` to dispatch to the daemon.
    pub fn execute_command(&mut self) -> Option<AppCommand> {
        let cmd = self.command_input.trim().to_string();

        // Clear command mode
        self.command_mode = false;
        self.command_input.clear();

        match cmd.as_str() {
            "run" | "r" => Some(AppCommand::Run),
            "stop" | "s" => Some(AppCommand::Stop),
            "pause" | "p" => Some(AppCommand::Pause),
            "q" | "quit" => {
                self.should_quit = true;
                None
            }
            _ => None,
        }
    }

    /// Get the ID of the currently selected idea (based on view and scroll offset).
    fn selected_idea_id(&self) -> Option<String> {
        let idx = self.scroll_offset();
        self.ideas
            .get(idx)
            .and_then(|v| v.get("id"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }

    /// Get current priority of the selected idea.
    fn current_idea_priority(&self) -> i32 {
        let idx = self.scroll_offset();
        self.ideas
            .get(idx)
            .and_then(|v| v.get("user_priority"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32
    }

    /// Drain pending actions (called by the main loop to dispatch to daemon).
    pub fn drain_actions(&mut self) -> Vec<UserAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Handle a key event, returning an optional command to dispatch to the daemon.
    ///
    /// Key bindings:
    /// - `q` / `Esc` : quit (or cancel command mode)
    /// - `1`         : Dashboard
    /// - `2`         : WorkerDetail
    /// - `3`         : Ideas
    /// - `4`         : Registry
    /// - `5`         : History
    /// - `6`         : Failures
    /// - `7`         : Research
    /// - `8`         : MergeQueue
    /// - `Tab`       : next project
    /// - `Shift+Tab` : previous project
    /// - `j`         : scroll down
    /// - `k`         : scroll up
    /// - `g`         : jump to top
    /// - `G`         : jump to bottom
    /// - `?`         : toggle help
    /// - `:`         : enter command mode
    /// - `r`         : send Run command
    /// - `p`         : send Pause command
    /// - `s`         : send Stop command
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<AppCommand> {
        // Input mode: text entry (highest priority)
        if let Some(ref mut input) = self.input_mode {
            match key.code {
                KeyCode::Esc => {
                    self.input_mode = None;
                    return None;
                }
                KeyCode::Enter => {
                    input.fields.push(input.buffer.clone());
                    input.buffer.clear();
                    input.cursor = 0;
                    input.field_index += 1;
                    if input.field_index == 1 {
                        input.prompt = "Description: ".to_string();
                    } else {
                        // All fields collected — dispatch action
                        let title = input.fields[0].clone();
                        let desc = input.fields.get(1).cloned().unwrap_or_default();
                        self.input_mode = None;
                        self.pending_actions.push(UserAction::AddIdea {
                            title,
                            description: desc,
                        });
                    }
                    return None;
                }
                KeyCode::Backspace => {
                    if input.cursor > 0 {
                        input.cursor -= 1;
                        input.buffer.remove(input.cursor);
                    }
                    return None;
                }
                KeyCode::Char(c) => {
                    input.buffer.insert(input.cursor, c);
                    input.cursor += 1;
                    return None;
                }
                _ => {
                    return None;
                }
            }
        }

        // Command mode has different key handling
        if self.command_mode {
            match key.code {
                KeyCode::Esc => {
                    // Cancel command mode
                    self.command_mode = false;
                    self.command_input.clear();
                }
                KeyCode::Enter => {
                    // Execute command
                    return self.execute_command();
                }
                KeyCode::Backspace => {
                    // Remove last character
                    self.command_input.pop();
                }
                KeyCode::Char(c) => {
                    // Buffer the character
                    self.command_input.push(c);
                }
                _ => {}
            }
            return None;
        }

        // Tab/BackTab: project switching (before normal mode)
        match key.code {
            KeyCode::Tab => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    return Some(AppCommand::PrevProject);
                }
                return Some(AppCommand::NextProject);
            }
            KeyCode::BackTab => {
                return Some(AppCommand::PrevProject);
            }
            _ => {}
        }

        // Normal mode key handling
        match key.code {
            KeyCode::Char('q') => {
                self.should_quit = true;
            }
            KeyCode::Esc => {
                self.should_quit = true;
            }
            KeyCode::Char('1') => self.switch_view(View::Dashboard),
            KeyCode::Char('2') => self.switch_view(View::WorkerDetail),
            KeyCode::Char('3') => self.switch_view(View::Ideas),
            KeyCode::Char('4') => self.switch_view(View::Registry),
            KeyCode::Char('5') => self.switch_view(View::History),
            KeyCode::Char('6') => self.switch_view(View::Failures),
            KeyCode::Char('7') => self.switch_view(View::Research),
            KeyCode::Char('8') => self.switch_view(View::MergeQueue),
            KeyCode::Char('j') | KeyCode::Down => self.scroll_down(),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_up(),
            KeyCode::Left => self.prev_view(),
            KeyCode::Right => self.next_view(),
            KeyCode::PageDown => {
                for _ in 0..10 { self.scroll_down(); }
            }
            KeyCode::PageUp => {
                for _ in 0..10 { self.scroll_up(); }
            }
            KeyCode::Home | KeyCode::Char('g') => {
                // Jump to top
                self.scroll_offsets.insert(self.current_view, 0);
            }
            KeyCode::End | KeyCode::Char('G') => {
                // Jump to bottom — use a large-but-safe value; views clamp
                // against their actual content length.
                self.scroll_offsets.insert(self.current_view, 100_000);
            }
            KeyCode::Char('?') => {
                // Toggle help
                self.help_visible = !self.help_visible;
            }
            KeyCode::Char(':') => {
                // Enter command mode
                self.command_mode = true;
                self.command_input.clear();
            }
            // Context-sensitive action keys (Ideas view)
            KeyCode::Char('+') if self.current_view == View::Ideas => {
                if let Some(id) = self.selected_idea_id() {
                    let priority = self.current_idea_priority() + 1;
                    self.pending_actions.push(UserAction::SetPriority {
                        idea_id: id,
                        priority,
                    });
                }
            }
            KeyCode::Char('-') if self.current_view == View::Ideas => {
                if let Some(id) = self.selected_idea_id() {
                    let priority = self.current_idea_priority() - 1;
                    self.pending_actions.push(UserAction::SetPriority {
                        idea_id: id,
                        priority,
                    });
                }
            }
            KeyCode::Char('d') if self.current_view == View::Ideas => {
                if let Some(id) = self.selected_idea_id() {
                    self.pending_actions.push(UserAction::DeleteIdea { idea_id: id });
                }
            }
            KeyCode::Char('a') if self.current_view == View::Ideas => {
                self.input_mode = Some(InputState {
                    prompt: "Idea title: ".to_string(),
                    buffer: String::new(),
                    cursor: 0,
                    field_index: 0,
                    fields: Vec::new(),
                });
            }
            KeyCode::Char('R') if self.current_view == View::Ideas => {
                if let Some(id) = self.selected_idea_id() {
                    self.pending_actions.push(UserAction::RetryIdea { idea_id: id });
                }
            }
            // Context-sensitive action keys (MergeQueue view)
            KeyCode::Char('y') if self.current_view == View::MergeQueue => {
                if let Some(id) = self.selected_idea_id() {
                    self.pending_actions.push(UserAction::ApproveMerge { idea_id: id });
                }
            }
            KeyCode::Char('n') if self.current_view == View::MergeQueue => {
                if let Some(id) = self.selected_idea_id() {
                    self.pending_actions.push(UserAction::RejectMerge { idea_id: id });
                }
            }
            KeyCode::Char('m') if self.current_view == View::MergeQueue => {
                self.pending_actions.push(UserAction::ToggleMergeMode);
            }
            KeyCode::Char('r') => return Some(AppCommand::Run),
            KeyCode::Char('p') => return Some(AppCommand::Pause),
            KeyCode::Char('s') => return Some(AppCommand::Stop),
            _ => {}
        }
        None
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    /// Helper to build a `KeyEvent` for a character key press.
    fn char_key(c: char) -> KeyEvent {
        KeyEvent {
            code: KeyCode::Char(c),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    /// Helper to build a `KeyEvent` for a non-character key press.
    fn special_key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    #[test]
    fn test_app_default_view() {
        let app = App::new();
        assert_eq!(app.current_view, View::Dashboard);
        assert!(!app.should_quit);
        assert!(app.status.is_none());
    }

    #[test]
    fn test_app_switch_view() {
        let mut app = App::new();
        assert_eq!(app.current_view, View::Dashboard);

        app.switch_view(View::Ideas);
        assert_eq!(app.current_view, View::Ideas);

        app.switch_view(View::Registry);
        assert_eq!(app.current_view, View::Registry);

        app.switch_view(View::Dashboard);
        assert_eq!(app.current_view, View::Dashboard);
    }

    #[test]
    fn test_app_quit_on_q() {
        let mut app = App::new();
        assert!(!app.should_quit);

        app.handle_key(char_key('q'));
        assert!(app.should_quit);
    }

    #[test]
    fn test_app_quit_on_esc() {
        let mut app = App::new();
        assert!(!app.should_quit);

        app.handle_key(special_key(KeyCode::Esc));
        assert!(app.should_quit);
    }

    #[test]
    fn test_view_enum_values() {
        // Verify all 8 views exist and are distinct.
        let views = [
            View::Dashboard,
            View::WorkerDetail,
            View::Ideas,
            View::Registry,
            View::History,
            View::Failures,
            View::Research,
            View::MergeQueue,
        ];
        assert_eq!(views.len(), 8);

        // Verify each pair is distinct.
        for i in 0..views.len() {
            for j in (i + 1)..views.len() {
                assert_ne!(views[i], views[j]);
            }
        }
    }

    #[test]
    fn test_key_switches_views() {
        let mut app = App::new();

        app.handle_key(char_key('2'));
        assert_eq!(app.current_view, View::WorkerDetail);

        app.handle_key(char_key('3'));
        assert_eq!(app.current_view, View::Ideas);

        app.handle_key(char_key('4'));
        assert_eq!(app.current_view, View::Registry);

        app.handle_key(char_key('5'));
        assert_eq!(app.current_view, View::History);

        app.handle_key(char_key('6'));
        assert_eq!(app.current_view, View::Failures);

        app.handle_key(char_key('7'));
        assert_eq!(app.current_view, View::Research);

        app.handle_key(char_key('8'));
        assert_eq!(app.current_view, View::MergeQueue);

        app.handle_key(char_key('1'));
        assert_eq!(app.current_view, View::Dashboard);
    }

    #[test]
    fn test_unbound_key_does_nothing() {
        let mut app = App::new();
        app.handle_key(char_key('z'));
        assert_eq!(app.current_view, View::Dashboard);
        assert!(!app.should_quit);
    }

    // ===========================================================================
    // Tests for new navigation features
    // ===========================================================================

    /// Helper to build a Tab key event.
    fn tab_key() -> KeyEvent {
        KeyEvent {
            code: KeyCode::Tab,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    /// Helper to build a Shift+Tab key event.
    fn shift_tab_key() -> KeyEvent {
        KeyEvent {
            code: KeyCode::Tab,
            modifiers: KeyModifiers::SHIFT,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    /// Helper to build a BackTab key event.
    fn backtab_key() -> KeyEvent {
        KeyEvent {
            code: KeyCode::BackTab,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    #[test]
    fn test_tab_returns_next_project() {
        let mut app = App::new();
        let cmd = app.handle_key(tab_key());
        assert_eq!(cmd, Some(AppCommand::NextProject));
        // View should not change — project switching is handled externally
        assert_eq!(app.current_view, View::Dashboard);
    }

    #[test]
    fn test_shift_tab_returns_prev_project() {
        // Shift+Tab on some terminals sends Tab with SHIFT modifier
        let mut app = App::new();
        let cmd = app.handle_key(shift_tab_key());
        assert_eq!(cmd, Some(AppCommand::PrevProject));
    }

    #[test]
    fn test_backtab_returns_prev_project() {
        let mut app = App::new();
        let cmd = app.handle_key(backtab_key());
        assert_eq!(cmd, Some(AppCommand::PrevProject));
    }

    #[test]
    fn test_vim_j_scrolls_down() {
        let mut app = App::new();
        assert_eq!(app.scroll_offset(), 0);

        app.handle_key(char_key('j'));
        assert_eq!(app.scroll_offset(), 1);

        app.handle_key(char_key('j'));
        assert_eq!(app.scroll_offset(), 2);

        app.handle_key(char_key('j'));
        assert_eq!(app.scroll_offset(), 3);
    }

    #[test]
    fn test_vim_k_scrolls_up() {
        let mut app = App::new();
        for _ in 0..5 { app.scroll_down(); }

        app.handle_key(char_key('k'));
        assert_eq!(app.scroll_offset(), 4);

        app.handle_key(char_key('k'));
        assert_eq!(app.scroll_offset(), 3);

        // Scroll down to 1, then back to 0
        for _ in 0..3 { app.scroll_up(); }
        assert_eq!(app.scroll_offset(), 0);

        app.handle_key(char_key('k'));
        assert_eq!(app.scroll_offset(), 0);
    }

    #[test]
    fn test_g_jumps_to_top() {
        let mut app = App::new();
        for _ in 0..100 { app.scroll_down(); }

        app.handle_key(char_key('g'));
        assert_eq!(app.scroll_offset(), 0);
    }

    #[test]
    fn test_capital_g_jumps_to_bottom() {
        let mut app = App::new();
        assert_eq!(app.scroll_offset(), 0);

        app.handle_key(char_key('G'));
        assert_eq!(app.scroll_offset(), 100_000);
    }

    #[test]
    fn test_question_mark_toggles_help() {
        let mut app = App::new();
        assert!(!app.help_visible);

        app.handle_key(char_key('?'));
        assert!(app.help_visible);

        app.handle_key(char_key('?'));
        assert!(!app.help_visible);

        app.handle_key(char_key('?'));
        assert!(app.help_visible);
    }

    #[test]
    fn test_colon_enters_command_mode() {
        let mut app = App::new();
        assert!(!app.command_mode);
        assert!(app.command_input.is_empty());

        app.handle_key(char_key(':'));
        assert!(app.command_mode);
        assert!(app.command_input.is_empty());
    }

    #[test]
    fn test_typing_in_command_mode_buffers_input() {
        let mut app = App::new();
        app.handle_key(char_key(':'));
        assert!(app.command_mode);

        app.handle_key(char_key('m'));
        assert_eq!(app.command_input, "m");

        app.handle_key(char_key('e'));
        assert_eq!(app.command_input, "me");

        app.handle_key(char_key('r'));
        assert_eq!(app.command_input, "mer");

        app.handle_key(char_key('g'));
        assert_eq!(app.command_input, "merg");

        app.handle_key(char_key('e'));
        assert_eq!(app.command_input, "merge");
    }

    #[test]
    fn test_backspace_in_command_mode() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "merge".to_string();

        app.handle_key(special_key(KeyCode::Backspace));
        assert_eq!(app.command_input, "merg");

        app.handle_key(special_key(KeyCode::Backspace));
        assert_eq!(app.command_input, "mer");

        // Should handle empty string gracefully
        app.command_input.clear();
        app.handle_key(special_key(KeyCode::Backspace));
        assert_eq!(app.command_input, "");
    }

    #[test]
    fn test_enter_executes_command() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "merge".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert!(!app.command_mode);
        assert!(app.command_input.is_empty());
        assert_eq!(cmd, None); // "merge" is not a recognized command
    }

    #[test]
    fn test_colon_run_command() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "run".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert!(!app.command_mode);
        assert_eq!(cmd, Some(AppCommand::Run));
    }

    #[test]
    fn test_colon_r_shorthand() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "r".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, Some(AppCommand::Run));
    }

    #[test]
    fn test_colon_stop_command() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "stop".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, Some(AppCommand::Stop));
    }

    #[test]
    fn test_colon_s_shorthand() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "s".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, Some(AppCommand::Stop));
    }

    #[test]
    fn test_colon_pause_command() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "pause".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, Some(AppCommand::Pause));
    }

    #[test]
    fn test_colon_p_shorthand() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "p".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, Some(AppCommand::Pause));
    }

    #[test]
    fn test_colon_quit_command() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "quit".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, None);
        assert!(app.should_quit);
    }

    #[test]
    fn test_colon_q_shorthand() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "q".to_string();

        let cmd = app.handle_key(special_key(KeyCode::Enter));
        assert_eq!(cmd, None);
        assert!(app.should_quit);
    }

    #[test]
    fn test_esc_cancels_command_mode() {
        let mut app = App::new();
        app.command_mode = true;
        app.command_input = "partial".to_string();

        app.handle_key(special_key(KeyCode::Esc));
        assert!(!app.command_mode);
        assert!(app.command_input.is_empty());
    }

    #[test]
    fn test_quit_keys_dont_work_in_command_mode() {
        let mut app = App::new();
        app.command_mode = true;

        app.handle_key(char_key('q'));
        assert!(!app.should_quit);
        assert_eq!(app.command_input, "q");
        assert!(app.command_mode);
    }

    #[test]
    fn test_view_switch_preserves_scroll() {
        let mut app = App::new();
        // Scroll in Dashboard
        for _ in 0..50 { app.scroll_down(); }
        assert_eq!(app.scroll_offset(), 50);

        // Switch to Ideas — Ideas should start at 0
        app.switch_view(View::Ideas);
        assert_eq!(app.scroll_offset(), 0);
        assert_eq!(app.current_view, View::Ideas);

        // Switch back to Dashboard — scroll should be preserved
        app.switch_view(View::Dashboard);
        assert_eq!(app.scroll_offset(), 50);
    }

    #[test]
    fn test_right_arrow_navigation_preserves_scroll() {
        let mut app = App::new();
        for _ in 0..100 { app.scroll_down(); }

        app.handle_key(special_key(KeyCode::Right));
        // New view has its own offset (0)
        assert_eq!(app.scroll_offset(), 0);
        assert_eq!(app.current_view, View::WorkerDetail);
    }

    #[test]
    fn test_helper_methods() {
        let mut app = App::new();

        // Test next_view
        app.next_view();
        assert_eq!(app.current_view, View::WorkerDetail);

        // Test prev_view
        app.prev_view();
        assert_eq!(app.current_view, View::Dashboard);

        // Test scroll_down
        app.scroll_down();
        assert_eq!(app.scroll_offset(), 1);

        // Test scroll_up
        app.scroll_up();
        assert_eq!(app.scroll_offset(), 0);
    }

    #[test]
    fn test_new_app_initializes_all_fields() {
        let app = App::new();
        assert_eq!(app.current_view, View::Dashboard);
        assert!(!app.should_quit);
        assert!(app.status.is_none());
        assert!(!app.command_mode);
        assert!(app.command_input.is_empty());
        assert!(!app.help_visible);
        assert_eq!(app.scroll_offset(), 0);
        assert!(!app.connection_ok);
        assert!(app.activity_log.is_empty());
        assert!(app.ideas.is_empty());
        assert!(app.agents.is_empty());
        assert!(app.history_text.is_empty());
        assert!(app.failures.is_empty());
        assert!(app.input_mode.is_none());
        assert!(app.steering.is_empty());
        assert_eq!(app.merge_mode, "Auto");
        assert!(app.pending_actions.is_empty());
        assert!(app.project_name.is_empty());
        assert_eq!(app.project_count, 0);
        assert_eq!(app.project_index, 0);
    }

    // ===========================================================================
    // Tests for AppCommand dispatch
    // ===========================================================================

    #[test]
    fn test_r_key_returns_run_command() {
        let mut app = App::new();
        let cmd = app.handle_key(char_key('r'));
        assert_eq!(cmd, Some(AppCommand::Run));
    }

    #[test]
    fn test_p_key_returns_pause_command() {
        let mut app = App::new();
        let cmd = app.handle_key(char_key('p'));
        assert_eq!(cmd, Some(AppCommand::Pause));
    }

    #[test]
    fn test_s_key_returns_stop_command() {
        let mut app = App::new();
        let cmd = app.handle_key(char_key('s'));
        assert_eq!(cmd, Some(AppCommand::Stop));
    }

    #[test]
    fn test_other_keys_return_none() {
        let mut app = App::new();
        assert_eq!(app.handle_key(char_key('j')), None);
        assert_eq!(app.handle_key(char_key('k')), None);
        assert_eq!(app.handle_key(char_key('1')), None);
        assert_eq!(app.handle_key(char_key('?')), None);
    }

    #[test]
    fn test_arrow_down_scrolls_down() {
        let mut app = App::new();
        assert_eq!(app.scroll_offset(), 0);
        app.handle_key(special_key(KeyCode::Down));
        assert_eq!(app.scroll_offset(), 1);
        app.handle_key(special_key(KeyCode::Down));
        assert_eq!(app.scroll_offset(), 2);
    }

    #[test]
    fn test_arrow_up_scrolls_up() {
        let mut app = App::new();
        for _ in 0..5 { app.scroll_down(); }
        app.handle_key(special_key(KeyCode::Up));
        assert_eq!(app.scroll_offset(), 4);
    }

    #[test]
    fn test_arrow_left_prev_view() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.handle_key(special_key(KeyCode::Left));
        assert_eq!(app.current_view, View::WorkerDetail);
    }

    #[test]
    fn test_arrow_right_next_view() {
        let mut app = App::new();
        app.handle_key(special_key(KeyCode::Right));
        assert_eq!(app.current_view, View::WorkerDetail);
    }

    #[test]
    fn test_page_down_scrolls_by_10() {
        let mut app = App::new();
        app.handle_key(special_key(KeyCode::PageDown));
        assert_eq!(app.scroll_offset(), 10);
    }

    #[test]
    fn test_page_up_scrolls_by_10() {
        let mut app = App::new();
        for _ in 0..15 { app.scroll_down(); }
        app.handle_key(special_key(KeyCode::PageUp));
        assert_eq!(app.scroll_offset(), 5);
    }

    #[test]
    fn test_home_jumps_to_top() {
        let mut app = App::new();
        for _ in 0..50 { app.scroll_down(); }
        app.handle_key(special_key(KeyCode::Home));
        assert_eq!(app.scroll_offset(), 0);
    }

    #[test]
    fn test_end_jumps_to_bottom() {
        let mut app = App::new();
        app.handle_key(special_key(KeyCode::End));
        assert_eq!(app.scroll_offset(), 100_000);
    }

    #[test]
    fn test_command_mode_keys_return_none() {
        let mut app = App::new();
        app.command_mode = true;
        // r/p/s in command mode should buffer input, not dispatch
        assert_eq!(app.handle_key(char_key('r')), None);
        assert_eq!(app.command_input, "r");
        assert_eq!(app.handle_key(char_key('p')), None);
        assert_eq!(app.command_input, "rp");
    }

    #[test]
    fn test_quit_key_returns_none() {
        let mut app = App::new();
        let cmd = app.handle_key(char_key('q'));
        assert_eq!(cmd, None);
        assert!(app.should_quit);
    }

    // ===========================================================================
    // Tests for input mode and action dispatching
    // ===========================================================================

    #[test]
    fn test_input_mode_esc_cancels() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Title: ".to_string(),
            buffer: "test".to_string(),
            cursor: 4,
            field_index: 0,
            fields: vec![],
        });
        app.handle_key(special_key(KeyCode::Esc));
        assert!(app.input_mode.is_none());
    }

    #[test]
    fn test_input_mode_typing() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Title: ".to_string(),
            buffer: String::new(),
            cursor: 0,
            field_index: 0,
            fields: vec![],
        });
        app.handle_key(char_key('h'));
        app.handle_key(char_key('i'));
        assert_eq!(app.input_mode.as_ref().unwrap().buffer, "hi");
        assert_eq!(app.input_mode.as_ref().unwrap().cursor, 2);
    }

    #[test]
    fn test_input_mode_backspace() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Title: ".to_string(),
            buffer: "hello".to_string(),
            cursor: 5,
            field_index: 0,
            fields: vec![],
        });
        app.handle_key(special_key(KeyCode::Backspace));
        assert_eq!(app.input_mode.as_ref().unwrap().buffer, "hell");
        assert_eq!(app.input_mode.as_ref().unwrap().cursor, 4);
    }

    #[test]
    fn test_input_mode_backspace_at_start() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Title: ".to_string(),
            buffer: String::new(),
            cursor: 0,
            field_index: 0,
            fields: vec![],
        });
        app.handle_key(special_key(KeyCode::Backspace));
        assert_eq!(app.input_mode.as_ref().unwrap().buffer, "");
        assert_eq!(app.input_mode.as_ref().unwrap().cursor, 0);
    }

    #[test]
    fn test_input_mode_enter_advances_field() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Idea title: ".to_string(),
            buffer: "My idea".to_string(),
            cursor: 7,
            field_index: 0,
            fields: vec![],
        });
        app.handle_key(special_key(KeyCode::Enter));
        // Should advance to field 1 (description)
        let input = app.input_mode.as_ref().unwrap();
        assert_eq!(input.field_index, 1);
        assert_eq!(input.prompt, "Description: ");
        assert!(input.buffer.is_empty());
        assert_eq!(input.fields, vec!["My idea"]);
    }

    #[test]
    fn test_add_idea_action_dispatched() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        // Press 'a' to enter input mode
        app.handle_key(char_key('a'));
        assert!(app.input_mode.is_some());
        // Type title
        for c in "My idea".chars() {
            app.handle_key(char_key(c));
        }
        app.handle_key(special_key(KeyCode::Enter));
        // Type description
        for c in "Details".chars() {
            app.handle_key(char_key(c));
        }
        app.handle_key(special_key(KeyCode::Enter));
        // Should have dispatched action
        assert!(app.input_mode.is_none());
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::AddIdea { title, description } => {
                assert_eq!(title, "My idea");
                assert_eq!(description, "Details");
            }
            _ => panic!("Expected AddIdea action"),
        }
    }

    #[test]
    fn test_priority_keys_only_on_ideas_view() {
        let mut app = App::new();
        app.switch_view(View::Dashboard);
        app.handle_key(char_key('+'));
        assert!(app.drain_actions().is_empty());
    }

    #[test]
    fn test_priority_plus_on_ideas_view_with_ideas() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.ideas = vec![serde_json::json!({
            "id": "idea-123",
            "user_priority": 0
        })];
        app.handle_key(char_key('+'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::SetPriority { idea_id, priority } => {
                assert_eq!(idea_id, "idea-123");
                assert_eq!(*priority, 1);
            }
            _ => panic!("Expected SetPriority action"),
        }
    }

    #[test]
    fn test_priority_minus_on_ideas_view_with_ideas() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.ideas = vec![serde_json::json!({
            "id": "idea-456",
            "user_priority": 1
        })];
        app.handle_key(char_key('-'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::SetPriority { idea_id, priority } => {
                assert_eq!(idea_id, "idea-456");
                assert_eq!(*priority, 0);
            }
            _ => panic!("Expected SetPriority action"),
        }
    }

    #[test]
    fn test_delete_key_on_ideas_view() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.ideas = vec![serde_json::json!({
            "id": "idea-789",
            "user_priority": 0
        })];
        app.handle_key(char_key('d'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::DeleteIdea { idea_id } => {
                assert_eq!(idea_id, "idea-789");
            }
            _ => panic!("Expected DeleteIdea action"),
        }
    }

    #[test]
    fn test_retry_key_on_ideas_view() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.ideas = vec![serde_json::json!({
            "id": "idea-retry",
            "user_priority": 0,
            "status": "Failed"
        })];
        // R is uppercase
        let key = KeyEvent {
            code: KeyCode::Char('R'),
            modifiers: KeyModifiers::SHIFT,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        };
        app.handle_key(key);
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::RetryIdea { idea_id } => {
                assert_eq!(idea_id, "idea-retry");
            }
            _ => panic!("Expected RetryIdea action"),
        }
    }

    #[test]
    fn test_approve_merge_on_merge_queue_view() {
        let mut app = App::new();
        app.switch_view(View::MergeQueue);
        app.ideas = vec![serde_json::json!({
            "id": "idea-merge",
            "status": "MergePending"
        })];
        app.handle_key(char_key('y'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::ApproveMerge { idea_id } => {
                assert_eq!(idea_id, "idea-merge");
            }
            _ => panic!("Expected ApproveMerge action"),
        }
    }

    #[test]
    fn test_reject_merge_on_merge_queue_view() {
        let mut app = App::new();
        app.switch_view(View::MergeQueue);
        app.ideas = vec![serde_json::json!({
            "id": "idea-reject",
            "status": "MergePending"
        })];
        app.handle_key(char_key('n'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::RejectMerge { idea_id } => {
                assert_eq!(idea_id, "idea-reject");
            }
            _ => panic!("Expected RejectMerge action"),
        }
    }

    #[test]
    fn test_toggle_merge_mode_on_merge_queue_view() {
        let mut app = App::new();
        app.switch_view(View::MergeQueue);
        app.handle_key(char_key('m'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        assert!(matches!(&actions[0], UserAction::ToggleMergeMode));
    }

    #[test]
    fn test_merge_keys_only_on_merge_queue_view() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.ideas = vec![serde_json::json!({"id": "x"})];
        app.handle_key(char_key('y'));
        app.handle_key(char_key('n'));
        app.handle_key(char_key('m'));
        // None of these should produce actions on Ideas view
        assert!(app.drain_actions().is_empty());
    }

    #[test]
    fn test_no_action_on_empty_ideas() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        // No ideas loaded
        app.handle_key(char_key('+'));
        app.handle_key(char_key('-'));
        app.handle_key(char_key('d'));
        assert!(app.drain_actions().is_empty());
    }

    #[test]
    fn test_drain_actions_clears_pending() {
        let mut app = App::new();
        app.pending_actions.push(UserAction::ToggleMergeMode);
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        assert!(app.pending_actions.is_empty());
    }

    #[test]
    fn test_input_mode_prevents_quit() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Title: ".to_string(),
            buffer: String::new(),
            cursor: 0,
            field_index: 0,
            fields: vec![],
        });
        // 'q' should type into the buffer, not quit
        app.handle_key(char_key('q'));
        assert!(!app.should_quit);
        assert_eq!(app.input_mode.as_ref().unwrap().buffer, "q");
    }

    #[test]
    fn test_input_mode_esc_does_not_quit() {
        let mut app = App::new();
        app.input_mode = Some(InputState {
            prompt: "Title: ".to_string(),
            buffer: String::new(),
            cursor: 0,
            field_index: 0,
            fields: vec![],
        });
        // Esc should cancel input mode, not quit
        app.handle_key(special_key(KeyCode::Esc));
        assert!(!app.should_quit);
        assert!(app.input_mode.is_none());
    }

    #[test]
    fn test_selected_idea_id_with_scroll() {
        let mut app = App::new();
        app.switch_view(View::Ideas);
        app.ideas = vec![
            serde_json::json!({"id": "first", "user_priority": 0}),
            serde_json::json!({"id": "second", "user_priority": 1}),
            serde_json::json!({"id": "third", "user_priority": 2}),
        ];
        // Scroll to second item
        app.scroll_down();
        app.handle_key(char_key('+'));
        let actions = app.drain_actions();
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UserAction::SetPriority { idea_id, priority } => {
                assert_eq!(idea_id, "second");
                assert_eq!(*priority, 2); // was 1, +1 = 2
            }
            _ => panic!("Expected SetPriority for second idea"),
        }
    }

    // ===========================================================================
    // Tests for project state and reset
    // ===========================================================================

    #[test]
    fn test_reset_state_clears_everything() {
        let mut app = App::new();
        app.ideas = vec![serde_json::json!({"id": "test"})];
        app.history_text = "some history".to_string();
        app.current_view = View::Ideas;
        app.project_name = "old-project".to_string();
        app.connection_ok = true;
        app.command_mode = true;
        app.command_input = "partial".to_string();
        app.activity_log.push(ActivityEvent {
            timestamp: "12:00:00".to_string(),
            message: "test".to_string(),
            level: EventLevel::Info,
        });
        app.reset_state();
        assert!(app.ideas.is_empty());
        assert!(app.history_text.is_empty());
        assert_eq!(app.current_view, View::Dashboard);
        assert!(app.agents.is_empty());
        assert!(app.failures.is_empty());
        assert!(app.steering.is_empty());
        assert_eq!(app.merge_mode, "Auto");
        assert!(app.input_mode.is_none());
        assert!(app.pending_actions.is_empty());
        assert!(!app.command_mode);
        assert!(app.command_input.is_empty());
        assert!(!app.connection_ok);
        assert!(app.activity_log.is_empty());
        // project_name is NOT cleared by reset_state — it's set externally
    }

    #[test]
    fn test_reset_state_preserves_quit_flag() {
        let mut app = App::new();
        app.should_quit = false;
        app.reset_state();
        assert!(!app.should_quit);
    }
}
