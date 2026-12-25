//! Console presentation state (Emscripten removal E2.3).
//!
//! The console engine (cvars, commands, command buffer) is
//! already Rust in `console.rs`. This module owns what
//! `cl_console.c` and the retained adapter still own:
//! scrollback with notify lines, the edit field, command
//! history, chat field, and the key catcher bits. Drawing
//! leaves as line values; the renderer leg settles them.
//! Completion dispatch stays with the E4 common.c engine
//! move; name sources are already Rust.
//!
//! Behavior contract is `cl_console.c` plus `Console_Key`
//! and field editing in the retained adapter, including
//! widths, history size, and catcher values from
//! `q_shared.h`: console 0x0001, UI 0x0002, message 0x0004,
//! cgame 0x0008.
//!
//! Scaffold gaps the wiring slice must close, flagged rather
//! than improvised around: there is no input for modifier
//! state, so ctrl-L clear, ctrl-P/N history, shift-wheel
//! history, and shift-insert paste cannot be distinguished
//! from the plain keys here (ctrl arrives only as control
//! characters through `ch`, which covers ctrl-A/C/E/H);
//! no input for `con_autoclear`, `con_autochat`,
//! `con_notifytime`, or `con_notifylines`, so the C defaults
//! (1, 1, 3 seconds, 3 lines; cl_console.c:368-372,
//! common.c:2948) are baked in; no way to open chat or set
//! the team or tell-target, so chat opens only when wiring
//! sets KEYCATCH_MESSAGE and always sends as `say`; no
//! clipboard source for ctrl-V paste; and `key` carries no
//! clock, so the `]line` echo Console_Key prints on enter
//! (cl_retained.c:804) is wiring work. Tab completion is
//! E4 by arbiter decision and does nothing here.

use alloc::string::String;
use alloc::vec::Vec;

pub const KEYCATCH_CONSOLE: i32 = 0x0001;
pub const KEYCATCH_UI: i32 = 0x0002;
pub const KEYCATCH_MESSAGE: i32 = 0x0004;
pub const KEYCATCH_CGAME: i32 = 0x0008;

// Key numbers from keycodes.h: K_TAB 9, K_ENTER 13,
// K_ESCAPE 27, K_BACKSPACE 127, then K_COMMAND 128 and the
// arrows at 132-135, K_INS 139, K_DEL 140, K_PGDN 141,
// K_PGUP 142, K_HOME 143, K_END 144, keypad enter 169,
// mouse wheel down/up 183/184.
const K_TAB: i32 = 9;
const K_ENTER: i32 = 13;
const K_ESCAPE: i32 = 27;
const K_BACKSPACE: i32 = 127;
const K_UPARROW: i32 = 132;
const K_DOWNARROW: i32 = 133;
const K_LEFTARROW: i32 = 134;
const K_RIGHTARROW: i32 = 135;
const K_INS: i32 = 139;
const K_DEL: i32 = 140;
const K_PGDN: i32 = 141;
const K_PGUP: i32 = 142;
const K_HOME: i32 = 143;
const K_END: i32 = 144;
const K_KP_UPARROW: i32 = 161;
const K_KP_DOWNARROW: i32 = 167;
const K_KP_ENTER: i32 = 169;
const K_MWHEELDOWN: i32 = 183;
const K_MWHEELUP: i32 = 184;

// cl_console.c:27-28, 33-35: default field width 78,
// scrollback cell budget 32768, notify time ring 17.
const DEFAULT_WIDTH: usize = 78;
const CON_TEXTSIZE: usize = 32768;
// qcommon.h:750-756: field buffer 256; editing stops at
// MAX_EDIT_LINE - 2 to leave room for slash and NUL
// (cl_retained.c:743-752), so 254 usable characters.
const MAX_FIELD_CHARS: usize = 254;
// keys.h:39: COMMAND_HISTORY 32.
const COMMAND_HISTORY: usize = 32;
// C defaults: con_notifytime 3, con_notifylines 3
// (cl_console.c:368-370). The draw loop walks
// current-notifylines..=current, so up to 4 lines show
// (cl_console.c:590).
const NOTIFY_MS: i32 = 3000;
const NOTIFY_LINES: usize = 3;
// Chat field widths: say 30, say_team 25
// (cl_console.c:108, 120). Team chat is unreachable through
// this scaffold, so only the say width is used.
const CHAT_WIDTH: usize = 30;

/// What a key delivered to the console produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleEffect {
    /// Nothing guest-visible.
    None,
    /// A command line to execute through the console engine.
    Execute(String),
    /// A chat line to send, with team flag.
    Chat { team: bool, text: String },
    /// Catcher bits changed; host mirrors for guests.
    CatcherChanged(i32),
}

/// One visible console line with its color codes intact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleLine {
    pub text: String,
    /// Milliseconds when printed, for notify expiry.
    pub time_ms: i32,
}

/// One scrollback line as colored cells, the shape
/// cl_console.c stores in `con.text` (color in the high
/// byte, character in the low byte, cl_console.c:478).
#[derive(Clone)]
struct Line {
    cells: Vec<(u8, char)>,
    time_ms: i32,
    /// Notify timestamp; None is the cleared slot
    /// (cl_console.c:266-273, 416-425).
    notify_ms: Option<i32>,
}

impl Line {
    fn blank(time_ms: i32) -> Self {
        Line {
            cells: Vec::new(),
            time_ms,
            notify_ms: None,
        }
    }

    fn is_blank(&self) -> bool {
        self.cells.iter().all(|&(_, c)| c == ' ')
    }

    /// Text with `^X` codes reinserted where the stored
    /// color changes from white or from the previous cell.
    fn text(&self) -> String {
        // Trailing blank cells are padding, not text; the
        // draw loop skips spaces entirely
        // (cl_console.c:612-614).
        let end = self
            .cells
            .iter()
            .rposition(|&(_, c)| c != ' ')
            .map_or(0, |i| i + 1);
        let mut out = String::new();
        let mut color = b'7';
        for &(cell_color, c) in &self.cells[..end] {
            if cell_color != color {
                out.push('^');
                out.push(cell_color as char);
                color = cell_color;
            }
            out.push(c);
        }
        out
    }

    fn plain(&self) -> String {
        self.cells.iter().map(|&(_, c)| c).collect()
    }
}

/// One edit field: buffer, cursor, scroll, width, the
/// `field_t` of qcommon.h:751-756.
#[derive(Clone)]
struct Field {
    buffer: Vec<char>,
    cursor: usize,
    scroll: usize,
    width: usize,
}

impl Field {
    fn new(width: usize) -> Self {
        Field {
            buffer: Vec::new(),
            cursor: 0,
            scroll: 0,
            width,
        }
    }

    /// Field_Clear (common.c:3601-3605): buffer, cursor, and
    /// scroll reset; width survives.
    fn clear(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
        self.scroll = 0;
    }

    fn text(&self) -> String {
        self.buffer.iter().collect()
    }

    /// Field_KeyDownEvent (cl_retained.c:633-688). No word
    /// operations exist in C; arrows, home, end, delete,
    /// and insert-overstrike are the whole set.
    fn key_down(&mut self, key: i32, overstrike: &mut bool) {
        let len = self.buffer.len();
        match key {
            K_DEL => {
                if self.cursor < len {
                    self.buffer.remove(self.cursor);
                }
            }
            K_RIGHTARROW => {
                if self.cursor < len {
                    self.cursor += 1;
                }
            }
            K_LEFTARROW => {
                self.cursor = self.cursor.saturating_sub(1);
            }
            K_HOME => self.cursor = 0,
            K_END => self.cursor = len,
            K_INS => *overstrike = !*overstrike,
            _ => {}
        }
        // Keep the cursor visible (cl_retained.c:681-687).
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + self.width && self.cursor <= len {
            self.scroll = self.cursor + 1 - self.width;
        }
    }

    /// Field_CharEvent (cl_retained.c:694-772). Returns
    /// false only for ctrl-V paste, which needs a clipboard
    /// this scaffold cannot reach.
    fn char_event(&mut self, ch: char, overstrike: bool) {
        match ch {
            // ctrl-C clears the field (cl_retained.c:703-706).
            '\u{3}' => {
                self.clear();
                return;
            }
            // ctrl-H is backspace (cl_retained.c:711-722).
            '\u{8}' => {
                if self.cursor > 0 {
                    self.buffer.remove(self.cursor - 1);
                    self.cursor -= 1;
                    if self.cursor < self.scroll {
                        self.scroll -= 1;
                    }
                }
                return;
            }
            // ctrl-A home, ctrl-E end (cl_retained.c:724-736).
            '\u{1}' => {
                self.cursor = 0;
                self.scroll = 0;
                return;
            }
            '\u{5}' => {
                self.cursor = self.buffer.len();
                self.scroll = self.cursor.saturating_sub(self.width);
                return;
            }
            _ => {}
        }
        // Ignore other non-printable characters
        // (cl_retained.c:738-741).
        if (ch as u32) < 32 {
            return;
        }
        if overstrike {
            if self.cursor == MAX_FIELD_CHARS {
                return;
            }
            if self.cursor == self.buffer.len() {
                self.buffer.push(ch);
            } else {
                self.buffer[self.cursor] = ch;
            }
            self.cursor += 1;
        } else {
            if self.buffer.len() == MAX_FIELD_CHARS {
                return;
            }
            self.buffer.insert(self.cursor, ch);
            self.cursor += 1;
        }
        if self.cursor >= self.width {
            self.scroll += 1;
        }
    }
}

/// Scrollback, edit field, history, chat, catcher.
pub struct ConsoleUi {
    lines: Vec<Line>,
    /// Column the next printed character lands in
    /// (`con.x`, cl_console.c:38).
    x: usize,
    width: usize,
    /// Lines scrolled back from the bottom (`con.display`
    /// relative to `con.current`, cl_console.c:37-39).
    back: usize,
    field: Field,
    chat: Field,
    history: Vec<Field>,
    /// `nextHistoryLine` and `historyLine` as counts into
    /// the history ring (cl_retained.c:202-204). History
    /// here is oldest-first and capped, so these are
    /// positions 0..=history.len() once the ring is full;
    /// see `history_up`.
    next_history: usize,
    history_pos: usize,
    catcher: i32,
    overstrike: bool,
}

impl Default for ConsoleUi {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleUi {
    pub fn new() -> Self {
        ConsoleUi {
            lines: alloc::vec![Line::blank(0)],
            x: 0,
            width: DEFAULT_WIDTH,
            back: 0,
            field: Field::new(DEFAULT_WIDTH),
            chat: Field::new(CHAT_WIDTH),
            history: Vec::new(),
            next_history: 0,
            history_pos: 0,
            catcher: 0,
            overstrike: false,
        }
    }

    fn total_lines(&self) -> usize {
        (CON_TEXTSIZE / self.width.max(1)).max(1)
    }

    /// Con_CheckResize (cl_console.c:279-347): a width
    /// change keeps the newest lines, each truncated to the
    /// narrower width, and clears notify.
    fn resize(&mut self, width: usize) {
        if width == 0 || width == self.width {
            return;
        }
        self.width = width;
        let keep = self.total_lines();
        if self.lines.len() > keep {
            self.lines.drain(..self.lines.len() - keep);
        }
        for line in &mut self.lines {
            line.cells.truncate(width);
            line.notify_ms = None;
        }
        self.x = self.x.min(width.saturating_sub(1));
        self.back = 0;
    }

    /// Con_Linefeed (cl_console.c:411-430): stamp the
    /// finished line for notify, advance, and follow with
    /// the display unless scrolled back.
    fn linefeed(&mut self, skipnotify: bool, time_ms: i32) {
        if let Some(line) = self.lines.last_mut() {
            line.notify_ms = if skipnotify { None } else { Some(time_ms) };
            line.time_ms = time_ms;
        }
        self.x = 0;
        self.lines.push(Line::blank(time_ms));
        let cap = self.total_lines();
        if self.lines.len() > cap {
            let excess = self.lines.len() - cap;
            self.lines.drain(..excess);
            self.back = self.back.saturating_sub(excess);
        }
    }

    /// Print text into scrollback, splitting and wrapping
    /// the way `Con_Print` does at `width` columns.
    ///
    /// CL_ConsolePrint (cl_console.c:439-525): a leading
    /// `[skipnotify]` suppresses notify, `^X` color strings
    /// set the cell color and take no column, words wrap
    /// whole when they fit a line, longer words fill and
    /// break at the edge, `\r` returns to column zero and
    /// overwrites.
    pub fn print(&mut self, text: &str, time_ms: i32, width: usize) {
        self.resize(width);
        let (skipnotify, text) = match text.strip_prefix("[skipnotify]") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let chars: Vec<char> = text.chars().collect();
        let mut color = b'7';
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            // Q_IsColorString: ^[0-9a-zA-Z] (q_shared.h:402).
            if c == '^' && i + 1 < chars.len() && chars[i + 1].is_ascii_alphanumeric() {
                color = chars[i + 1] as u8;
                i += 2;
                continue;
            }
            // Word length, capped at the line width
            // (cl_console.c:467-473).
            let mut word = 0;
            while word < self.width && i + word < chars.len() && chars[i + word] > ' ' {
                word += 1;
            }
            if word != self.width && self.x + word >= self.width {
                self.linefeed(skipnotify, time_ms);
            }
            i += 1;
            match c {
                '\n' => self.linefeed(skipnotify, time_ms),
                '\r' => self.x = 0,
                _ => {
                    let line = self.lines.last_mut().expect("current line");
                    if self.x < line.cells.len() {
                        line.cells[self.x] = (color, c);
                    } else {
                        while line.cells.len() < self.x {
                            line.cells.push((b'7', ' '));
                        }
                        line.cells.push((color, c));
                    }
                    line.time_ms = time_ms;
                    self.x += 1;
                    if self.x >= self.width {
                        self.linefeed(skipnotify, time_ms);
                    }
                }
            }
        }
        // Stamp the current line for notify; skipnotify
        // clears the previous slot instead
        // (cl_console.c:507-524).
        let n = self.lines.len();
        if skipnotify {
            if n >= 2 {
                self.lines[n - 2].notify_ms = None;
            }
        } else if let Some(line) = self.lines.last_mut() {
            line.notify_ms = Some(time_ms);
        }
    }

    /// Visible scrollback lines, oldest first, honoring
    /// scroll offset.
    ///
    /// The bottom line is the current line unless it is
    /// still empty, matching the draw loop stepping back
    /// when `con.x == 0` (cl_console.c:708-710); `back`
    /// lines of scroll offset move the window up.
    pub fn lines(&self, count: usize) -> Vec<ConsoleLine> {
        let mut end = self.lines.len();
        if self.x == 0 && end > 1 {
            end -= 1;
        }
        end = end.saturating_sub(self.back);
        let start = end.saturating_sub(count);
        self.lines[start..end]
            .iter()
            .map(|line| ConsoleLine {
                text: line.text(),
                time_ms: line.time_ms,
            })
            .collect()
    }

    /// Notify lines still inside their display window.
    ///
    /// Con_DrawNotify (cl_console.c:590-606): the last
    /// con_notifylines+1 lines, skipping cleared stamps
    /// and anything older than con_notifytime. The catcher
    /// and intermission suppression in the draw leg is
    /// wiring work; this returns the candidates.
    pub fn notify_lines(&self, now_ms: i32) -> Vec<ConsoleLine> {
        let start = self.lines.len().saturating_sub(NOTIFY_LINES + 1);
        self.lines[start..]
            .iter()
            .filter(|line| !line.is_blank())
            .filter(|line| match line.notify_ms {
                Some(stamp) => now_ms - stamp <= NOTIFY_MS,
                None => false,
            })
            .map(|line| ConsoleLine {
                text: line.text(),
                time_ms: line.time_ms,
            })
            .collect()
    }

    /// Toggle console catcher the way `Con_ToggleConsole_f`
    /// does, given disconnected state.
    ///
    /// cl_console.c:73-89: refused when disconnected with
    /// the console as the only catcher; con_autoclear
    /// (default 1) clears the field; notify clears; the
    /// console bit flips.
    pub fn toggle_console(&mut self, disconnected: bool) -> ConsoleEffect {
        if disconnected && self.catcher == KEYCATCH_CONSOLE {
            return ConsoleEffect::None;
        }
        self.field.clear();
        self.field.width = DEFAULT_WIDTH;
        for line in &mut self.lines {
            line.notify_ms = None;
        }
        self.catcher ^= KEYCATCH_CONSOLE;
        ConsoleEffect::CatcherChanged(self.catcher)
    }

    /// Deliver a key to console or chat field per catcher.
    /// `key` is the engine key number, `ch` the typed
    /// character when printable.
    ///
    /// Routing follows CL_KeyDownEvent and CL_CharEvent
    /// (cl_retained.c:1483-1500, 1564-1582): console first,
    /// then message, then console again when nothing catches
    /// (the disconnected fallback; this scaffold has no
    /// connection state, so catcher 0 means console). UI
    /// and cgame catchers take the key away entirely. Key
    /// releases never reach the fields.
    pub fn key(&mut self, key: i32, ch: Option<char>, down: bool) -> ConsoleEffect {
        if !down {
            return ConsoleEffect::None;
        }
        if self.catcher & KEYCATCH_CONSOLE != 0 || self.catcher == 0 {
            self.console_key(key, ch)
        } else if self.catcher & KEYCATCH_MESSAGE != 0 {
            self.message_key(key, ch)
        } else {
            ConsoleEffect::None
        }
    }

    /// Console_Key (cl_retained.c:783-916) minus the legs
    /// this scaffold cannot see: ctrl-L, shift-wheel,
    /// ctrl-P/N, tab completion, and the enter echo.
    fn console_key(&mut self, key: i32, ch: Option<char>) -> ConsoleEffect {
        match key {
            K_ENTER | K_KP_ENTER => return self.console_enter(),
            K_TAB => return ConsoleEffect::None,
            K_UPARROW | K_KP_UPARROW => {
                self.history_up();
                return ConsoleEffect::None;
            }
            K_DOWNARROW | K_KP_DOWNARROW => {
                self.history_down();
                return ConsoleEffect::None;
            }
            // Con_PageUp/Down move two lines
            // (cl_console.c:832-843); the wheel does the
            // same (cl_console.c:887-903).
            K_PGUP | K_MWHEELUP => {
                self.back = (self.back + 2).min(self.max_back());
                return ConsoleEffect::None;
            }
            K_PGDN | K_MWHEELDOWN => {
                self.back = self.back.saturating_sub(2);
                return ConsoleEffect::None;
            }
            K_BACKSPACE => {
                self.field.char_event('\u{8}', self.overstrike);
                return ConsoleEffect::None;
            }
            _ => {}
        }
        if let Some(ch) = ch {
            self.field.char_event(ch, self.overstrike);
        } else {
            let mut overstrike = self.overstrike;
            self.field.key_down(key, &mut overstrike);
            self.overstrike = overstrike;
        }
        ConsoleEffect::None
    }

    fn max_back(&self) -> usize {
        // Con_PageUp clamps display at current-totallines+1
        // (cl_console.c:833-836); here the buffer itself is
        // the cap, minus the current line.
        self.lines.len().saturating_sub(1)
    }

    /// The enter leg of Console_Key (cl_retained.c:791-842).
    /// A leading slash or backslash is an explicit command
    /// and strips; plain text is chat through `cmd say`
    /// under con_autochat (default 1). The disconnected
    /// slash-prepend leg needs connection state and is
    /// wiring work. Empty lines execute nothing and skip
    /// history. Non-empty lines enter history exactly as
    /// typed, duplicates included.
    fn console_enter(&mut self) -> ConsoleEffect {
        let text = self.field.text();
        if text.is_empty() {
            return ConsoleEffect::None;
        }
        let effect =
            if let Some(command) = text.strip_prefix('\\').or_else(|| text.strip_prefix('/')) {
                ConsoleEffect::Execute(String::from(command))
            } else {
                let mut line = String::from("cmd say ");
                line.push_str(&text);
                ConsoleEffect::Execute(line)
            };
        if self.history.len() == COMMAND_HISTORY {
            self.history.remove(0);
        }
        self.history.push(self.field.clone());
        self.next_history = self.history.len();
        self.history_pos = self.next_history;
        self.field.clear();
        self.field.width = DEFAULT_WIDTH;
        effect
    }

    /// History up (cl_retained.c:849-859): step back while
    /// fewer than COMMAND_HISTORY steps from the newest and
    /// not already at the oldest, then show that line. The
    /// in-progress line is not preserved; C overwrites it.
    fn history_up(&mut self) {
        if self.history.is_empty() {
            return;
        }
        if self.next_history - self.history_pos < COMMAND_HISTORY && self.history_pos > 0 {
            self.history_pos -= 1;
        }
        self.field = self.history[self.history_pos].clone();
    }

    /// History down (cl_retained.c:861-872): step forward;
    /// reaching the newest clears the field rather than
    /// restoring what was being typed.
    fn history_down(&mut self) {
        self.history_pos += 1;
        if self.history_pos >= self.next_history {
            self.history_pos = self.next_history;
            self.field.clear();
            self.field.width = DEFAULT_WIDTH;
            return;
        }
        self.field = self.history[self.history_pos].clone();
    }

    /// Message_Key (cl_retained.c:928-962): escape cancels,
    /// enter sends and closes, everything else edits. The
    /// CA_ACTIVE and tell-target legs need state this
    /// scaffold does not carry; an empty line still closes
    /// without sending, as in C.
    fn message_key(&mut self, key: i32, ch: Option<char>) -> ConsoleEffect {
        match key {
            K_ESCAPE => {
                self.catcher &= !KEYCATCH_MESSAGE;
                self.chat.clear();
                ConsoleEffect::CatcherChanged(self.catcher)
            }
            K_ENTER | K_KP_ENTER => {
                let text = self.chat.text();
                self.catcher &= !KEYCATCH_MESSAGE;
                self.chat.clear();
                if text.is_empty() {
                    ConsoleEffect::CatcherChanged(self.catcher)
                } else {
                    ConsoleEffect::Chat { team: false, text }
                }
            }
            K_BACKSPACE => {
                self.chat.char_event('\u{8}', self.overstrike);
                ConsoleEffect::None
            }
            _ => {
                if let Some(ch) = ch {
                    self.chat.char_event(ch, self.overstrike);
                } else {
                    let mut overstrike = self.overstrike;
                    self.chat.key_down(key, &mut overstrike);
                    self.overstrike = overstrike;
                }
                ConsoleEffect::None
            }
        }
    }

    /// Key_GetOverstrikeMode (cl_retained.c:967-969): the
    /// one overstrike state, shared by field editing and
    /// the UI_KEY_*OVERSTRIKEMODE traps.
    pub fn overstrike(&self) -> bool {
        self.overstrike
    }

    pub fn set_overstrike(&mut self, overstrike: bool) {
        self.overstrike = overstrike;
    }

    pub fn catcher(&self) -> i32 {
        self.catcher
    }

    /// Key_SetCatcher (cl_retained.c:1622-1628). The
    /// key-state clear on change belongs to the single key
    /// owner the wiring slice names; nothing here holds
    /// per-key down state.
    pub fn set_catcher(&mut self, bits: i32) {
        self.catcher = bits;
    }

    /// Current edit field text and cursor, for drawing.
    /// While message mode catches keys this is the chat
    /// field, which is what Con_DrawNotify draws
    /// (cl_console.c:636-653).
    pub fn field(&self) -> (String, usize) {
        if self.catcher & KEYCATCH_MESSAGE != 0 && self.catcher & KEYCATCH_CONSOLE == 0 {
            (self.chat.text(), self.chat.cursor)
        } else {
            (self.field.text(), self.field.cursor)
        }
    }

    /// History lines for save, oldest first; load replaces.
    ///
    /// The C save format walks newest-first inside a 1024
    /// byte budget (cl_retained.c:1709-1762); the file
    /// shape is wiring work, this is the line list.
    pub fn history(&self) -> Vec<String> {
        self.history.iter().map(|field| field.text()).collect()
    }

    /// CL_LoadConsoleHistory shape (cl_retained.c:1643-1700):
    /// at most COMMAND_HISTORY lines, navigation parked at
    /// the newest. Extra lines keep the newest, matching
    /// the ring overwriting the oldest.
    pub fn load_history(&mut self, lines: Vec<String>) {
        let skip = lines.len().saturating_sub(COMMAND_HISTORY);
        self.history = lines[skip..]
            .iter()
            .map(|text| {
                let mut field = Field::new(DEFAULT_WIDTH);
                field.buffer = text.chars().take(MAX_FIELD_CHARS).collect();
                field.cursor = field.buffer.len();
                field
            })
            .collect();
        self.next_history = self.history.len();
        self.history_pos = self.next_history;
    }

    /// Scrollback dump for condump.
    ///
    /// Con_Dump_f (cl_console.c:183-262): leading blank
    /// lines skipped, colors stripped, trailing spaces
    /// trimmed, one newline per line through the current
    /// line.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        let start = self
            .lines
            .iter()
            .position(|line| !line.is_blank())
            .unwrap_or(self.lines.len());
        for line in &self.lines[start..] {
            out.push_str(line.plain().trim_end_matches(' '));
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(ui: &mut ConsoleUi, text: &str) {
        for ch in text.chars() {
            ui.key(ch as i32, Some(ch), true);
        }
    }

    fn texts(lines: &[ConsoleLine]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn print_wraps_words_and_breaks_long_words() {
        // Word wrap: "hello" fits, "world" would cross
        // column 10, so it moves whole (cl_console.c:475-478).
        let mut ui = ConsoleUi::new();
        ui.print("hello world\n", 100, 10);
        assert_eq!(texts(&ui.lines(10)), ["hello", "world"]);

        // A word longer than a line fills until the
        // remainder fits a line, then the remainder wraps
        // whole: the word count caps at the width, so the
        // wrap test only fires once fewer than width
        // characters remain (cl_console.c:467-478).
        let mut ui = ConsoleUi::new();
        ui.print("abcdefghijklmnop\n", 100, 10);
        assert_eq!(texts(&ui.lines(10)), ["abcdefg", "hijklmnop"]);
    }

    #[test]
    fn print_colors_cr_and_partial_lines() {
        let mut ui = ConsoleUi::new();
        // Color codes take no column and stay in the text.
        ui.print("^1red ^7plain", 100, 78);
        assert_eq!(texts(&ui.lines(10)), ["^1red ^7plain"]);
        // \r overwrites from column zero (cl_console.c:484-486).
        ui.print("\rXY", 200, 78);
        assert_eq!(texts(&ui.lines(10)), ["XY^1d ^7plain"]);
        // A trailing partial line is the bottom line; after
        // a newline the empty current line drops out of the
        // window (cl_console.c:708-710).
        ui.print("\n", 300, 78);
        assert_eq!(texts(&ui.lines(10)), ["XY^1d ^7plain"]);
    }

    #[test]
    fn notify_window_and_skipnotify() {
        let mut ui = ConsoleUi::new();
        ui.print("one\n", 1000, 78);
        ui.print("[skipnotify]quiet\n", 1000, 78);
        ui.print("two\n", 1000, 78);
        // Inside con_notifytime 3s: one and two show, the
        // skipnotify line never does.
        assert_eq!(texts(&ui.notify_lines(3999)), ["one", "two"]);
        // Older than 3000ms: gone (cl_console.c:600-602).
        assert!(ui.notify_lines(4001).is_empty());
        // Toggling the console clears notify
        // (cl_console.c:86).
        ui.toggle_console(false);
        assert!(ui.notify_lines(1000).is_empty());
    }

    #[test]
    fn scrollback_capacity_and_page_keys() {
        let mut ui = ConsoleUi::new();
        // Width 78 gives 32768/78 = 420 lines of scrollback.
        for i in 0..500 {
            let mut line = alloc::format!("line{i}\n");
            ui.print(&line, i, 78);
            line.clear();
        }
        let all = ui.lines(1000);
        assert_eq!(all.len(), 419);
        assert_eq!(all[0].text, "line81");
        assert_eq!(all[418].text, "line499");
        // Page up moves the window two lines
        // (cl_console.c:832-836).
        ui.set_catcher(KEYCATCH_CONSOLE);
        ui.key(K_PGUP, None, true);
        let window = ui.lines(3);
        assert_eq!(texts(&window), ["line495", "line496", "line497"]);
        ui.key(K_PGDN, None, true);
        assert_eq!(texts(&ui.lines(1)), ["line499"]);
    }

    #[test]
    fn field_editing_operations() {
        let mut ui = ConsoleUi::new();
        ui.set_catcher(KEYCATCH_CONSOLE);
        type_text(&mut ui, "hello");
        assert_eq!(ui.field(), (String::from("hello"), 5));
        ui.key(K_LEFTARROW, None, true);
        ui.key(K_LEFTARROW, None, true);
        type_text(&mut ui, "X");
        assert_eq!(ui.field(), (String::from("helXlo"), 4));
        // Delete removes at cursor; backspace before it.
        ui.key(K_DEL, None, true);
        assert_eq!(ui.field().0, "helXo");
        ui.key(K_BACKSPACE, None, true);
        assert_eq!(ui.field(), (String::from("helo"), 3));
        // Home/end keys and ctrl-A/ctrl-E agree.
        ui.key(K_HOME, None, true);
        assert_eq!(ui.field().1, 0);
        ui.key(5, Some('\u{5}'), true);
        assert_eq!(ui.field().1, 4);
        ui.key(1, Some('\u{1}'), true);
        assert_eq!(ui.field().1, 0);
        // Insert toggles overstrike (cl_retained.c:668-670).
        ui.key(K_INS, None, true);
        type_text(&mut ui, "H");
        assert_eq!(ui.field(), (String::from("Helo"), 1));
        ui.key(K_INS, None, true);
        // Ctrl-C clears (cl_retained.c:703-706).
        ui.key(3, Some('\u{3}'), true);
        assert_eq!(ui.field(), (String::from(""), 0));
        // Cursor clamps at both ends.
        ui.key(K_LEFTARROW, None, true);
        assert_eq!(ui.field().1, 0);
        type_text(&mut ui, "ab");
        ui.key(K_RIGHTARROW, None, true);
        assert_eq!(ui.field().1, 2);
    }

    #[test]
    fn field_max_length() {
        let mut ui = ConsoleUi::new();
        ui.set_catcher(KEYCATCH_CONSOLE);
        for _ in 0..300 {
            ui.key('a' as i32, Some('a'), true);
        }
        // MAX_EDIT_LINE - 2 = 254 (cl_retained.c:749-752).
        assert_eq!(ui.field().0.len(), 254);
        assert_eq!(ui.field().1, 254);
    }

    #[test]
    fn enter_executes_and_records_history() {
        let mut ui = ConsoleUi::new();
        ui.set_catcher(KEYCATCH_CONSOLE);
        // Empty enter: nothing, no history
        // (cl_retained.c:812-814).
        assert_eq!(ui.key(K_ENTER, None, true), ConsoleEffect::None);
        assert!(ui.history().is_empty());
        // Slash command strips the slash.
        type_text(&mut ui, "/map aggressor");
        assert_eq!(
            ui.key(K_ENTER, None, true),
            ConsoleEffect::Execute(String::from("map aggressor"))
        );
        // Plain text chats through cmd say under con_autochat.
        type_text(&mut ui, "hello all");
        assert_eq!(
            ui.key(K_ENTER, None, true),
            ConsoleEffect::Execute(String::from("cmd say hello all"))
        );
        // History keeps lines as typed, duplicates included.
        type_text(&mut ui, "/map aggressor");
        ui.key(K_ENTER, None, true);
        assert_eq!(
            ui.history(),
            ["/map aggressor", "hello all", "/map aggressor"]
        );
        assert_eq!(ui.field().0, "");
    }

    #[test]
    fn history_navigation_bounds() {
        let mut ui = ConsoleUi::new();
        ui.set_catcher(KEYCATCH_CONSOLE);
        ui.load_history(alloc::vec![String::from("first"), String::from("second"),]);
        // In-progress text is overwritten, not preserved
        // (cl_retained.c:856).
        type_text(&mut ui, "draft");
        ui.key(K_UPARROW, None, true);
        assert_eq!(ui.field().0, "second");
        ui.key(K_UPARROW, None, true);
        assert_eq!(ui.field().0, "first");
        // Oldest line sticks.
        ui.key(K_UPARROW, None, true);
        assert_eq!(ui.field().0, "first");
        ui.key(K_DOWNARROW, None, true);
        assert_eq!(ui.field().0, "second");
        // Past the newest clears instead of restoring draft
        // (cl_retained.c:863-868).
        ui.key(K_DOWNARROW, None, true);
        assert_eq!(ui.field().0, "");
        ui.key(K_DOWNARROW, None, true);
        assert_eq!(ui.field().0, "");
    }

    #[test]
    fn history_ring_caps_at_32() {
        let mut ui = ConsoleUi::new();
        ui.set_catcher(KEYCATCH_CONSOLE);
        for i in 0..40 {
            type_text(&mut ui, &alloc::format!("/cmd{i}"));
            ui.key(K_ENTER, None, true);
        }
        let history = ui.history();
        assert_eq!(history.len(), COMMAND_HISTORY);
        assert_eq!(history[0], "/cmd8");
        assert_eq!(history[31], "/cmd39");
        // Load keeps the newest 32 as well.
        ui.load_history((0..40).map(|i| alloc::format!("h{i}")).collect());
        assert_eq!(ui.history()[0], "h8");
        assert_eq!(ui.history().len(), 32);
    }

    #[test]
    fn chat_send_and_cancel() {
        let mut ui = ConsoleUi::new();
        ui.set_catcher(KEYCATCH_MESSAGE);
        type_text(&mut ui, "gg");
        assert_eq!(ui.field().0, "gg");
        assert_eq!(
            ui.key(K_ENTER, None, true),
            ConsoleEffect::Chat {
                team: false,
                text: String::from("gg"),
            }
        );
        // Sending closes message mode and clears the field
        // (cl_retained.c:956-957).
        assert_eq!(ui.catcher() & KEYCATCH_MESSAGE, 0);
        ui.set_catcher(KEYCATCH_MESSAGE);
        type_text(&mut ui, "never sent");
        assert_eq!(
            ui.key(K_ESCAPE, None, true),
            ConsoleEffect::CatcherChanged(0)
        );
        assert_eq!(ui.field().0, "");
        // Empty enter closes without sending.
        ui.set_catcher(KEYCATCH_MESSAGE);
        assert_eq!(
            ui.key(K_ENTER, None, true),
            ConsoleEffect::CatcherChanged(0)
        );
    }

    #[test]
    fn toggle_guard_and_catcher_routing() {
        let mut ui = ConsoleUi::new();
        // Disconnected with console only: refused
        // (cl_console.c:75-77).
        ui.set_catcher(KEYCATCH_CONSOLE);
        assert_eq!(ui.toggle_console(true), ConsoleEffect::None);
        assert_eq!(ui.catcher(), KEYCATCH_CONSOLE);
        // Connected toggles off; autoclear empties the field.
        type_text(&mut ui, "draft");
        assert_eq!(ui.toggle_console(false), ConsoleEffect::CatcherChanged(0));
        assert_eq!(ui.field().0, "");
        assert_eq!(
            ui.toggle_console(false),
            ConsoleEffect::CatcherChanged(KEYCATCH_CONSOLE)
        );
        // UI catcher takes keys away from the console.
        ui.set_catcher(KEYCATCH_UI);
        type_text(&mut ui, "x");
        assert_eq!(ui.field().0, "");
        // Key releases never edit.
        ui.set_catcher(KEYCATCH_CONSOLE);
        ui.key('x' as i32, Some('x'), false);
        assert_eq!(ui.field().0, "");
    }

    #[test]
    fn dump_shape() {
        let mut ui = ConsoleUi::new();
        ui.print("\n\n^1colored   \nplain\n", 100, 78);
        // Leading blanks skipped, colors stripped, trailing
        // spaces trimmed, current empty line included
        // (cl_console.c:226-258).
        assert_eq!(ui.dump(), "colored\nplain\n\n");
        let empty = ConsoleUi::new();
        assert_eq!(empty.dump(), "");
    }

    #[test]
    fn resize_truncates_and_keeps_newest() {
        let mut ui = ConsoleUi::new();
        ui.print("abcdefghij\nsecond line here\n", 100, 78);
        ui.print("x\n", 200, 5);
        // Con_CheckResize keeps lines truncated to the new
        // width (cl_console.c:324-340).
        assert_eq!(texts(&ui.lines(10)), ["abcde", "secon", "x"]);
    }
}
