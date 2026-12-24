//! The engine services the host may call directly: every method must
//! be unable to raise under its stated precondition. The precondition
//! is part of the contract: the host establishes it in Rust before the
//! call, and the binder shim asserts it in debug builds (M3.11). A C
//! operation that may raise is never here; it is an
//! [`EngineRequest`](super::EngineRequest) the shim performs while no
//! Rust frame is live.
//!
//! Design: `docs/architecture.md`, Server host, Engine services. Each
//! method becomes one `idt3_c_sv_*` seam at the flip, with the
//! cannot-raise justification copied into `seams.toml`.

use alloc::vec::Vec;

/// The kinds of address the host holds. `NA_BAD` is deliberately not
/// representable: it is the kind whose send path can raise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressKind {
    Ip,
    Ip6,
    Broadcast,
    Multicast6,
    Loopback,
    Bot,
}

/// A network address as the host holds it: kind, address bytes (IPv4
/// uses the first four, the rest zero), port, and IPv6 link scope.
/// Rust never parses or formats addresses; spelling stays C's job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub kind: AddressKind,
    pub bytes: [u8; 16],
    pub port: u16,
    pub scope: u32,
}

/// An open file, opaque to the host: the value is the engine's handle
/// and only the engine interprets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHandle(u32);

impl FileHandle {
    pub const fn new(raw: u32) -> Self {
        FileHandle(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// The mounted paks' checksum strings, copied out before returning.
/// `FS_ComparePaks` and `FS_FileIsInPAK` are answered in Rust from
/// these (the purity module's job, M3.5), so the one checksums service
/// covers the four C queries the architecture lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PakChecksums {
    pub loaded: Vec<u8>,
    pub referenced: Vec<u8>,
}

/// Services that cannot raise, under each method's precondition.
pub trait Engine {
    /// `Sys_Milliseconds`. Cannot raise: reads the virtual clock or
    /// `gettimeofday` only; no error path.
    fn milliseconds(&mut self) -> i32;

    /// `NET_SendPacket`. Cannot raise for the address kinds the host
    /// holds: `NA_BAD`/`NA_BOT` return early and loopback is handled
    /// in C, so the bad-address `Com_Error` is unreachable.
    /// Precondition: `to.kind` is one of [`AddressKind`]'s arms, which
    /// the type already guarantees. The packet-delay queue's zone
    /// allocation raise is the accepted allocator class.
    fn send_packet(&mut self, to: &Address, packet: &[u8]);

    /// `Netchan_Transmit` on seat `seat`'s channel. Its only raise is
    /// an oversize message. Precondition: the host checks the length
    /// in Rust first and turns an oversize message into `RaiseDrop`
    /// itself, preserving the `ERR_DROP` semantics without the
    /// longjmp (M3.4 owns the check).
    fn netchan_transmit(&mut self, seat: usize, message: &[u8]);

    /// `Netchan_TransmitNextFragment` on seat `seat`'s channel.
    /// Cannot raise: no raise in the body; sends under the same
    /// address precondition as [`Engine::send_packet`]. Returns
    /// whether unsent fragments remain and the packet size
    /// sent, which the rate mirror stamps (M3.6 scaffold: the
    /// M3.4 shape returned only the flag, and `SV_RateMsec`
    /// reads `lastSentSize` after a fragment send).
    fn netchan_transmit_next_fragment(&mut self, seat: usize) -> (bool, usize);

    /// `Netchan_Process` on seat `seat`'s channel. Cannot raise:
    /// verdicts are return values; the body only prints (the
    /// showpackets/showdrop log stays on the C side). Returns
    /// whether the packet was accepted as current; when it was,
    /// `message` holds the payload after the netchan header
    /// (starting at `serverId`), assembled across fragments
    /// when the packet completed one. The binder shim
    /// normalizes C's in-place assembly to that shape at M3.11.
    /// (M3.4 scaffold amendment: the M3.1 shape returned only
    /// the verdict and lost the message intake reads.)
    fn netchan_process(&mut self, seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool;

    /// `FS_FOpenFileRead`. Raises only on a NULL filename, an
    /// uninitialized filesystem, or reopening a pak for `uniqueFILE`.
    /// Preconditions: `name` is a real name from Rust, the host runs
    /// only after FS init, and `uniqueFILE` is always false;
    /// downloads read through the shared handle in chunks. Returns
    /// the handle and the file's length, or `None` when absent.
    fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)>;

    /// `FS_Read`. Cannot raise: reads into a Rust-owned buffer through
    /// a handle from [`Engine::fs_open_read`]; a short read is a
    /// return value, the count actually read.
    fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> usize;

    /// `FS_Write`. Cannot raise: writes from a Rust-owned buffer
    /// through a valid handle; needed by the game FS traps and the
    /// ban file. Note (M3.1b finding): the architecture's service
    /// list has no open-for-write counterpart, so where a write
    /// handle comes from is undecided until M3.7/M3.9b; this method
    /// is scaffolded as listed and the opener is an open question,
    /// not something to improvise around.
    fn fs_write(&mut self, file: FileHandle, bytes: &[u8]) -> usize;

    /// `FS_FCloseFile`. Cannot raise: closing a handle the host owns;
    /// no error path.
    fn fs_close(&mut self, file: FileHandle);

    /// `SV_BotFrame` through the botlib adapter
    /// (`idt3_c_bot_start_frame`, architecture.md Botlib):
    /// bots think at map time `time`. Cannot raise under the
    /// adapter's capture rule: `PRT_EXIT` is recorded and
    /// checked after the call, and no hunk marks are set
    /// while botlib runs (M3.10 sequencing). The frame calls
    /// it where C does; the adapter itself lands at M3.7.
    fn bot_frame(&mut self, time: i32);

    /// `FS_LoadedPakChecksums` and `FS_ReferencedPakChecksums`, copied
    /// out as owned strings. Cannot raise: pure queries over the
    /// mounted search paths under the same initialized precondition
    /// as [`Engine::fs_open_read`].
    fn fs_checksums(&mut self) -> PakChecksums;
}
