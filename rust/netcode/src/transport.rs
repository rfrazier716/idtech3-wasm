//! The datagram transport contract: unreliable, unordered bytes addressed
//! to an opaque endpoint.
//!
//! Engine and game code use this contract unchanged over in-memory
//! transport, native UDP, and a browser callback suitable for an
//! unordered/unreliable WebRTC DataChannel. Sequencing, fragments,
//! reliable commands, qport, challenge numbers, and rate limiting are
//! engine protocol above this layer. An adapter must not silently add
//! ordering, retransmission, reliability, or truncation.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// Adapter-owned endpoint identity. Equality is the whole meaning; engine
/// code must not parse it as an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EndpointId(pub u64);

/// What the adapter knows about where an endpoint sits. `Unknown` is a
/// real answer, especially for browser peers; it is not loopback or LAN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locality {
    Unknown,
    Local,
    Lan,
    Remote,
}

/// Legacy IP facts, present only when the adapter actually has them.
/// Ban matching and old address spelling use these; challenge identity
/// does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpFacts {
    V4 {
        address: [u8; 4],
        port: u16,
    },
    V6 {
        address: [u8; 16],
        port: u16,
        scope: u32,
    },
}

/// Facts the engine may use about one endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointFacts {
    pub id: EndpointId,
    /// Display spelling supplied by the adapter. Bytes, because legacy
    /// console text is bytes.
    pub display: Vec<u8>,
    pub locality: Locality,
    pub ip: Option<IpFacts>,
}

/// A capability an adapter may or may not have. Absence is reported, not
/// faked as a successful send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    Broadcast,
    Multicast,
    Discovery,
    MasterServer,
    AuthorizeServer,
    Resolve,
}

/// Adapter facts that do not change per datagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Largest datagram the adapter can carry whole. Stock protocol
    /// fragmentation stays above this layer; too-large is explicit.
    pub max_datagram: usize,
    pub broadcast: bool,
    pub multicast: bool,
    pub discovery: bool,
    pub master_server: bool,
    pub authorize_server: bool,
    pub resolve: bool,
}

impl Capabilities {
    pub const fn supports(&self, capability: Capability) -> bool {
        match capability {
            Capability::Broadcast => self.broadcast,
            Capability::Multicast => self.multicast,
            Capability::Discovery => self.discovery,
            Capability::MasterServer => self.master_server,
            Capability::AuthorizeServer => self.authorize_server,
            Capability::Resolve => self.resolve,
        }
    }
}

/// Where one datagram goes. Master and authorize destinations are
/// adapter-resolved services, not engine-parsed addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Endpoint(EndpointId),
    Broadcast,
    Multicast,
    MasterServer,
    AuthorizeServer,
}

/// Adapter failure detail. Codes are adapter-local diagnostics; engine
/// behavior keys off the outcome arm, not the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterError {
    pub code: u32,
}

/// Result of one send attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Sent,
    WouldBlock,
    TooLarge { max_datagram: usize },
    UnknownEndpoint,
    Unsupported(Capability),
    Error(AdapterError),
}

/// Why a textual endpoint could not be resolved by this adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolveError {
    Unsupported,
    NotFound,
    Error(AdapterError),
}

/// One received datagram and the facts for its sender.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inbound {
    pub from: EndpointFacts,
    pub bytes: Vec<u8>,
}

/// The transport contract every adapter implements.
///
/// Implementations deliver datagrams as they arrive. Loss, reorder, and
/// duplicates are visible to the engine; hiding them is a defect.
pub trait Transport {
    fn capabilities(&self) -> Capabilities;

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts>;

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError>;

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome;

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError>;
}

/// Deterministic in-memory adapter for lockstep tests.
///
/// Sent datagrams collect in an outbox the test driver moves by hand, so
/// loss, delay, reorder, and duplicates are scripted explicitly rather
/// than hidden inside the adapter. Inbound datagrams are injected with
/// [`Self::inject`].
#[derive(Debug)]
pub struct InMemoryTransport {
    capabilities: Capabilities,
    endpoints: Vec<EndpointFacts>,
    outbox: VecDeque<(Destination, Vec<u8>)>,
    inbox: VecDeque<Inbound>,
}

impl InMemoryTransport {
    pub fn new(capabilities: Capabilities, endpoints: Vec<EndpointFacts>) -> Self {
        Self {
            capabilities,
            endpoints,
            outbox: VecDeque::new(),
            inbox: VecDeque::new(),
        }
    }

    /// Removes the oldest sent datagram, if any.
    pub fn take_sent(&mut self) -> Option<(Destination, Vec<u8>)> {
        let _ = (&self.outbox, &self.inbox);
        todo!("M5.2 executor: in-memory outbox")
    }

    /// Queues one inbound datagram for [`Transport::recv`].
    pub fn inject(&mut self, inbound: Inbound) {
        let _ = inbound;
        todo!("M5.2 executor: in-memory inbox")
    }
}

impl Transport for InMemoryTransport {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.endpoints.iter().find(|facts| facts.id == id).cloned()
    }

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let _ = text;
        todo!("M5.2 executor: in-memory resolve by display spelling")
    }

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome {
        let _ = (to, bytes);
        todo!("M5.2 executor: in-memory send outcomes")
    }

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        todo!("M5.2 executor: in-memory receive")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities() -> Capabilities {
        Capabilities {
            max_datagram: 1400,
            broadcast: false,
            multicast: false,
            discovery: false,
            master_server: false,
            authorize_server: false,
            resolve: true,
        }
    }

    fn peer() -> EndpointFacts {
        EndpointFacts {
            id: EndpointId(7),
            display: b"peer-7".to_vec(),
            locality: Locality::Unknown,
            ip: None,
        }
    }

    #[test]
    #[ignore = "M5.2 executor fills in-memory send/receive"]
    fn in_memory_moves_datagrams_without_hiding_reorder_or_duplicates() {
        let mut transport = InMemoryTransport::new(capabilities(), alloc::vec![peer()]);
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(7)), b"first"),
            SendOutcome::Sent
        );
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(7)), b"second"),
            SendOutcome::Sent
        );
        // The driver, not the adapter, chooses delivery order and loss.
        let second = transport.take_sent().expect("one sent datagram");
        let first = transport.take_sent().expect("another sent datagram");
        transport.inject(Inbound {
            from: peer(),
            bytes: first.1.clone(),
        });
        transport.inject(Inbound {
            from: peer(),
            bytes: second.1,
        });
        transport.inject(Inbound {
            from: peer(),
            bytes: first.1,
        });
        let mut received = Vec::new();
        while let Some(inbound) = transport.recv().expect("receive") {
            received.push(inbound.bytes);
        }
        assert_eq!(
            received,
            alloc::vec![b"first".to_vec(), b"second".to_vec(), b"first".to_vec()]
        );
    }

    #[test]
    #[ignore = "M5.2 executor fills in-memory send outcomes"]
    fn in_memory_reports_too_large_unknown_and_unsupported_explicitly() {
        let mut transport = InMemoryTransport::new(capabilities(), alloc::vec![peer()]);
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(7)), &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(99)), b"x"),
            SendOutcome::UnknownEndpoint
        );
        assert_eq!(
            transport.send(Destination::Broadcast, b"x"),
            SendOutcome::Unsupported(Capability::Broadcast)
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"x"),
            SendOutcome::Unsupported(Capability::MasterServer)
        );
    }

    #[test]
    #[ignore = "M5.2 executor fills in-memory resolve"]
    fn in_memory_resolve_does_not_invent_ip_or_lan_facts() {
        let mut transport = InMemoryTransport::new(capabilities(), alloc::vec![peer()]);
        let facts = transport
            .resolve(b"peer-7")
            .expect("known display spelling");
        assert_eq!(facts.id, EndpointId(7));
        assert_eq!(facts.locality, Locality::Unknown);
        assert_eq!(facts.ip, None);
        assert_eq!(transport.resolve(b"missing"), Err(ResolveError::NotFound));
    }
}
