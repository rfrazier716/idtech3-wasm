//! The native SDK game slot behind [`Game`]: a type-erased
//! `Box<dyn GameModule>` driven through the typed host
//! face of the same dispatch the QVM guest traps into.
//! Registration is the app `ModuleSpec` constructor shape;
//! nothing here names a concrete game.

use alloc::boxed::Box;
use alloc::vec::Vec;

use game_api::{GameAnswer as SdkAnswer, GameCall as SdkCall, GameModule};
use sdk_types::Seat;

use super::game::{Game, GameAnswer, GameCall, GameSink};
use super::qvm_game::QvmGame;
use crate::output::Fault;

fn seat(index: usize) -> Seat {
    Seat::new(index as u32)
}

pub(crate) fn sdk_call(call: GameCall) -> SdkCall {
    match call {
        GameCall::Init {
            level_time,
            random_seed,
            restart,
        } => SdkCall::Init {
            level_time_ms: level_time,
            random_seed,
            restart,
        },
        GameCall::Shutdown { restart } => SdkCall::Shutdown { restart },
        GameCall::ClientConnect {
            seat: index,
            first_time,
            is_bot,
        } => SdkCall::ClientConnect {
            seat: seat(index),
            first_time,
            is_bot,
        },
        GameCall::ClientBegin { seat: index } => SdkCall::ClientBegin { seat: seat(index) },
        GameCall::ClientUserinfoChanged { seat: index } => {
            SdkCall::ClientUserInfoChanged { seat: seat(index) }
        }
        GameCall::ClientDisconnect { seat: index } => {
            SdkCall::ClientDisconnect { seat: seat(index) }
        }
        GameCall::ClientCommand { seat: index } => {
            SdkCall::ClientCommand { seat: seat(index) }
        }
        GameCall::ClientThink { seat: index } => SdkCall::ClientThink { seat: seat(index) },
        GameCall::RunFrame { time } => SdkCall::RunFrame {
            level_time_ms: time,
        },
        GameCall::ConsoleCommand => SdkCall::ConsoleCommand,
        GameCall::BotAiStartFrame { time } => SdkCall::BotAiStartFrame {
            level_time_ms: time,
        },
    }
}

fn answer(answer: SdkAnswer) -> GameAnswer {
    match answer {
        SdkAnswer::Done => GameAnswer::Done,
        SdkAnswer::ClientConnect { allow, deny_reason } => {
            if allow {
                GameAnswer::Done
            } else {
                GameAnswer::Refused(deny_reason.into_bytes())
            }
        }
        SdkAnswer::ConsoleCommand { handled } => GameAnswer::Claimed(handled),
    }
}

fn fault(fault: sdk_types::ModuleFault) -> Fault {
    if fault.is_fatal() {
        Fault::Fatal(alloc::string::String::from(fault.message()))
    } else {
        Fault::Drop(alloc::string::String::from(fault.message()))
    }
}

/// One native game module, constructed fresh at map load
/// by the app registration and driven per call.
pub struct NativeGame {
    module: Box<dyn GameModule>,
    loaded: bool,
}

impl NativeGame {
    pub fn new(module: Box<dyn GameModule>) -> Self {
        Self {
            module,
            loaded: false,
        }
    }
}

impl Game for NativeGame {
    fn call(&mut self, sink: &mut dyn GameSink, call: GameCall) -> Result<GameAnswer, Fault> {
        if !self.loaded {
            return Err(Fault::Drop(alloc::string::String::from(
                "VM_Create on game failed",
            )));
        }
        let host = sink.game_host();
        let result = self
            .module
            .dispatch(host, sdk_call(call))
            .map(answer)
            .map_err(fault)?;
        // Nested calls deferred by host methods whose
        // return cannot carry a step settle now, in order,
        // each resumed through the host before the next.
        let mut deferred: Vec<SdkCall> = sink.take_deferred();
        while !deferred.is_empty() {
            let nested = deferred.remove(0);
            let host = sink.game_host();
            let nested_answer = self.module.dispatch(host, nested).map_err(fault)?;
            let host = sink.game_host();
            let mut step = host.resume(nested, nested_answer).map_err(fault)?;
            loop {
                match step {
                    sdk_types::HostStep::Done(()) => break,
                    sdk_types::HostStep::Nested(next) => {
                        let host = sink.game_host();
                        let next_answer =
                            self.module.dispatch(host, next).map_err(fault)?;
                        let host = sink.game_host();
                        step = host.resume(next, next_answer).map_err(fault)?;
                    }
                }
            }
            deferred.extend(sink.take_deferred());
        }
        Ok(result)
    }
    fn needs_image(&self) -> bool {
        false
    }
    fn is_native(&self) -> bool {
        true
    }
    fn with_world(
        &mut self,
        _located: Option<super::traps::LocatedData>,
        f: &mut dyn FnMut(&mut dyn game_api::WorldEntities),
    ) {
        self.module.with_world_entities(f);
    }
    fn load(&mut self, _image: &[u8]) -> Result<(), Fault> {
        self.loaded = true;
        Ok(())
    }
    fn restart(&mut self) -> Result<(), Fault> {
        self.loaded = true;
        Ok(())
    }
    fn unload(&mut self) {
        self.loaded = false;
    }
}

/// The game slot composition drives: legacy QVM or native
/// SDK module, chosen at registration. Mixed slots are
/// per-slot choices, so this enum is the whole switch.
pub enum GameSlot {
    Qvm(QvmGame),
    Native(NativeGame),
}

impl GameSlot {
    pub fn qvm() -> Self {
        GameSlot::Qvm(QvmGame::empty())
    }
    pub fn native(module: Box<dyn GameModule>) -> Self {
        GameSlot::Native(NativeGame::new(module))
    }
}

impl Game for GameSlot {
    fn call(&mut self, sink: &mut dyn GameSink, call: GameCall) -> Result<GameAnswer, Fault> {
        match self {
            GameSlot::Qvm(game) => game.call(sink, call),
            GameSlot::Native(game) => game.call(sink, call),
        }
    }
    fn needs_image(&self) -> bool {
        match self {
            GameSlot::Qvm(game) => game.needs_image(),
            GameSlot::Native(game) => game.needs_image(),
        }
    }
    fn is_native(&self) -> bool {
        match self {
            GameSlot::Qvm(game) => game.is_native(),
            GameSlot::Native(game) => game.is_native(),
        }
    }
    fn with_world(
        &mut self,
        located: Option<super::traps::LocatedData>,
        f: &mut dyn FnMut(&mut dyn game_api::WorldEntities),
    ) {
        match self {
            GameSlot::Qvm(game) => game.with_world(located, f),
            GameSlot::Native(game) => game.with_world(located, f),
        }
    }
    fn guest_mut(&mut self) -> Option<&mut dyn super::game::GuestAccess> {
        match self {
            GameSlot::Qvm(game) => game.guest_mut(),
            GameSlot::Native(game) => game.guest_mut(),
        }
    }
    fn code_length(&self) -> i32 {
        match self {
            GameSlot::Qvm(game) => game.code_length(),
            GameSlot::Native(game) => game.code_length(),
        }
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        match self {
            GameSlot::Qvm(game) => game.load(image),
            GameSlot::Native(game) => game.load(image),
        }
    }
    fn restart(&mut self) -> Result<(), Fault> {
        match self {
            GameSlot::Qvm(game) => Game::restart(game),
            GameSlot::Native(game) => Game::restart(game),
        }
    }
    fn unload(&mut self) {
        match self {
            GameSlot::Qvm(game) => game.unload(),
            GameSlot::Native(game) => game.unload(),
        }
    }
}
