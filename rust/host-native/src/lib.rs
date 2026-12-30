//! Native host adapters. The first is standalone UDP under the same
//! datagram contract the browser callback implements; engine and game
//! code do not know which adapter carries their bytes.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};

use runtime::transport::{
    AdapterError, Capabilities, Capability, Destination, EndpointFacts, EndpointId, Inbound,
    IpFacts, Locality, ResolveError, SendOutcome, Transport,
};

/// Legacy default server port (`PORT_SERVER` in `qcommon.h`), used when a
/// resolved spelling carries no port, as `NET_StringToAdr` did.
const DEFAULT_PORT: u16 = 27960;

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
    multicast_endpoint: Option<EndpointId>,
    master_server: Option<EndpointId>,
    authorize_server: Option<EndpointId>,
    next_id: u64,
}

impl UdpTransport {
    /// Binds a UDP socket. `bind` is a socket address spelling owned by
    /// this adapter, not engine protocol.
    pub fn bind(bind: &str, capabilities: Capabilities) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(bind)?;
        socket.set_nonblocking(true)?;
        if capabilities.broadcast && socket.local_addr()?.is_ipv4() {
            socket.set_broadcast(true)?;
        }
        Ok(Self {
            socket,
            capabilities,
            endpoints: HashMap::new(),
            addresses: HashMap::new(),
            multicast_endpoint: None,
            master_server: None,
            authorize_server: None,
            next_id: 1,
        })
    }

    /// The bound local socket address, for tests and operator display.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Configures and joins the multicast service destination. The
    /// address must actually be a multicast group; a unicast spelling
    /// is refused rather than claimed as multicast reachability.
    /// Configuration alone does not grant the capability when the
    /// supplied `Capabilities::multicast` flag is false.
    pub fn set_multicast_endpoint(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let facts = self.resolve(text)?;
        let addr = self.addresses[&facts.id];
        let joined = match addr.ip() {
            IpAddr::V4(ip) if ip.is_multicast() => self
                .socket
                .join_multicast_v4(&ip, &Ipv4Addr::UNSPECIFIED)
                .is_ok(),
            IpAddr::V6(ip) if ip.is_multicast() => self.socket.join_multicast_v6(&ip, 0).is_ok(),
            _ => false,
        };
        if !joined {
            return Err(ResolveError::NotFound);
        }
        self.multicast_endpoint = Some(facts.id);
        Ok(facts)
    }

    /// Configures the master-server service destination. Configuration
    /// alone does not grant the capability when the supplied
    /// `Capabilities::master_server` flag is false.
    pub fn set_master_server(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let facts = self.resolve(text)?;
        self.master_server = Some(facts.id);
        Ok(facts)
    }

    /// Configures the authorize-server service destination.
    /// Configuration alone does not grant the capability when the
    /// supplied `Capabilities::authorize_server` flag is false.
    pub fn set_authorize_server(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let facts = self.resolve(text)?;
        self.authorize_server = Some(facts.id);
        Ok(facts)
    }

    /// Effective capabilities: supplied flags narrowed to what this
    /// socket can actually exercise. Broadcast needs an IPv4 socket;
    /// multicast, master, and authorize need a configured endpoint.
    fn effective_capabilities(&self) -> Capabilities {
        let broadcast = self.capabilities.broadcast
            && self
                .socket
                .local_addr()
                .map(|addr| addr.is_ipv4())
                .unwrap_or(false);
        Capabilities {
            broadcast,
            discovery: self.capabilities.discovery && broadcast,
            multicast: self.capabilities.multicast && self.multicast_endpoint.is_some(),
            master_server: self.capabilities.master_server && self.master_server.is_some(),
            authorize_server: self.capabilities.authorize_server && self.authorize_server.is_some(),
            ..self.capabilities
        }
    }

    fn service_addr(&self, endpoint: Option<EndpointId>) -> Option<SocketAddr> {
        endpoint.and_then(|id| self.addresses.get(&id).copied())
    }

    /// Returns the stable endpoint for a socket address, minting one on
    /// first sight. Resolve and receive share this, so a peer keeps one
    /// identity however the engine first learns of it.
    fn intern(&mut self, addr: SocketAddr) -> EndpointFacts {
        if let Some((id, _)) = self.addresses.iter().find(|(_, known)| **known == addr) {
            return self.endpoints[id].clone();
        }
        let id = EndpointId(self.next_id);
        self.next_id += 1;
        let facts = EndpointFacts {
            id,
            // Legacy address-with-port spelling: `a.b.c.d:port` or
            // `[addr]:port`, which is `SocketAddr`'s display shape.
            display: addr.to_string().into_bytes(),
            locality: locality(addr.ip()),
            ip: Some(ip_facts(addr)),
        };
        self.addresses.insert(id, addr);
        self.endpoints.insert(id, facts.clone());
        facts
    }
}

/// Locality from address facts alone, matching the legacy
/// `Sys_IsLANAddress` ranges: loopback is local; RFC1918, link-local,
/// and unique-local are LAN. Interface membership is not consulted, so
/// a private-range peer reached over a tunnel still reads LAN, exactly
/// as the C classification did.
fn locality(ip: IpAddr) -> Locality {
    match ip {
        IpAddr::V4(ip) if ip.is_loopback() => Locality::Local,
        IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() => Locality::Lan,
        IpAddr::V6(ip) if ip.is_loopback() => Locality::Local,
        IpAddr::V6(ip) if ip.is_unique_local() || ip.is_unicast_link_local() => Locality::Lan,
        _ => Locality::Remote,
    }
}

fn ip_facts(addr: SocketAddr) -> IpFacts {
    match addr {
        SocketAddr::V4(addr) => IpFacts::V4 {
            address: addr.ip().octets(),
            port: addr.port(),
        },
        SocketAddr::V6(addr) => IpFacts::V6 {
            address: addr.ip().octets(),
            port: addr.port(),
            scope: addr.scope_id(),
        },
    }
}

/// Resolves a textual endpoint: socket address, bare IP, `host:port`, or
/// bare hostname. A missing port defaults to [`DEFAULT_PORT`], and
/// `localhost` is loopback, both as `NET_StringToAdr` behaved. When DNS
/// offers several addresses, one matching the bound socket's family
/// wins so the endpoint is actually reachable from this socket.
fn resolve_addr(text: &str, local: Option<SocketAddr>) -> Option<SocketAddr> {
    if text == "localhost" {
        return Some(SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)));
    }
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Some(addr);
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, DEFAULT_PORT));
    }
    let candidates: Vec<SocketAddr> = text
        .to_socket_addrs()
        .or_else(|_| format!("{text}:{DEFAULT_PORT}").to_socket_addrs())
        .ok()?
        .collect();
    if let Some(local) = local
        && let Some(addr) = candidates
            .iter()
            .find(|addr| addr.is_ipv4() == local.is_ipv4())
    {
        return Some(*addr);
    }
    candidates.into_iter().next()
}

fn adapter_error(error: &std::io::Error) -> AdapterError {
    AdapterError {
        code: error.raw_os_error().unwrap_or(0) as u32,
    }
}

impl Transport for UdpTransport {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn capabilities(&self) -> Capabilities {
        self.effective_capabilities()
    }

    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.endpoints.get(&id).cloned()
    }

    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        if !self.capabilities.resolve {
            return Err(ResolveError::Unsupported);
        }
        let text = std::str::from_utf8(text).map_err(|_| ResolveError::NotFound)?;
        let addr =
            resolve_addr(text, self.socket.local_addr().ok()).ok_or(ResolveError::NotFound)?;
        Ok(self.intern(addr))
    }

    fn send(&mut self, to: Destination, bytes: &[u8]) -> SendOutcome {
        if bytes.len() > self.capabilities.max_datagram {
            return SendOutcome::TooLarge {
                max_datagram: self.capabilities.max_datagram,
            };
        }
        let effective = self.effective_capabilities();
        let addr = match to {
            Destination::Endpoint(id) => match self.addresses.get(&id) {
                Some(addr) => *addr,
                None => return SendOutcome::UnknownEndpoint,
            },
            Destination::Broadcast { port } => {
                if !effective.broadcast {
                    return SendOutcome::Unsupported(Capability::Broadcast);
                }
                SocketAddr::from(([255, 255, 255, 255], port))
            }
            Destination::Multicast { port } => {
                if !effective.multicast {
                    return SendOutcome::Unsupported(Capability::Multicast);
                }
                match self.service_addr(self.multicast_endpoint) {
                    Some(mut addr) => {
                        addr.set_port(port);
                        addr
                    }
                    None => return SendOutcome::Unsupported(Capability::Multicast),
                }
            }
            Destination::MasterServer => {
                if !effective.master_server {
                    return SendOutcome::Unsupported(Capability::MasterServer);
                }
                match self.service_addr(self.master_server) {
                    Some(addr) => addr,
                    None => return SendOutcome::Unsupported(Capability::MasterServer),
                }
            }
            Destination::AuthorizeServer => {
                if !effective.authorize_server {
                    return SendOutcome::Unsupported(Capability::AuthorizeServer);
                }
                match self.service_addr(self.authorize_server) {
                    Some(addr) => addr,
                    None => return SendOutcome::Unsupported(Capability::AuthorizeServer),
                }
            }
        };
        match self.socket.send_to(bytes, addr) {
            Ok(sent) if sent == bytes.len() => SendOutcome::Sent,
            Ok(_) => SendOutcome::Error(AdapterError { code: 0 }),
            Err(error) if error.kind() == ErrorKind::WouldBlock => SendOutcome::WouldBlock,
            Err(error) => SendOutcome::Error(adapter_error(&error)),
        }
    }

    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        // Largest possible UDP payload, so an oversize peer datagram is
        // delivered whole for the engine channel to judge, never
        // truncated by the adapter. `max_datagram` is a send fact.
        let mut buffer = vec![0u8; 65536];
        match self.socket.recv_from(&mut buffer) {
            Ok((size, addr)) => {
                buffer.truncate(size);
                let from = self.intern(addr);
                Ok(Some(Inbound {
                    from,
                    bytes: buffer,
                }))
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(adapter_error(&error)),
        }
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

    fn all_capabilities() -> Capabilities {
        Capabilities {
            broadcast: true,
            multicast: true,
            discovery: true,
            master_server: true,
            authorize_server: true,
            ..capabilities()
        }
    }

    /// Some sandboxes permit UDP bind but refuse `sendto` with EPERM.
    /// Loopback legs probe first and skip loudly there; where sending
    /// is permitted every assertion runs. The adapter itself never
    /// fakes a send the OS refused.
    fn udp_send_permitted() -> bool {
        let Ok(from) = UdpSocket::bind("127.0.0.1:0") else {
            return false;
        };
        let Ok(to) = UdpSocket::bind("127.0.0.1:0") else {
            return false;
        };
        match to.local_addr() {
            Ok(addr) => match from.send_to(b"probe", addr) {
                Ok(_) => true,
                Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                    eprintln!("skipping UDP loopback leg: sendto refused with EPERM");
                    false
                }
                Err(_) => true,
            },
            Err(_) => false,
        }
    }

    /// Loopback delivery is fast but not synchronous; poll briefly.
    fn recv_wait(transport: &mut UdpTransport) -> Inbound {
        for _ in 0..200 {
            if let Some(inbound) = transport.recv().expect("receive") {
                return inbound;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no datagram arrived");
    }

    #[test]
    fn udp_loopback_moves_datagrams_and_reports_ip_facts() {
        if !udp_send_permitted() {
            return;
        }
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
        let inbound = recv_wait(&mut right);
        assert_eq!(inbound.bytes, b"ping");
        assert!(inbound.from.ip.is_some());
    }

    #[test]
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

    #[test]
    fn udp_refusal_ordering_and_unconfigured_services() {
        let mut transport = UdpTransport::bind("127.0.0.1:0", all_capabilities()).expect("bind");
        // TooLarge wins over unknown endpoint and unsupported destination.
        assert_eq!(
            transport.send(Destination::Endpoint(EndpointId(99)), &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        assert_eq!(
            transport.send(Destination::Broadcast { port: 27960 }, &[0; 1401]),
            SendOutcome::TooLarge { max_datagram: 1400 }
        );
        // Supplied flags alone do not create a service address:
        // unconfigured multicast/master/authorize are unsupported and
        // the effective capabilities say so.
        let effective = transport.capabilities();
        assert!(effective.broadcast);
        assert!(effective.discovery);
        assert!(!effective.multicast);
        assert!(!effective.master_server);
        assert!(!effective.authorize_server);
        assert_eq!(
            transport.send(Destination::Multicast { port: 27960 }, b"x"),
            SendOutcome::Unsupported(Capability::Multicast)
        );
        assert_eq!(
            transport.send(Destination::MasterServer, b"x"),
            SendOutcome::Unsupported(Capability::MasterServer)
        );
        assert_eq!(
            transport.send(Destination::AuthorizeServer, b"x"),
            SendOutcome::Unsupported(Capability::AuthorizeServer)
        );
    }

    #[test]
    fn udp_capabilities_are_honest_before_and_after_service_configuration() {
        let mut transport = UdpTransport::bind("127.0.0.1:0", all_capabilities()).expect("bind");
        let before = transport.capabilities();
        assert!(before.broadcast && before.discovery);
        assert!(!before.multicast && !before.master_server && !before.authorize_server);

        transport
            .set_multicast_endpoint(b"239.255.0.1:27961")
            .expect("configure multicast");
        transport
            .set_master_server(b"127.0.0.1:27962")
            .expect("configure master");
        transport
            .set_authorize_server(b"127.0.0.1:27963")
            .expect("configure authorize");
        let after = transport.capabilities();
        assert!(after.multicast && after.master_server && after.authorize_server);

        // Configuration does not grant a capability the supplied flags
        // withheld.
        let mut withheld = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind");
        withheld
            .set_master_server(b"127.0.0.1:27962")
            .expect("configure withheld master");
        assert!(!withheld.capabilities().master_server);
        assert_eq!(
            withheld.send(Destination::MasterServer, b"x"),
            SendOutcome::Unsupported(Capability::MasterServer)
        );

        // Broadcast is an IPv4 capability; an IPv6 socket must not
        // claim it or discovery.
        if let Ok(v6) = UdpTransport::bind("[::1]:0", all_capabilities()) {
            assert!(!v6.capabilities().broadcast);
            assert!(!v6.capabilities().discovery);
        }
    }

    #[test]
    fn udp_configured_service_destinations_send_to_configured_endpoint() {
        if !udp_send_permitted() {
            return;
        }
        let mut sender =
            UdpTransport::bind("127.0.0.1:0", all_capabilities()).expect("bind sender");
        let mut receiver =
            UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind receiver");
        let receiver_addr = receiver.local_addr().expect("receiver addr").to_string();
        // Multicast must be a group address; unicast is refused.
        assert!(
            sender
                .set_multicast_endpoint(receiver_addr.as_bytes())
                .is_err()
        );
        sender
            .set_master_server(receiver_addr.as_bytes())
            .expect("configure master");
        sender
            .set_authorize_server(receiver_addr.as_bytes())
            .expect("configure authorize");
        for (destination, payload) in [
            (Destination::MasterServer, &b"master"[..]),
            (Destination::AuthorizeServer, &b"authorize"[..]),
        ] {
            assert_eq!(sender.send(destination, payload), SendOutcome::Sent);
            assert_eq!(recv_wait(&mut receiver).bytes, payload);
        }
    }

    #[test]
    fn udp_broadcast_send_is_sent_where_permitted() {
        if !udp_send_permitted() {
            return;
        }
        let mut transport = UdpTransport::bind("127.0.0.1:0", all_capabilities()).expect("bind");
        assert_eq!(
            transport.send(Destination::Broadcast { port: 27960 }, b"anyone"),
            SendOutcome::Sent
        );
    }

    #[test]
    fn udp_endpoint_identity_is_stable_across_resolve_and_receive() {
        if !udp_send_permitted() {
            return;
        }
        let mut left = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind left");
        let mut right = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind right");
        let right_addr = right.local_addr().expect("right addr").to_string();
        let first = left.resolve(right_addr.as_bytes()).expect("resolve once");
        let second = left.resolve(right_addr.as_bytes()).expect("resolve twice");
        assert_eq!(first.id, second.id);
        assert_eq!(left.endpoint_facts(first.id), Some(first.clone()));

        assert_eq!(
            left.send(Destination::Endpoint(first.id), b"one"),
            SendOutcome::Sent
        );
        let inbound = recv_wait(&mut right);
        // The receiver mints the sender endpoint; resolving that same
        // address afterwards returns the same identity, and a second
        // datagram from the same peer keeps it.
        let left_addr = left.local_addr().expect("left addr").to_string();
        let resolved = right.resolve(left_addr.as_bytes()).expect("resolve sender");
        assert_eq!(inbound.from.id, resolved.id);
        assert_eq!(
            left.send(Destination::Endpoint(first.id), b"one"),
            SendOutcome::Sent
        );
        let duplicate = recv_wait(&mut right);
        assert_eq!(duplicate.from.id, inbound.from.id);
        assert_eq!(duplicate.bytes, b"one");
    }

    #[test]
    fn udp_resolve_defaults_locality_and_display() {
        let mut transport = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind");
        let bare = transport.resolve(b"127.0.0.1").expect("bare ip");
        assert_eq!(bare.display, b"127.0.0.1:27960");
        assert_eq!(bare.locality, Locality::Local);
        assert_eq!(
            bare.ip,
            Some(IpFacts::V4 {
                address: [127, 0, 0, 1],
                port: 27960,
            })
        );
        let localhost = transport.resolve(b"localhost").expect("localhost");
        assert_eq!(localhost.id, bare.id);
        let v6 = transport.resolve(b"[::1]:27961").expect("v6 literal");
        assert_eq!(v6.display, b"[::1]:27961");
        assert_eq!(v6.locality, Locality::Local);
        assert!(matches!(v6.ip, Some(IpFacts::V6 { port: 27961, .. })));
        let lan = transport
            .resolve(b"192.168.1.20:27960")
            .expect("lan literal");
        assert_eq!(lan.locality, Locality::Lan);
        let ula = transport.resolve(b"[fd00::1]:27960").expect("ula literal");
        assert_eq!(ula.locality, Locality::Lan);
        let remote = transport
            .resolve(b"203.0.113.7:27960")
            .expect("remote literal");
        assert_eq!(remote.locality, Locality::Remote);
        assert_eq!(
            transport.resolve(&[0xFF, 0xFE]),
            Err(ResolveError::NotFound)
        );

        let mut caps = capabilities();
        caps.resolve = false;
        let mut transport = UdpTransport::bind("127.0.0.1:0", caps).expect("bind no-resolve");
        assert_eq!(
            transport.resolve(b"127.0.0.1:27960"),
            Err(ResolveError::Unsupported)
        );
    }

    #[test]
    fn udp_recv_empty_is_none_and_oversize_inbound_is_whole() {
        let mut transport = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind");
        assert_eq!(transport.recv().expect("empty receive"), None);
        if !udp_send_permitted() {
            return;
        }
        // A peer datagram larger than our send max arrives whole for the
        // engine channel to judge; the adapter never truncates.
        let raw = UdpSocket::bind("127.0.0.1:0").expect("bind raw");
        raw.send_to(&[0x5A; 2000], transport.local_addr().expect("addr"))
            .expect("raw send");
        let inbound = recv_wait(&mut transport);
        assert_eq!(inbound.bytes, vec![0x5A; 2000]);
        assert!(inbound.from.ip.is_some());
    }

    #[test]
    fn udp_max_datagram_is_sent_whole() {
        if !udp_send_permitted() {
            return;
        }
        let mut left = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind left");
        let mut right = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind right");
        let right_addr = right.local_addr().expect("right addr").to_string();
        let peer = left.resolve(right_addr.as_bytes()).expect("resolve right");
        assert_eq!(
            left.send(Destination::Endpoint(peer.id), &[0xA5; 1400]),
            SendOutcome::Sent
        );
        assert_eq!(recv_wait(&mut right).bytes, vec![0xA5; 1400]);
    }
    #[test]
    fn udp_client_host_challenge_connect_disconnect_scenario() {
        if !udp_send_permitted() {
            return;
        }
        use runtime::client_game::{CgameCall, CgameGuest, CgameTrapSink, QvmClient, QvmUi};
        use runtime::engine::Composition;
        use runtime::engine::client::ClientHost;
        use runtime::engine::client::services::{FrameArgs, InputService, RetainedServices};
        use runtime::{ClientCore, ClientSettings, PakFacts, SessionState, Step};
        struct Fake;
        impl CgameGuest for Fake {
            fn call(
                &mut self,
                _sink: &mut dyn CgameTrapSink,
                _call: CgameCall,
            ) -> Result<i32, runtime::Fault> {
                Ok(0)
            }
        }
        impl RetainedServices for Fake {
            fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
                self
            }
            fn as_any(&self) -> &dyn core::any::Any {
                self
            }
            fn render_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn audio_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn ui_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn console_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn cinematic_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn voice_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
            fn avi_frame(&mut self, _a: FrameArgs) -> Step {
                Step::Done
            }
        }
        impl InputService for Fake {
            fn poll(&mut self, _c: &mut ClientCore) -> Step {
                Step::Done
            }
        }
        let server = UdpSocket::bind("127.0.0.1:0").expect("bind server");
        server.set_nonblocking(true).expect("nonblocking");
        let server_addr = server.local_addr().expect("server addr");
        let transport = UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind client");
        let settings = ClientSettings {
            client_challenge: 42,
            qport: 27961,
            motd_enabled: false,
            userinfo: br"\name\Tester\rate\25000\snaps\20\model\sarge/default".to_vec(),
            ..ClientSettings::default()
        };
        fn no_server() -> Box<dyn runtime::engine::contracts::ServerGame> {
            unreachable!("client scenario never builds the server game")
        }
        let mut host = ClientHost::new(
            Composition {
                server: no_server,
                client: None,
            },
            ClientCore::new(settings),
            Box::new(transport),
            Box::new(Fake),
            Box::new(Fake),
        );
        host.build_game_with(Box::new(QvmClient::with_guests(
            Box::new(QvmUi::empty()),
            Box::new(Fake),
            None,
        )))
        .unwrap();
        let mut facts = host
            .state
            .transport
            .resolve(server_addr.to_string().as_bytes())
            .expect("resolve server");
        facts.locality = Locality::Remote;
        host.client_init();
        host.connect_to(facts, 10_000);
        assert_eq!(host.state.core.state, SessionState::Connecting);
        // Server receives getchallenge over real UDP.
        let mut buffer = [0u8; 2048];
        let mut received = Vec::new();
        for _ in 0..200 {
            match server.recv_from(&mut buffer) {
                Ok((size, from)) => {
                    received = buffer[..size].to_vec();
                    server
                        .send_to(b"\xff\xff\xff\xffchallengeResponse 777 42 71", from)
                        .expect("challenge response");
                    break;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("server recv: {error}"),
            }
        }
        assert!(received.ends_with(b"getchallenge 42 Quake3Arena"));
        // UDP loopback delivery is fast but not synchronous; poll
        // bounded instead of assuming one poll sees the response.
        for _ in 0..200 {
            host.poll_transport(10_100, &PakFacts::default());
            if host.state.core.state == SessionState::Challenging {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(host.state.core.state, SessionState::Challenging);
        // Server receives squeezed connect, replies connectResponse.
        // Frame like the real client: CL_CheckForResend retransmits
        // connect every 3000ms of frame time, so a lost datagram is
        // recovered by later frames rather than failing the leg.
        let mut connect_packet = Vec::new();
        for attempt in 0..200 {
            host.frame(100, 10_101 + attempt * 100, &PakFacts::default())
                .unwrap();
            match server.recv_from(&mut buffer) {
                Ok((size, from)) => {
                    connect_packet = buffer[..size].to_vec();
                    server
                        .send_to(b"\xff\xff\xff\xffconnectResponse 777", from)
                        .expect("connect response");
                    break;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("server recv connect: {error}"),
            }
        }
        assert!(
            connect_packet.starts_with(&[0xff, 0xff, 0xff, 0xff])
                && connect_packet[4..].starts_with(b"connect "),
            "state {:?}, connect packet {connect_packet:?}",
            host.state.core.state
        );
        host.poll_transport(10_200, &PakFacts::default());
        assert_eq!(host.state.core.state, SessionState::Connected);
        host.disconnect(b"quit");
        let mut sequences = Vec::new();
        for _ in 0..200 {
            match server.recv_from(&mut buffer) {
                Ok((size, _)) => {
                    sequences.push(i32::from_le_bytes([
                        buffer[0], buffer[1], buffer[2], buffer[3],
                    ]));
                    let _ = size;
                    if sequences.len() == 3 {
                        break;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("server recv disconnect: {error}"),
            }
        }
        assert_eq!(sequences, vec![1, 2, 3]);
    }
}
