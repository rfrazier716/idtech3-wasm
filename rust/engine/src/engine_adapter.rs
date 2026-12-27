//! Adapter between the host contract and the runtime engine
//! step (Emscripten removal E4.3, beside the product).
//!
//! The contract delivers a [`FrameInput`] per animation
//! frame; the engine step consumes [`StepInput`] values in
//! the shape `Com_EventLoop` dispatched. This module is the
//! translation, and it is deliberately narrow: input events
//! that were system events in C become engine events, every
//! other host event stays a host event for the subsystem
//! that owns it (GL context, audio, storage, clipboard), and
//! step legs that face the embedder become host requests.
//! Nothing here calls into the engine or the host.

use alloc::vec::Vec;

use runtime::engine_step::{
    EngineEvent, FaultAction, RecoveryStep, StepFacts, StepInput, StepLeg, StepOutcome,
};
use runtime::engine_wiring::{Subsystems, WiringOutcome};

use crate::contract::{Fault, FaultCode, FrameInput, HostEvent, HostRequest, KeyEvent};

/// Mouse button key codes (`K_MOUSE1` 178 through
/// `K_MOUSE5` 182, keycodes.h) and wheel codes
/// (`K_MWHEELDOWN` 183, `K_MWHEELUP` 184). SDL delivered
/// buttons and wheel as key events; the engine still sees
/// them that way.
pub const K_MOUSE1: i32 = 178;
pub const K_MWHEELDOWN: i32 = 183;
pub const K_MWHEELUP: i32 = 184;

/// Translate one frame delivery into a step input plus the
/// host events that are not system events, in arrival order.
/// Text input expands to char events, as `SE_CHAR` carried
/// one character per event.
pub fn step_input(frame: &FrameInput, facts: StepFacts) -> (StepInput, Vec<HostEvent>) {
    let mut events = Vec::new();
    let mut rest = Vec::new();
    for event in &frame.events {
        match event {
            HostEvent::Key(KeyEvent {
                key,
                down,
                repeat: _,
                time_ms,
            }) => events.push(EngineEvent::Key {
                key: i32::from(*key),
                down: *down,
                time_ms: *time_ms as i32,
            }),
            HostEvent::Text { text, time_ms } => {
                for ch in text.chars() {
                    events.push(EngineEvent::Char {
                        ch: ch as i32,
                        time_ms: *time_ms as i32,
                    });
                }
            }
            HostEvent::MouseMotion { dx, dy, time_ms } => {
                events.push(EngineEvent::Mouse {
                    dx: *dx,
                    dy: *dy,
                    time_ms: *time_ms as i32,
                });
            }
            HostEvent::MouseButton {
                button,
                down,
                time_ms,
            } => {
                if *button < 5 {
                    events.push(EngineEvent::Key {
                        key: K_MOUSE1 + i32::from(*button),
                        down: *down,
                        time_ms: *time_ms as i32,
                    });
                }
            }
            HostEvent::Wheel { dy, time_ms, .. } => {
                // SDL turned a wheel notch into a key press
                // and release; bindings observe both.
                if *dy != 0 {
                    let key = if *dy > 0 { K_MWHEELUP } else { K_MWHEELDOWN };
                    events.push(EngineEvent::Key {
                        key,
                        down: true,
                        time_ms: *time_ms as i32,
                    });
                    events.push(EngineEvent::Key {
                        key,
                        down: false,
                        time_ms: *time_ms as i32,
                    });
                }
            }
            other => rest.push(other.clone()),
        }
    }
    (
        StepInput {
            now_ms: frame.now_ms as i32,
            events,
            facts,
            fault: None,
        },
        rest,
    )
}

/// The embedder-facing request a fault action ends with, if
/// any: a fatal fault presents, a recovered drop does not.
pub fn fault_request(action: &FaultAction) -> Option<HostRequest> {
    action.recovery.iter().find_map(|step| match step {
        RecoveryStep::PresentFatal { message } => Some(HostRequest::Fatal(Fault {
            code: FaultCode::EngineError,
            message: message.clone(),
        })),
        _ => None,
    })
}

/// Host requests an outcome's legs ask for. Pacing is not a
/// request in the browser shape: animation frames pace, and
/// the wait value is for a native host. Present is the
/// renderer's leg, settled by the client step, not here.
pub fn outcome_requests(outcome: &StepOutcome) -> Vec<HostRequest> {
    let mut requests = Vec::new();
    for leg in &outcome.legs {
        match leg {
            StepLeg::ExitHost => requests.push(HostRequest::Exit),
            StepLeg::Fault(action) => {
                if let Some(request) = fault_request(action) {
                    requests.push(request);
                }
            }
            _ => {}
        }
    }
    requests
}

/// Host requests from a settled wiring outcome (E4.3 live legs).
pub fn wiring_requests(outcome: &WiringOutcome) -> Vec<HostRequest> {
    let mut requests = Vec::new();
    for leg in &outcome.settled {
        if matches!(leg, StepLeg::ExitHost) {
            requests.push(HostRequest::Exit);
        }
    }
    if let Some(action) = &outcome.fault
        && let Some(r) = fault_request(action)
    {
        requests.push(r);
    }
    requests
}
pub fn settle_frame<S: Subsystems>(
    wiring: &mut runtime::EngineWiring,
    frame: &FrameInput,
    facts: StepFacts,
    subs: &mut S,
) -> (WiringOutcome, Vec<HostEvent>, Vec<HostRequest>) {
    let (input, rest) = step_input(frame, facts);
    let outcome = wiring.step(input, subs);
    let requests = wiring_requests(&outcome);
    (outcome, rest, requests)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::CanvasSize;
    use runtime::engine_step::{EngineFault, EngineStep};

    #[test]
    fn frame_input_maps_system_events_and_keeps_the_rest() {
        let frame = FrameInput {
            now_ms: 1016,
            events: alloc::vec![
                HostEvent::Key(KeyEvent {
                    key: 65,
                    down: true,
                    repeat: false,
                    time_ms: 1010,
                }),
                HostEvent::Text {
                    text: alloc::string::String::from("hi"),
                    time_ms: 1011,
                },
                HostEvent::MouseButton {
                    button: 0,
                    down: true,
                    time_ms: 1012,
                },
                HostEvent::Wheel {
                    dx: 0,
                    dy: 1,
                    time_ms: 1013,
                },
                HostEvent::Resize(CanvasSize {
                    width: 800,
                    height: 600,
                    scale_milli: 1000,
                }),
            ],
            ..FrameInput::default()
        };
        let (input, rest) = step_input(&frame, StepFacts::default());
        assert_eq!(input.now_ms, 1016);
        assert_eq!(input.events.len(), 6);
        assert!(matches!(
            input.events[3],
            EngineEvent::Key {
                key: 178,
                down: true,
                ..
            }
        ));
        assert!(matches!(
            input.events[4],
            EngineEvent::Key {
                key: 184,
                down: true,
                ..
            }
        ));
        assert!(matches!(
            input.events[5],
            EngineEvent::Key {
                key: 184,
                down: false,
                ..
            }
        ));
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn fatal_fault_becomes_host_request_drop_does_not() {
        let mut engine = EngineStep::new(48, 128, false);
        engine.init(0);
        let drop = engine.raise_fault(EngineFault::drop("x"), 100, false, true);
        assert_eq!(fault_request(&drop), None);
        let fatal = engine.raise_fault(EngineFault::fatal("y"), 5000, false, true);
        assert!(matches!(
            fault_request(&fatal),
            Some(HostRequest::Fatal(Fault {
                code: FaultCode::EngineError,
                ..
            }))
        ));
    }
}
