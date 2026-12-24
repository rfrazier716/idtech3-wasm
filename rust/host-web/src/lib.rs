//! Browser host adapters. The datagram callback is the embedding
//! surface an unordered/unreliable WebRTC DataChannel plugs into;
//! signaling and portal integration live outside the engine contract.

use std::collections::{HashMap, VecDeque};

use runtime::transport::{
    AdapterError, Capabilities, Destination, EndpointFacts, EndpointId, Inbound, ResolveError,
    SendOutcome, Transport,
};

/// Embedder send callback. It receives the destination endpoint and the
/// exact datagram bytes, and reports the same outcome shape every
/// adapter reports.
pub type SendCallback = Box<dyn FnMut(Destination, &[u8]) -> SendOutcome>;

/// Browser datagram-callback adapter.
///
/// The embedder owns peer discovery and signaling. This adapter owns
/// only endpoint facts, exact-byte send callback delivery, and inbound
/// datagram queueing. It must not invent IP or LAN facts for browser
/// peers.
pub struct CallbackTransport {
    capabilities: Capabilities,
    endpoints: HashMap<EndpointId, EndpointFacts>,
    inbox: VecDeque<Inbound>,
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
            send,
        }
    }

    /// Registers or replaces endpoint facts supplied by the embedder.
    pub fn set_endpoint(&mut self, facts: EndpointFacts) {
        self.endpoints.insert(facts.id, facts);
    }

    /// Queues one datagram received by the embedder.
    pub fn inject(&mut self, inbound: Inbound) {
        let _ = inbound;
        todo!("M5.2 executor: browser callback inbound queue")
    }
}

impl Transport for CallbackTransport {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.endpoints.get(&id).cloned()
    }

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let _ = text;
        todo!("M5.2 executor: browser callback resolve by endpoint label")
    }

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome {
        let _ = (&self.inbox, &self.send, to, bytes);
        todo!("M5.2 executor: browser callback send outcomes")
    }

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        todo!("M5.2 executor: browser callback receive")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::transport::{Capability, Locality};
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
    #[ignore = "M5.2 executor fills browser callback send/receive"]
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
    #[ignore = "M5.2 executor fills browser callback send outcomes"]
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
            transport.send(Destination::Broadcast, b"x"),
            SendOutcome::Unsupported(Capability::Broadcast)
        );
    }
}
