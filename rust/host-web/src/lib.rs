//! Browser host adapters. The datagram callback is the embedding
//! surface an unordered/unreliable WebRTC DataChannel plugs into;
//! signaling and portal integration live outside the engine contract.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

pub mod composition;
pub mod contract;
pub mod engine_adapter;
pub mod guests;
#[cfg(feature = "harness")]
pub mod harness;
pub mod heap;
pub mod instrument;
pub mod pack_imports;
#[cfg(feature = "harness")]
pub mod probe;
pub mod settings;
#[cfg(feature = "harness")]
pub mod transcript;
#[cfg(feature = "harness")]
pub mod transcript_table;
pub mod wire;

#[cfg(target_arch = "wasm32")]
pub mod gl_imports;
#[cfg(target_arch = "wasm32")]
mod wasm;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use runtime::transport::{
    AdapterError, Capabilities, Capability, Destination, EndpointFacts, EndpointId, Inbound,
    ResolveError, SendOutcome, Transport,
};

/// Embedder send callback. It receives the destination endpoint and the
/// exact datagram bytes, and reports the same outcome shape every
/// adapter reports. A DataChannel that is not open yet reports
/// `SendOutcome::WouldBlock`: the adapter never queues silently, and
/// engine protocol decides whether to resend or drop, exactly as it
/// does for native UDP backpressure.
pub type SendCallback = Box<dyn FnMut(Destination, &[u8]) -> SendOutcome>;

/// Browser datagram-callback adapter.
///
/// The embedder owns peer discovery and signaling. This adapter owns
/// only endpoint facts, exact-byte send callback delivery, and inbound
/// datagram queueing. It must not invent IP or LAN facts for browser
/// peers.
/// Bounded inbound queue, drop-oldest. A stalled frame must not burst
/// stale datagrams later; real UDP and the Generals web bridge drop
/// the oldest queued datagrams the same way.
pub const MAX_INBOX: usize = 256;

pub struct CallbackTransport {
    capabilities: Capabilities,
    // BTreeMap, not HashMap: the crate is no_std+alloc on
    // wasm32, and id order makes resolve-by-label deterministic
    // when two endpoints share a display string.
    endpoints: BTreeMap<EndpointId, EndpointFacts>,
    inbox: VecDeque<Inbound>,
    dropped_inbound: u64,
    send: SendCallback,
}

impl CallbackTransport {
    pub fn new(
        capabilities: Capabilities,
        endpoints: Vec<EndpointFacts>,
        send: SendCallback,
    ) -> Self {
        Self {
            capabilities,
            endpoints: endpoints
                .into_iter()
                .map(|facts| (facts.id, facts))
                .collect(),
            inbox: VecDeque::new(),
            dropped_inbound: 0,
            send,
        }
    }

    /// Registers or replaces endpoint facts supplied by the embedder.
    pub fn set_endpoint(&mut self, facts: EndpointFacts) {
        self.endpoints.insert(facts.id, facts);
    }

    /// Removes an endpoint when its peer/channel is destroyed.
    /// Queued datagrams from it are dropped; later sends answer
    /// `UnknownEndpoint` before the callback runs.
    pub fn remove_endpoint(&mut self, id: EndpointId) -> bool {
        let existed = self.endpoints.remove(&id).is_some();
        self.inbox.retain(|inbound| inbound.from.id != id);
        existed
    }

    /// Queues one datagram received by the embedder, drop-oldest at
    /// [`MAX_INBOX`].
    pub fn inject(&mut self, inbound: Inbound) {
        if self.inbox.len() >= MAX_INBOX {
            self.inbox.pop_front();
            self.dropped_inbound += 1;
        }
        self.inbox.push_back(inbound);
    }

    /// Datagrams dropped by the bounded inbox.
    pub fn dropped_inbound(&self) -> u64 {
        self.dropped_inbound
    }
}

impl Transport for CallbackTransport {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn set_endpoint(&mut self, facts: EndpointFacts) {
        self.endpoints.insert(facts.id, facts);
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.endpoints.get(&id).cloned()
    }

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        if !self.capabilities.resolve {
            return Err(ResolveError::Unsupported);
        }
        self.endpoints
            .values()
            .find(|facts| facts.display == text)
            .cloned()
            .ok_or(ResolveError::NotFound)
    }

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome {
        // Local refusals happen before the callback: the embedder never
        // sees a datagram this adapter already knows it cannot carry.
        if bytes.len() > self.capabilities.max_datagram {
            return SendOutcome::TooLarge {
                max_datagram: self.capabilities.max_datagram,
            };
        }
        match to {
            Destination::Endpoint(id) => {
                if !self.endpoints.contains_key(&id) {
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
        (self.send)(to, bytes)
    }

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        Ok(self.inbox.pop_front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::transport::Locality;
    use std::cell::RefCell;
    use std::rc::Rc;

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
            id: EndpointId(3),
            display: b"browser-peer".to_vec(),
            locality: Locality::Unknown,
            ip: None,
        }
    }

    #[test]
    fn callback_receives_exact_bytes_and_inbound_keeps_unknown_facts() {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let sent_clone = Rc::clone(&sent);
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(move |to, bytes| {
                sent_clone.borrow_mut().push((to, bytes.to_vec()));
                SendOutcome::Sent
            }),
        );
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(3)), b"exact"),
            SendOutcome::Sent
        );
        assert_eq!(
            sent.borrow().as_slice(),
            &[(Destination::Endpoint(EndpointId(3)), b"exact".to_vec())]
        );
        transport.inject(Inbound {
            from: peer(),
            bytes: b"reply".to_vec(),
        });
        let inbound = transport.recv().expect("receive").expect("one datagram");
        assert_eq!(inbound.bytes, b"reply");
        assert_eq!(inbound.from.locality, Locality::Unknown);
        assert_eq!(inbound.from.ip, None);
    }

    #[test]
    fn callback_reports_too_large_unknown_and_unsupported_explicitly() {
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(|_, _| SendOutcome::Sent),
        );
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(3)), &[0; 1401]),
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
    }

    #[test]
    fn callback_local_refusals_never_reach_the_embedder() {
        let calls = Rc::new(RefCell::new(0usize));
        let calls_clone = Rc::clone(&calls);
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(move |_, _| {
                *calls_clone.borrow_mut() += 1;
                SendOutcome::Sent
            }),
        );
        // TooLarge wins over unknown endpoint and unsupported capability,
        // matching the contract refusal ordering.
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(99)), &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        assert_eq!(
            transport.send(Destination::Broadcast { port: 27960 }, &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(99)), b"x"),
            SendOutcome::UnknownEndpoint
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"x"),
            SendOutcome::Unsupported(Capability::MasterServer)
        );
        assert_eq!(*calls.borrow(), 0);
        // Exactly max_datagram reaches the embedder whole, not truncated.
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(3)), &[0xCD; 1400]),
            SendOutcome::Sent
        );
        assert_eq!(*calls.borrow(), 1);
    }

    #[test]
    fn callback_capability_destination_and_outcome_pass_through() {
        let mut caps = capabilities();
        caps.master_server = true;
        let sent = Rc::new(RefCell::new(Vec::new()));
        let sent_clone = Rc::clone(&sent);
        let mut transport = CallbackTransport::new(
            caps,
            vec![peer()],
            Box::new(move |to, bytes| {
                sent_clone.borrow_mut().push((to, bytes.to_vec()));
                SendOutcome::WouldBlock
            }),
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"heartbeat"),
            SendOutcome::WouldBlock
        );
        assert_eq!(
            sent.borrow().as_slice(),
            &[(Destination::MasterServer, b"heartbeat".to_vec())]
        );
    }

    #[test]
    fn callback_resolve_by_label_invents_no_facts() {
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(|_, _| SendOutcome::Sent),
        );
        let facts = transport.resolve(b"browser-peer").expect("known label");
        assert_eq!(facts.id, EndpointId(3));
        assert_eq!(facts.locality, Locality::Unknown);
        assert_eq!(facts.ip, None);
        assert_eq!(transport.resolve(b"missing"), Err(ResolveError::NotFound));

        let mut caps = capabilities();
        caps.resolve = false;
        let mut transport =
            CallbackTransport::new(caps, vec![peer()], Box::new(|_, _| SendOutcome::Sent));
        assert_eq!(
            transport.resolve(b"browser-peer"),
            Err(ResolveError::Unsupported)
        );
    }

    #[test]
    fn callback_recv_shows_injection_order_and_duplicates() {
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(|_, _| SendOutcome::Sent),
        );
        for bytes in [&b"second"[..], b"first", b"second"] {
            transport.inject(Inbound {
                from: peer(),
                bytes: bytes.to_vec(),
            });
        }
        let mut received = Vec::new();
        while let Some(inbound) = transport.recv().expect("receive") {
            received.push(inbound.bytes);
        }
        assert_eq!(
            received,
            vec![b"second".to_vec(), b"first".to_vec(), b"second".to_vec()]
        );
        assert_eq!(transport.recv().expect("empty receive"), None);
    }

    #[test]
    fn callback_remove_endpoint_drops_queue_and_refuses_send() {
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(|_, _| SendOutcome::Sent),
        );
        transport.inject(Inbound {
            from: peer(),
            bytes: b"queued".to_vec(),
        });
        assert!(transport.remove_endpoint(EndpointId(3)));
        assert!(!transport.remove_endpoint(EndpointId(3)));
        assert_eq!(transport.recv().expect("empty after remove"), None);
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(3)), b"x"),
            SendOutcome::UnknownEndpoint
        );
    }

    #[test]
    fn callback_inbox_is_bounded_drop_oldest() {
        let mut transport = CallbackTransport::new(
            capabilities(),
            vec![peer()],
            Box::new(|_, _| SendOutcome::WouldBlock),
        );
        for n in 0..(MAX_INBOX + 2) {
            transport.inject(Inbound {
                from: peer(),
                bytes: vec![(n % 251) as u8],
            });
        }
        assert_eq!(transport.dropped_inbound(), 2);
        let first = transport.recv().expect("receive").expect("one datagram");
        assert_eq!(first.bytes, vec![2]);
        // Not-open channel: explicit WouldBlock, never silent queueing.
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(3)), b"x"),
            SendOutcome::WouldBlock
        );
    }
}
