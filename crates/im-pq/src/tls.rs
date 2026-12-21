//! Experimental host-only authenticated TLS 1.3 transport.
use crate::{
    identity::{
        HybridIdentity, HybridPeerId, HybridPublicKey, ProofContext, Role, ID_LEN, PUBLIC_LEN,
        SIGNATURE_LEN,
    },
    Error as PqError, TryCryptoRng,
};
use im_link::{
    admission::{Admission, Error as AdmissionError},
    lifecycle::{Association, Stats},
};
use openssl::{
    pkey::{PKeyRef, Private},
    ssl::{
        select_next_proto, AlpnError, Ssl, SslContext, SslContextBuilder, SslMethod, SslOptions,
        SslSessionCacheMode, SslStream, SslVerifyMode, SslVersion,
    },
    x509::{X509Ref, X509VerifyResult},
};
use sha2::{Digest, Sha384};
use std::{
    borrow::ToOwned,
    io::{self, Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

pub const MAX_MESSAGE: usize = 4096;
const ALPN: &[u8] = b"\x07im-pq/1";
const GROUP: &str = "X25519MLKEM768";
const EXPORTER: &str = "EXPORTER-IndieMesh-IM-0014-v1";
const BINDING_DOMAIN: &[u8] = b"IndieMesh/IM-0014/v1/tls-binding:";
const CONFIRM_I: &[u8; 5] = b"IM14\x01";
const CONFIRM_R: &[u8; 5] = b"IM14\x02";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Config,
    UnsupportedTls,
    Admission(AdmissionError),
    Tls,
    Authentication,
    InvalidLength,
    Timeout,
    Io,
    Closed,
    Pq(PqError),
}
impl From<PqError> for Error {
    fn from(error: PqError) -> Self {
        Self::Pq(error)
    }
}
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Self::Timeout,
            _ => Self::Io,
        }
    }
}

struct DeadlineStream {
    stream: TcpStream,
    until: Instant,
}
impl DeadlineStream {
    fn new(stream: TcpStream, timeout: Duration) -> Result<Self, Error> {
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            until: deadline(timeout)?,
        })
    }
    fn remaining(&self) -> io::Result<Duration> {
        let remaining = self.until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            Err(io::Error::new(io::ErrorKind::TimedOut, "deadline expired"))
        } else {
            Ok(remaining)
        }
    }
}
impl Read for DeadlineStream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.remaining()?))?;
        self.stream.read(output)
    }
}
impl Write for DeadlineStream {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.write(input)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.remaining()?;
        self.stream.flush()
    }
}
fn deadline(timeout: Duration) -> Result<Instant, Error> {
    if timeout.is_zero() {
        return Err(Error::Timeout);
    }
    Instant::now().checked_add(timeout).ok_or(Error::Timeout)
}
type Stream = SslStream<DeadlineStream>;

#[cfg(test)]
fn context(server: bool) -> Result<SslContextBuilder, Error> {
    context_for(server, ALPN)
}

fn context_for(server: bool, alpn: &'static [u8]) -> Result<SslContextBuilder, Error> {
    if openssl::version::number() < 0x3050_0000 {
        return Err(Error::UnsupportedTls);
    }
    let mut ctx = SslContext::builder(if server {
        SslMethod::tls_server()
    } else {
        SslMethod::tls_client()
    })
    .map_err(|_| Error::Config)?;
    ctx.set_min_proto_version(Some(SslVersion::TLS1_3))
        .map_err(|_| Error::Config)?;
    ctx.set_max_proto_version(Some(SslVersion::TLS1_3))
        .map_err(|_| Error::Config)?;
    ctx.set_groups_list(GROUP)
        .map_err(|_| Error::UnsupportedTls)?;
    ctx.set_ciphersuites("TLS_AES_256_GCM_SHA384:TLS_CHACHA20_POLY1305_SHA256")
        .map_err(|_| Error::Config)?;
    ctx.set_session_cache_mode(SslSessionCacheMode::OFF);
    ctx.set_options(SslOptions::NO_TICKET);
    ctx.set_num_tickets(0).map_err(|_| Error::Config)?;
    ctx.set_max_early_data(0).map_err(|_| Error::Config)?;
    if server {
        // The client is authenticated by the application proof below, before delivery.
        ctx.set_verify(SslVerifyMode::NONE);
        ctx.set_alpn_select_callback(move |_, offered| {
            select_next_proto(alpn, offered).ok_or(AlpnError::ALERT_FATAL)
        });
    } else {
        ctx.set_verify(SslVerifyMode::PEER);
        ctx.set_alpn_protos(alpn).map_err(|_| Error::Config)?;
    }
    Ok(ctx)
}

fn binding(
    stream: &Stream,
    initiator: HybridPeerId,
    responder: HybridPeerId,
) -> Result<[u8; 48], Error> {
    binding_for(
        stream,
        initiator.as_bytes(),
        responder.as_bytes(),
        ALPN,
        EXPORTER,
        BINDING_DOMAIN,
    )
}

fn binding_for(
    stream: &Stream,
    initiator: &[u8; ID_LEN],
    responder: &[u8; ID_LEN],
    alpn: &[u8],
    label: &str,
    domain: &[u8],
) -> Result<[u8; 48], Error> {
    if initiator == responder
        || stream.ssl().selected_alpn_protocol() != Some(&alpn[1..])
        || stream.ssl().version2() != Some(SslVersion::TLS1_3)
        || stream.ssl().session_reused()
    {
        return Err(Error::Authentication);
    }
    let mut context = [0; 2 * ID_LEN];
    context[..ID_LEN].copy_from_slice(initiator);
    context[ID_LEN..].copy_from_slice(responder);
    let mut exporter = Zeroizing::new([0; 48]);
    stream
        .ssl()
        .export_keying_material(&mut exporter[..], label, Some(&context))
        .map_err(|_| Error::Authentication)?;
    let mut hash = Sha384::new();
    hash.update(domain);
    hash.update(&exporter[..]);
    hash.update(context);
    Ok(hash.finalize().into())
}

fn send_proof<R: TryCryptoRng + ?Sized>(
    stream: &mut Stream,
    identity: &HybridIdentity,
    proof_context: &ProofContext,
    rng: &mut R,
) -> Result<(), Error> {
    let signature = identity.sign(proof_context, rng)?;
    stream.write_all(identity.public_key().as_bytes())?;
    stream.write_all(&signature)?;
    stream.flush()?;
    Ok(())
}

fn read_proof(stream: &mut Stream, proof_context: &ProofContext) -> Result<(), Error> {
    let mut public = [0; PUBLIC_LEN];
    stream.read_exact(&mut public)?;
    let public = HybridPublicKey::decode(&public)?;
    if public.peer_id() != proof_context.expected_signer() {
        return Err(Error::Authentication);
    }
    let mut signature = [0; SIGNATURE_LEN];
    stream.read_exact(&mut signature)?;
    public
        .verify(proof_context, &signature)
        .map_err(|_| Error::Authentication)
}

fn expect(stream: &mut Stream, expected: &[u8; 5]) -> Result<(), Error> {
    let mut actual = [0; 5];
    stream.read_exact(&mut actual)?;
    if &actual != expected {
        return Err(Error::Authentication);
    }
    Ok(())
}

fn connect_tls(
    socket: TcpStream,
    pinned_certificate: &X509Ref,
    server_name: &str,
    timeout: Duration,
    alpn: &'static [u8],
) -> Result<Stream, Error> {
    let socket = DeadlineStream::new(socket, timeout)?;
    let mut ctx = context_for(false, alpn)?;
    ctx.cert_store_mut()
        .add_cert(pinned_certificate.to_owned())
        .map_err(|_| Error::Config)?;
    let mut ssl = Ssl::new(&ctx.build()).map_err(|_| Error::Config)?;
    ssl.set_hostname(server_name).map_err(|_| Error::Config)?;
    ssl.param_mut()
        .set_host(server_name)
        .map_err(|_| Error::Config)?;
    let stream = ssl.connect(socket).map_err(|_| Error::Tls)?;
    let presented = stream
        .ssl()
        .peer_certificate()
        .ok_or(Error::Authentication)?;
    if stream.ssl().verify_result() != X509VerifyResult::OK
        || presented.to_der().map_err(|_| Error::Authentication)?
            != pinned_certificate.to_der().map_err(|_| Error::Config)?
    {
        return Err(Error::Authentication);
    }
    Ok(stream)
}

fn accept_tls(
    socket: TcpStream,
    certificate: &X509Ref,
    private_key: &PKeyRef<Private>,
    timeout: Duration,
    alpn: &'static [u8],
) -> Result<Stream, Error> {
    let socket = DeadlineStream::new(socket, timeout)?;
    let mut ctx = context_for(true, alpn)?;
    ctx.set_certificate(certificate)
        .map_err(|_| Error::Config)?;
    ctx.set_private_key(private_key)
        .map_err(|_| Error::Config)?;
    ctx.check_private_key().map_err(|_| Error::Config)?;
    let ssl = Ssl::new(&ctx.build()).map_err(|_| Error::Config)?;
    let stream = ssl.accept(socket).map_err(|_| Error::Tls)?;
    Ok(stream)
}

fn certificate_binding(certificate: &X509Ref) -> Result<[u8; 48], Error> {
    Ok(Sha384::digest(certificate.to_der().map_err(|_| Error::Config)?).into())
}

/// An authenticated ordered link. No application API is exposed during the handshake.
pub struct TlsSession<P = HybridPeerId> {
    stream: Option<Stream>,
    peer: P,
    local: P,
    certificate: [u8; 48],
    initiator: bool,
    stats: Stats,
}
impl TlsSession {
    pub fn initiate<R: TryCryptoRng + ?Sized>(
        socket: TcpStream,
        pinned_certificate: &X509Ref,
        server_name: &str,
        identity: &HybridIdentity,
        expected: HybridPeerId,
        rng: &mut R,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let local = identity.public_key().peer_id();
        if local == expected || server_name.is_empty() {
            return Err(Error::Config);
        }
        let mut stream = connect_tls(socket, pinned_certificate, server_name, timeout, ALPN)?;
        let hash = binding(&stream, local, expected)?;
        let initiator = ProofContext::new(Role::Initiator, local, expected, hash)?;
        let responder = ProofContext::new(Role::Responder, local, expected, hash)?;
        send_proof(&mut stream, identity, &initiator, rng)?;
        read_proof(&mut stream, &responder)?;
        stream.write_all(CONFIRM_I)?;
        stream.flush()?;
        expect(&mut stream, CONFIRM_R)?;
        stream.get_ref().remaining()?;
        Ok(Self {
            stream: Some(stream),
            peer: expected,
            local,
            certificate: certificate_binding(pinned_certificate)?,
            initiator: true,
            stats: Stats::new(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn accept<R: TryCryptoRng + ?Sized>(
        admission: &Admission,
        socket: TcpStream,
        certificate: &X509Ref,
        private_key: &PKeyRef<Private>,
        identity: &HybridIdentity,
        expected: HybridPeerId,
        rng: &mut R,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let local = identity.public_key().peer_id();
        if local == expected {
            return Err(Error::Config);
        }
        let permit = admission
            .acquire(socket.peer_addr()?.ip(), timeout)
            .map_err(Error::Admission)?;
        let mut stream = accept_tls(socket, certificate, private_key, permit.timeout(), ALPN)?;
        let hash = binding(&stream, expected, local)?;
        let initiator = ProofContext::new(Role::Initiator, expected, local, hash)?;
        let responder = ProofContext::new(Role::Responder, expected, local, hash)?;
        read_proof(&mut stream, &initiator)?;
        send_proof(&mut stream, identity, &responder, rng)?;
        expect(&mut stream, CONFIRM_I)?;
        stream.write_all(CONFIRM_R)?;
        stream.flush()?;
        stream.get_ref().remaining()?;
        Ok(Self {
            stream: Some(stream),
            peer: expected,
            local,
            certificate: certificate_binding(certificate)?,
            initiator: false,
            stats: Stats::new(),
        })
    }
}

impl<P: Copy> TlsSession<P> {
    pub fn peer(&self) -> P {
        self.peer
    }

    pub fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    pub fn send(&mut self, data: &[u8], timeout: Duration) -> Result<(), Error> {
        if data.is_empty() || data.len() > MAX_MESSAGE {
            return Err(Error::InvalidLength);
        }
        let until = deadline(timeout)?;
        let mut stream = self.stream.take().ok_or(Error::Closed)?;
        stream.get_mut().until = until;
        stream.write_all(&(data.len() as u16).to_be_bytes())?;
        stream.write_all(data)?;
        stream.flush()?;
        stream.get_ref().remaining()?;
        self.stream = Some(stream);
        self.stats.record_sent();
        Ok(())
    }

    pub fn receive(&mut self, output: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        output.zeroize();
        let until = deadline(timeout)?;
        let mut stream = self.stream.take().ok_or(Error::Closed)?;
        stream.get_mut().until = until;
        let mut header = [0; 2];
        stream.read_exact(&mut header)?;
        let n = usize::from(u16::from_be_bytes(header));
        if n == 0 || n > MAX_MESSAGE || n > output.len() {
            return Err(Error::InvalidLength);
        }
        let result = stream
            .read_exact(&mut output[..n])
            .and_then(|_| stream.get_ref().remaining().map(|_| ()));
        if let Err(error) = result {
            output[..n].zeroize();
            return Err(error.into());
        }
        self.stream = Some(stream);
        self.stats.record_received();
        Ok(n)
    }
}

impl<P: Copy + Eq> Association for TlsSession<P> {
    type Binding = (P, P, [u8; 48], bool);
    type Error = Error;

    fn binding(&self) -> Self::Binding {
        (self.local, self.peer, self.certificate, self.initiator)
    }

    fn stats(&self) -> Stats {
        self.stats
    }

    fn is_open(&self) -> bool {
        TlsSession::is_open(self)
    }

    fn send(&mut self, data: &[u8], timeout: Duration) -> Result<(), Self::Error> {
        TlsSession::send(self, data, timeout)
    }

    fn receive(&mut self, output: &mut [u8], timeout: Duration) -> Result<usize, Self::Error> {
        TlsSession::receive(self, output, timeout)
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "conservative")]
mod conservative;
#[cfg(feature = "conservative")]
pub use conservative::ConservativeTlsSession;
