//! A modal screen stack over the game's own screen type.
//!
//! The game's screens are its own values, per-screen state such as a
//! [`crate::FocusState`] included; the top one draws and takes input.
//! Stock dedups by menu identity (pointer equality), not by contents,
//! so a screen's identity is a key the game names:
//! [`ScreenStack::push_by`] compares keys, and [`ScreenStack::push`] is
//! the shorthand for a plain screen enum compared whole. Comparing
//! whole values that carry state would stack a second copy of a screen
//! whose focus moved, which stock never does. The stack makes no host call: a
//! [`StackChange::Emptied`] is the game's cue to release the key
//! catcher and lock the cursor, a push onto an empty stack its cue to
//! take them, as stock `UI_PushMenu`/`UI_PopMenu` did themselves.
//!
//! C is the spec: `UI_PushMenu` and `UI_PopMenu` in
//! `engine/code/q3_ui/ui_atoms.c`: pushing a screen already on the
//! stack pops back to it instead of stacking a second copy (stock
//! "avoid stacking menus invoked by hotkeys"); the stock depth is
//! `MAX_MENUDEPTH` (8). Stock overflow and underflow are fatal errors;
//! here a full push is refused with [`StackChange::Full`] and a pop on
//! an empty stack is [`StackChange::Unchanged`].

use alloc::vec::Vec;

/// What a stack operation did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackChange {
    /// Pushed onto a stack that was empty: the shell opens.
    Opened,
    /// Pushed on top of another screen.
    Pushed,
    /// The screen was already on the stack; everything above it was
    /// dropped and it is on top again.
    Returned,
    /// Popped, and a screen remains.
    Popped,
    /// Popped the last screen, or cleared: the shell closes.
    Emptied,
    /// At capacity; nothing pushed.
    Full,
    /// Nothing to pop.
    Unchanged,
}

/// The stack. Game-owned; lives on `ClientGame` across sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenStack<S> {
    screens: Vec<S>,
    capacity: usize,
}

impl<S> ScreenStack<S> {
    /// The stock depth.
    pub const STOCK_DEPTH: usize = 8;

    /// An empty stack holding at most `capacity` screens.
    pub fn new(capacity: usize) -> Self {
        Self {
            screens: Vec::new(),
            capacity,
        }
    }

    pub fn top(&self) -> Option<&S> {
        self.screens.last()
    }

    pub fn top_mut(&mut self) -> Option<&mut S> {
        self.screens.last_mut()
    }

    pub fn depth(&self) -> usize {
        self.screens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.screens.is_empty()
    }

    pub fn screens(&self) -> &[S] {
        &self.screens
    }

    /// Pushes `screen`, or returns to the screen already on the stack
    /// with the same `key` (stock `UI_PushMenu` identity test). On a
    /// return the stored screen, with its state, is kept and `screen` is
    /// dropped, as stock keeps the one `menuframework_s`; the game resets
    /// focus itself if it wants the stock `cursor = 0`.
    pub fn push_by<K: PartialEq>(&mut self, screen: S, key: impl Fn(&S) -> K) -> StackChange {
        let wanted = key(&screen);
        if let Some(at) = self.screens.iter().position(|s| key(s) == wanted) {
            self.screens.truncate(at + 1);
            return StackChange::Returned;
        }
        if self.screens.len() >= self.capacity {
            return StackChange::Full;
        }
        let opened = self.screens.is_empty();
        self.screens.push(screen);
        if opened {
            StackChange::Opened
        } else {
            StackChange::Pushed
        }
    }

    /// Pops the top screen.
    pub fn pop(&mut self) -> StackChange {
        if self.screens.pop().is_none() {
            StackChange::Unchanged
        } else if self.screens.is_empty() {
            StackChange::Emptied
        } else {
            StackChange::Popped
        }
    }

    /// Empties the stack (stock `UI_ForceMenuOff`); `Emptied`, or
    /// `Unchanged` when already empty.
    pub fn clear(&mut self) -> StackChange {
        if self.screens.is_empty() {
            StackChange::Unchanged
        } else {
            self.screens.clear();
            StackChange::Emptied
        }
    }

    /// Replaces the top screen in place (`Pushed` semantics for the
    /// game: no stacking), or pushes onto an empty stack (`Opened`).
    /// Replacing with a screen whose `key` is already lower on the
    /// stack returns to that screen instead of duplicating it
    /// ([`StackChange::Returned`], stored screen kept, as
    /// [`Self::push_by`]); replacing the top with its own key updates
    /// it in place.
    pub fn replace_by<K: PartialEq>(&mut self, screen: S, key: impl Fn(&S) -> K) -> StackChange {
        let wanted = key(&screen);
        if let Some(at) = self.screens.iter().position(|s| key(s) == wanted)
            && at + 1 < self.screens.len()
        {
            self.screens.truncate(at + 1);
            return StackChange::Returned;
        }
        if let Some(top) = self.screens.last_mut() {
            *top = screen;
            StackChange::Pushed
        } else if self.capacity == 0 {
            StackChange::Full
        } else {
            self.screens.push(screen);
            StackChange::Opened
        }
    }
}

impl<S: PartialEq> ScreenStack<S> {
    /// [`Self::push_by`] with the whole screen as its key: for a plain
    /// screen enum with its state kept elsewhere.
    pub fn push(&mut self, screen: S) -> StackChange {
        if let Some(at) = self.screens.iter().position(|s| *s == screen) {
            self.screens.truncate(at + 1);
            return StackChange::Returned;
        }
        if self.screens.len() >= self.capacity {
            return StackChange::Full;
        }
        let opened = self.screens.is_empty();
        self.screens.push(screen);
        if opened {
            StackChange::Opened
        } else {
            StackChange::Pushed
        }
    }

    /// [`Self::replace_by`] with the whole screen as its key: for a
    /// plain screen enum with its state kept elsewhere.
    pub fn replace(&mut self, screen: S) -> StackChange {
        if let Some(at) = self.screens.iter().position(|s| *s == screen)
            && at + 1 < self.screens.len()
        {
            self.screens.truncate(at + 1);
            return StackChange::Returned;
        }
        if let Some(top) = self.screens.last_mut() {
            *top = screen;
            StackChange::Pushed
        } else if self.capacity == 0 {
            StackChange::Full
        } else {
            self.screens.push(screen);
            StackChange::Opened
        }
    }
}
