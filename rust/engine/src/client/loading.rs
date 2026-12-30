//! The host-stepped loading state machine: connecting, gamestate
//! and asset load, primed, then session begin. The host advances
//! one step at a time and calls the client side
//! (`ClientGame::shell_frame` with [`LoadingProgress`]) between
//! steps, so loading progress draws and no capability call
//! re-enters the game to refresh the screen. S3 scaffold (#199):
//! the machine and its step order are real; the work inside each
//! step (transport, gamestate parse, asset registration) is the
//! fill's, wired over core client mechanism.

use contracts::{LoadingProgress, LoadingStage};

/// One step of loading, in host order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadingStep {
    /// Connect / challenge exchange with the server.
    Connecting,
    /// Gamestate parse and asset registration.
    Loading,
    /// First snapshot primed; session begin is next.
    Primed,
    /// Loading finished; the host begins the session.
    Done,
}

/// The loading machine's state between host steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadingState {
    step: LoadingStep,
}

impl LoadingState {
    pub fn new() -> Self {
        LoadingState {
            step: LoadingStep::Connecting,
        }
    }

    /// The machine at a named stage (the host syncs it to the
    /// core session state the packet legs drive).
    pub fn at(stage: LoadingStage) -> Self {
        LoadingState {
            step: match stage {
                LoadingStage::Connecting => LoadingStep::Connecting,
                LoadingStage::Loading => LoadingStep::Loading,
                LoadingStage::Primed => LoadingStep::Primed,
            },
        }
    }

    pub fn step(&self) -> LoadingStep {
        self.step
    }

    pub fn done(&self) -> bool {
        self.step == LoadingStep::Done
    }

    /// What the shell is told while this step runs.
    pub fn progress(&self) -> LoadingProgress {
        LoadingProgress {
            stage: match self.step {
                LoadingStep::Connecting => LoadingStage::Connecting,
                LoadingStep::Loading => LoadingStage::Loading,
                LoadingStep::Primed | LoadingStep::Done => LoadingStage::Primed,
            },
        }
    }

    /// Advances one step; returns the step now current. Stepping
    /// a finished machine stays finished.
    pub fn advance(&mut self) -> LoadingStep {
        self.step = match self.step {
            LoadingStep::Connecting => LoadingStep::Loading,
            LoadingStep::Loading => LoadingStep::Primed,
            LoadingStep::Primed => LoadingStep::Done,
            LoadingStep::Done => LoadingStep::Done,
        };
        self.step
    }
}

impl Default for LoadingState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_run_in_order_and_stay_done() {
        let mut loading = LoadingState::new();
        assert_eq!(loading.progress().stage, LoadingStage::Connecting);
        assert_eq!(loading.advance(), LoadingStep::Loading);
        assert_eq!(loading.advance(), LoadingStep::Primed);
        assert!(!loading.done());
        assert_eq!(loading.advance(), LoadingStep::Done);
        assert!(loading.done());
        assert_eq!(loading.advance(), LoadingStep::Done);
    }
}
