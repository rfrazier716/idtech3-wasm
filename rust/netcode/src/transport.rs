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

/// Where one datagram goes. Broadcast carries the engine-chosen port;
/// the broadcast address remains adapter-owned. Multicast, master, and
/// authorize destinations are adapter-configured services, not
/// engine-parsed addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Endpoint(EndpointId),
    Broadcast { port: u16 },
    Multicast { port: u16 },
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
///
/// Send refusal ordering is part of the contract so every adapter answers
/// the same way: [`SendOutcome::TooLarge`] first (size is an adapter fact
/// that needs no endpoint lookup), then
/// [`SendOutcome::UnknownEndpoint`] or [`SendOutcome::Unsupported`] for
/// the destination, then the adapter's own outcome.
pub trait Transport {
    fn capabilities(&self) -> Capabilities;

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts>;

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError>;

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome;

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError>;

    /// Registers or replaces endpoint facts supplied by the
    /// embedder. Adapters with fixed endpoint tables ignore
    /// it; the callback adapter records them so sends to a
    /// browser-resolved endpoint route.
    fn set_endpoint(&mut self, _facts: EndpointFacts) {}

    /// Downcast for the composition root that lent this
    /// adapter (test drivers read the in-memory outbox).
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any;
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
        self.outbox.pop_front()
    }

    /// Queues one inbound datagram for [`Transport::recv`].
    pub fn inject(&mut self, inbound: Inbound) {
        self.inbox.push_back(inbound);
    }
}

impl Transport for InMemoryTransport {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.endpoints.iter().find(|facts| facts.id == id).cloned()
    }

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        if !self.capabilities.resolve {
            return Err(ResolveError::Unsupported);
        }
        self.endpoints
            .iter()
            .find(|facts| facts.display == text)
            .cloned()
            .ok_or(ResolveError::NotFound)
    }

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome {
        if bytes.len() > self.capabilities.max_datagram {
            return SendOutcome::TooLarge {
                max_datagram: self.capabilities.max_datagram,
            };
        }
        match to {
            Destination::Endpoint(id) => {
                if self.endpoint_facts(id).is_none() {
                    return SendOutcome::UnknownEndpoint;
                }
            }
            Destination::Broadcast { .. } if !self.capabilities.broadcast => {
                return SendOutcome::Unsupported(Capability::Broadcast);
            }
            Destination::Multicast { .. } if !self.capabilities.multicast => {
                return SendOutcome::Unsupported(Capability::Multicast);
            }
            Destination::MasterServer if !self.capabilities.master_server => {
                return SendOutcome::Unsupported(Capability::MasterServer);
            }
            Destination::AuthorizeServer if !self.capabilities.authorize_server => {
                return SendOutcome::Unsupported(Capability::AuthorizeServer);
            }
            _ => {}
        }
        // Capability destinations queue for the driver exactly like
        // endpoint sends; the driver decides what reachability means.
        self.outbox.push_back((to, bytes.to_vec()));
        SendOutcome::Sent
    }

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        Ok(self.inbox.pop_front())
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
        // The driver, not the adapter, chooses delivery order and loss:
        // outbox is oldest-first, delivery here is reordered and
        // duplicated, and recv must show exactly that.
        let first = transport.take_sent().expect("one sent datagram");
        let second = transport.take_sent().expect("another sent datagram");
        assert_eq!(first.1, b"first");
        assert_eq!(second.1, b"second");
        transport.inject(Inbound {
            from: peer(),
            bytes: second.1.clone(),
        });
        transport.inject(Inbound {
            from: peer(),
            bytes: first.1,
        });
        transport.inject(Inbound {
            from: peer(),
            bytes: second.1,
        });
        let mut received = Vec::new();
        while let Some(inbound) = transport.recv().expect("receive") {
            received.push(inbound.bytes);
        }
        assert_eq!(
            received,
            alloc::vec![b"second".to_vec(), b"first".to_vec(), b"second".to_vec()]
        );
    }

    #[test]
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
            transport.send(Destination::Broadcast { port: 27960 }, b"x"),
            SendOutcome::Unsupported(Capability::Broadcast)
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"x"),
            SendOutcome::Unsupported(Capability::MasterServer)
        );
    }

    #[test]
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

    #[test]
    fn in_memory_refusal_ordering_is_too_large_then_destination() {
        let mut transport = InMemoryTransport::new(capabilities(), alloc::vec![peer()]);
        // Oversize wins over unknown endpoint and unsupported capability.
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(99)), &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        assert_eq!(
            transport.send(Destination::Broadcast { port: 27960 }, &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        // Refused sends queue nothing: no truncation, no partial delivery.
        assert_eq!(transport.take_sent(), None);
        // Exactly max_datagram is carried whole.
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(7)), &[0xAB; 1400]),
            SendOutcome::Sent
        );
        let sent = transport.take_sent().expect("max-size datagram queued");
        assert_eq!(sent.1, alloc::vec![0xAB; 1400]);
    }

    #[test]
    fn in_memory_capability_destinations_queue_for_the_driver() {
        let mut caps = capabilities();
        caps.broadcast = true;
        caps.master_server = true;
        let mut transport = InMemoryTransport::new(caps, alloc::vec![peer()]);
        assert_eq!(
            transport.send(Destination::Broadcast { port: 27960 }, b"anyone"),
            SendOutcome::Sent
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"heartbeat"),
            SendOutcome::Sent
        );
        assert_eq!(
            transport.send(Destination::Multicast { port: 27960 }, b"x"),
            SendOutcome::Unsupported(Capability::Multicast)
        );
        assert_eq!(
            transport.send(Destination::AuthorizeServer, b"x"),
            SendOutcome::Unsupported(Capability::AuthorizeServer)
        );
        assert_eq!(
            transport.take_sent(),
            Some((Destination::Broadcast { port: 27960 }, b"anyone".to_vec()))
        );
        assert_eq!(
            transport.take_sent(),
            Some((Destination::MasterServer, b"heartbeat".to_vec()))
        );
        assert_eq!(transport.take_sent(), None);
    }

    #[test]
    fn in_memory_resolve_unsupported_without_capability() {
        let mut caps = capabilities();
        caps.resolve = false;
        let mut transport = InMemoryTransport::new(caps, alloc::vec![peer()]);
        assert_eq!(transport.resolve(b"peer-7"), Err(ResolveError::Unsupported));
        assert_eq!(
            transport.resolve(b"missing"),
            Err(ResolveError::Unsupported)
        );
    }
}
