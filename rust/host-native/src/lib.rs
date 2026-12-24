//! Native host adapters. The first is standalone UDP under the same
//! datagram contract the browser callback implements; engine and game
//! code do not know which adapter carries their bytes.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};

use runtime::transport::{
    AdapterError, Capabilities, Destination, EndpointFacts, EndpointId, Inbound, ResolveError,
    SendOutcome, Transport,
};

/// Native UDP adapter.
///
/// Endpoint identity is adapter-owned. Socket addresses stay inside this
/// crate; the engine sees [`EndpointFacts`], including IP facts for
/// legacy ban and status behavior.
#[derive(Debug)]
pub struct UdpTransport {
    socket: UdpSocket,
    capabilities: Capabilities,
    endpoints: HashMap<EndpointId, EndpointFacts>,
    addresses: HashMap<EndpointId, SocketAddr>,
    next_id: u64,
}

impl UdpTransport {
    /// Binds a UDP socket. `bind` is a socket address spelling owned by
    /// this adapter, not engine protocol.
    pub fn bind(bind: &str, capabilities: Capabilities) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(bind)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            capabilities,
            endpoints: HashMap::new(),
            addresses: HashMap::new(),
            next_id: 1,
        })
    }

    /// The bound local socket address, for tests and operator display.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

impl Transport for UdpTransport {
    fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.endpoints.get(&id).cloned()
    }

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let _ = (&self.addresses, self.next_id, text);
        todo!("M5.2 executor: native UDP resolve and endpoint facts")
    }

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome {
        let _ = (to, bytes);
        todo!("M5.2 executor: native UDP send outcomes")
    }

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        todo!("M5.2 executor: native UDP receive")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::transport::Locality;

    fn capabilities() -> Capabilities {
        Capabilities {
            max_datagram: 1400,
            broadcast: true,
            multicast: false,
            discovery: true,
            master_server: false,
            authorize_server: false,
            resolve: true,
        }
    }

    #[test]
    #[ignore = "M5.2 executor fills native UDP send/receive"]
    fn udp_loopback_moves_datagrams_and_reports_ip_facts() {
        let mut left = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind left");
        let mut right = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind right");
        let right_addr = right.local_addr().expect("right addr").to_string();
        let peer = left.resolve(right_addr.as_bytes()).expect("resolve right");
        assert_eq!(peer.locality, Locality::Local);
        assert!(peer.ip.is_some());
        assert_eq!(
            left.send(Destination::Endpoint(peer.id), b"ping"),
            SendOutcome::Sent
        );
        let inbound = right.recv().expect("receive").expect("one datagram");
        assert_eq!(inbound.bytes, b"ping");
        assert!(inbound.from.ip.is_some());
    }

    #[test]
    #[ignore = "M5.2 executor fills native UDP send outcomes"]
    fn udp_reports_too_large_unknown_and_unsupported_explicitly() {
        let mut transport = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind");
        let peer = transport.resolve(b"127.0.0.1:27960").expect("resolve peer");
        assert_eq!(
            transport.send(Destination::Endpoint(peer.id), &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(99)), b"x"),
            SendOutcome::UnknownEndpoint
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"x"),
            SendOutcome::Unsupported(runtime::transport::Capability::MasterServer)
        );
    }
}
