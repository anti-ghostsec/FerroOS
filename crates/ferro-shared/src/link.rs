//! The link between two paired PCs: TLS 1.3, both PCs proving the key
//! they were paired with (no certificates, no authorities: the two keys are
//! pinned), keys agreed with X25519 and ML-KEM-768 together.
//!
//! Before any TLS, the PC connecting sends a hello only a paired PC could
//! make (a random value and its MAC under the secret the two share from
//! pairing). Anything else is hung up on without a word, so a stranger on
//! the network can't even learn that a Shared Drive is there, or its key.

use crate::store::Peer;
use ring::hmac;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ActiveKeyExchange, CompletedKeyExchange, CryptoProvider, SharedSecret, SupportedKxGroup};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName, NamedGroup, PeerMisbehaved, ServerConfig, ServerConnection,
    SignatureScheme, StreamOwned,
};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

/// Shared Drive's port (TCP for the link, UDP for finding paired PCs).
pub const PORT: u16 = 47310;
/// Pairing's port, open only while a code is shown.
pub const PAIR_PORT: u16 = 47311;

const HELLO_LABEL: &[u8] = b"ferro-shared hello v1";
const HELLO_LEN: usize = 64;

pub type ClientStream = StreamOwned<ClientConnection, TcpStream>;
pub type ServerStream = StreamOwned<ServerConnection, TcpStream>;

fn rand(buf: &mut [u8]) {
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(buf).expect("the system's random numbers");
}

/// Equal, compared in the same time whatever the bytes.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand(&mut b);
    b
}

/// An Ed25519 public key as a SubjectPublicKeyInfo: what TLS sends in
/// place of a certificate (RFC 7250).
pub fn spki(key: &[u8; 32]) -> Vec<u8> {
    let mut v = vec![0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];
    v.extend_from_slice(key);
    v
}

fn certified(pkcs8: &[u8]) -> io::Result<Arc<CertifiedKey>> {
    let key = rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8.to_vec())).map_err(io::Error::other)?;
    let public = crate::store::public_key(pkcs8);
    Ok(Arc::new(CertifiedKey::new(vec![CertificateDer::from(spki(&public))], key)))
}

/// ring's, with X25519MLKEM768 the only way keys are agreed: both ends are
/// ours, so there's no older PC to fall back for.
// rustls warns that ring's own set has no post-quantum key exchange: ours is
// put in just below.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    let mut p = rustls::crypto::ring::default_provider();
    p.kx_groups = vec![&X25519_MLKEM768];
    Arc::new(p)
}

/// Checks the other end's key is the one paired.
#[derive(Debug)]
struct Pinned {
    spki: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl Pinned {
    fn check(&self, cert: &CertificateDer<'_>) -> Result<(), rustls::Error> {
        if same(cert.as_ref(), &self.spki) {
            Ok(())
        } else {
            Err(rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer))
        }
    }

    fn signature(&self, msg: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.check(cert)?;
        rustls::crypto::verify_tls13_signature_with_raw_key(
            msg,
            &SubjectPublicKeyInfoDer::from(cert.as_ref()),
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.check(end_entity).map(|_| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(rustls::PeerIncompatible::Tls12NotOffered))
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(msg, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Pinned {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        self.check(end_entity).map(|_| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(rustls::PeerIncompatible::Tls12NotOffered))
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(msg, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        true
    }
    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

fn hello_tag(secret: &[u8; 32], nonce: &[u8]) -> hmac::Tag {
    let k = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let mut ctx = hmac::Context::with_key(&k);
    ctx.update(HELLO_LABEL);
    ctx.update(nonce);
    ctx.sign()
}

fn tune(tcp: &TcpStream) -> io::Result<()> {
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(20)))
}

/// Connects to a paired PC.
pub fn connect(addr: SocketAddr, me: &[u8], peer: &Peer, timeout: Duration) -> io::Result<ClientStream> {
    let mut tcp = TcpStream::connect_timeout(&addr, timeout)?;
    tune(&tcp)?;
    let nonce: [u8; 32] = random();
    let mut hello = nonce.to_vec();
    hello.extend_from_slice(hello_tag(&peer.secret, &nonce).as_ref());
    tcp.write_all(&hello)?;
    let provider = provider();
    let pinned = Arc::new(Pinned { spki: spki(&peer.key), provider: provider.clone() });
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(pinned)
        .with_client_cert_resolver(Arc::new(rustls::client::AlwaysResolvesClientRawPublicKeys::new(certified(me)?)));
    let conn = ClientConnection::new(Arc::new(config), ServerName::try_from("ferro-shared").unwrap()).map_err(io::Error::other)?;
    let mut s = StreamOwned::new(conn, tcp);
    // The handshake now, so a wrong key fails here and not at the first request.
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock)?;
    }
    Ok(s)
}

/// Takes a connection's hello: which paired PC it is, or `None` (then
/// it's hung up on, unanswered).
pub fn accept(mut tcp: TcpStream, me: &[u8], peers: &[Peer]) -> io::Result<Option<(usize, ServerStream)>> {
    tune(&tcp)?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut hello = [0u8; HELLO_LEN];
    if tcp.read_exact(&mut hello).is_err() {
        return Ok(None);
    }
    let (nonce, tag) = hello.split_at(32);
    let Some(i) = peers.iter().position(|p| {
        let k = hmac::Key::new(hmac::HMAC_SHA256, &p.secret);
        let mut msg = HELLO_LABEL.to_vec();
        msg.extend_from_slice(nonce);
        hmac::verify(&k, &msg, tag).is_ok()
    }) else {
        return Ok(None);
    };
    tune(&tcp)?;
    let provider = provider();
    let pinned = Arc::new(Pinned { spki: spki(&peers[i].key), provider: provider.clone() });
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(io::Error::other)?
        .with_client_cert_verifier(pinned)
        .with_cert_resolver(Arc::new(rustls::server::AlwaysResolvesServerRawPublicKeys::new(certified(me)?)));
    let conn = ServerConnection::new(Arc::new(config)).map_err(io::Error::other)?;
    let mut s = StreamOwned::new(conn, tcp);
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock)?;
    }
    Ok(Some((i, s)))
}

// ---- X25519MLKEM768 (draft-ietf-tls-ecdhe-mlkem) ------------------------------------
// The client's half is ferro-net's (tls.rs); the server's half is here too,
// since both ends of the link are ours.

use ml_kem::{Decapsulate, KeyExport, MlKem768};

const MLKEM_EK: usize = 1184;
const MLKEM_CT: usize = 1088;
const X25519_LEN: usize = 32;

#[derive(Debug)]
struct X25519MlKem768;
static X25519_MLKEM768: X25519MlKem768 = X25519MlKem768;

impl SupportedKxGroup for X25519MlKem768 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, rustls::Error> {
        let x25519 = rustls::crypto::ring::kx_group::X25519.start()?;
        let seed: [u8; 64] = random();
        let dk = ml_kem::DecapsulationKey::<MlKem768>::from_seed(seed.into());
        let mut share = dk.encapsulation_key().to_bytes().to_vec();
        share.extend_from_slice(x25519.pub_key());
        if share.len() != MLKEM_EK + X25519_LEN {
            return Err(rustls::Error::General("X25519MLKEM768: a key share of the wrong size".into()));
        }
        Ok(Box::new(Hybrid { x25519, dk, share }))
    }

    /// The server's half: encapsulate to the client's ML-KEM key, and
    /// X25519 with its X25519 key. The share sent back is ML-KEM's
    /// ciphertext then X25519's key; the secret, ML-KEM's then X25519's.
    fn start_and_complete(&self, client: &[u8]) -> Result<CompletedKeyExchange, rustls::Error> {
        if client.len() != MLKEM_EK + X25519_LEN {
            return Err(PeerMisbehaved::InvalidKeyShare.into());
        }
        let (ek, theirs) = client.split_at(MLKEM_EK);
        let ek: [u8; MLKEM_EK] = ek.try_into().unwrap();
        let ek = ml_kem::EncapsulationKey::<MlKem768>::new(&ek.into()).map_err(|_| rustls::Error::from(PeerMisbehaved::InvalidKeyShare))?;
        let m: [u8; 32] = random();
        let (ct, k) = ek.encapsulate_deterministic(&m.into());
        let x = rustls::crypto::ring::kx_group::X25519.start()?;
        let mut pub_key = ct.to_vec();
        pub_key.extend_from_slice(x.pub_key());
        let mut secret = k.to_vec();
        secret.extend_from_slice(x.complete(theirs)?.secret_bytes());
        Ok(CompletedKeyExchange { group: NamedGroup::X25519MLKEM768, pub_key, secret: SharedSecret::from(secret) })
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }

    fn usable_for_version(&self, version: rustls::ProtocolVersion) -> bool {
        version == rustls::ProtocolVersion::TLSv1_3
    }
}

struct Hybrid {
    x25519: Box<dyn ActiveKeyExchange>,
    dk: ml_kem::DecapsulationKey<MlKem768>,
    share: Vec<u8>,
}

impl ActiveKeyExchange for Hybrid {
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, rustls::Error> {
        if peer.len() != MLKEM_CT + X25519_LEN {
            return Err(PeerMisbehaved::InvalidKeyShare.into());
        }
        let (ct, theirs) = peer.split_at(MLKEM_CT);
        let ct = ml_kem::Ciphertext::<MlKem768>::try_from(ct).map_err(|_| rustls::Error::from(PeerMisbehaved::InvalidKeyShare))?;
        let mut secret = self.dk.decapsulate(&ct).to_vec();
        secret.extend_from_slice(self.x25519.complete(theirs)?.secret_bytes());
        Ok(SharedSecret::from(secret))
    }

    fn pub_key(&self) -> &[u8] {
        &self.share
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn key() -> Vec<u8> {
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref().to_vec()
    }

    fn peer(pkcs8: &[u8], secret: [u8; 32]) -> Peer {
        Peer { key: crate::store::public_key(pkcs8), secret, name: "x".into(), addr: None }
    }

    /// Paired PCs talk, with the hybrid key exchange; a PC whose key isn't
    /// the one paired, or that hasn't got the secret, gets nowhere.
    #[test]
    fn paired_only() {
        let (a, b, stranger) = (key(), key(), key());
        let secret = [7u8; 32];
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let b2 = b.clone();
        let a_peer = peer(&a, secret);
        let server = std::thread::spawn(move || {
            let mut results = Vec::new();
            for _ in 0..3 {
                let (tcp, _) = l.accept().unwrap();
                match accept(tcp, &b2, std::slice::from_ref(&a_peer)) {
                    Ok(Some((i, mut s))) => {
                        let msg = crate::wire::recv(&mut s);
                        if let Ok(m) = msg {
                            crate::wire::send(&mut s, &m).unwrap();
                            results.push(format!("ok{i}"));
                        } else {
                            results.push("tls failed".into());
                        }
                    }
                    Ok(None) => results.push("no hello".into()),
                    Err(_) => results.push("tls failed".into()),
                }
            }
            results
        });
        let t = Duration::from_secs(2);
        let mut s = connect(addr, &a, &peer(&b, secret), t).unwrap();
        assert_eq!(s.conn.negotiated_key_exchange_group().unwrap().name(), NamedGroup::X25519MLKEM768);
        crate::wire::send(&mut s, b"hi").unwrap();
        assert_eq!(crate::wire::recv(&mut s).unwrap(), b"hi");
        // Without the secret: no answer.
        assert!(connect(addr, &a, &peer(&b, [8u8; 32]), t).is_err());
        // With the secret but another key: TLS refuses it (the server
        // checks the client's key after the client has finished, so it shows
        // at the first answer).
        let r = connect(addr, &stranger, &peer(&b, secret), t).and_then(|mut s| {
            crate::wire::send(&mut s, b"hi")?;
            crate::wire::recv(&mut s)
        });
        assert!(r.is_err());
        assert_eq!(server.join().unwrap(), ["ok0", "no hello", "tls failed"]);
    }
}
