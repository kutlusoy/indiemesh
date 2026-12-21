use super::*;
use crate::conservative::{
    ConservativeIdentity, ConservativePeerId, ConservativePublicKey, ProofContext, PUBLIC_LEN,
    SIGNATURE_LEN,
};

pub type ConservativeTlsSession = TlsSession<ConservativePeerId>;
const ALPN: &[u8] = b"\x07im-pq/2";
const EXPORTER: &str = "EXPORTER-IndieMesh-IM-0016-v1";
const BINDING_DOMAIN: &[u8] = b"IndieMesh/IM-0016/v1/tls-binding:";
const CONFIRM_I: &[u8; 5] = b"IM16\x01";
const CONFIRM_R: &[u8; 5] = b"IM16\x02";

fn contexts(
    stream: &Stream,
    initiator: ConservativePeerId,
    responder: ConservativePeerId,
) -> Result<(ProofContext, ProofContext), Error> {
    let hash = binding_for(
        stream,
        initiator.as_bytes(),
        responder.as_bytes(),
        ALPN,
        EXPORTER,
        BINDING_DOMAIN,
    )?;
    Ok((
        ProofContext::new(Role::Initiator, initiator, responder, hash)?,
        ProofContext::new(Role::Responder, initiator, responder, hash)?,
    ))
}

fn send_proof<R: TryCryptoRng + ?Sized>(
    stream: &mut Stream,
    identity: &ConservativeIdentity,
    context: &ProofContext,
    rng: &mut R,
) -> Result<(), Error> {
    let signature = identity.sign(context, rng)?;
    stream.write_all(identity.public_key().as_bytes())?;
    stream.write_all(&signature)?;
    stream.flush()?;
    Ok(())
}

fn read_proof(stream: &mut Stream, context: &ProofContext) -> Result<(), Error> {
    let mut public = [0; PUBLIC_LEN];
    stream.read_exact(&mut public)?;
    let public = ConservativePublicKey::decode(&public)?;
    if public.peer_id() != context.expected_signer() {
        return Err(Error::Authentication);
    }
    let mut signature = [0; SIGNATURE_LEN];
    stream.read_exact(&mut signature)?;
    public
        .verify(context, &signature)
        .map_err(|_| Error::Authentication)
}

impl ConservativeTlsSession {
    pub fn initiate_conservative<R: TryCryptoRng + ?Sized>(
        socket: TcpStream,
        pinned_certificate: &X509Ref,
        server_name: &str,
        identity: &ConservativeIdentity,
        expected: ConservativePeerId,
        rng: &mut R,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let local = identity.public_key().peer_id();
        if local == expected || server_name.is_empty() {
            return Err(Error::Config);
        }
        let mut stream = connect_tls(socket, pinned_certificate, server_name, timeout, ALPN)?;
        let (initiator, responder) = contexts(&stream, local, expected)?;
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
    pub fn accept_conservative<R: TryCryptoRng + ?Sized>(
        admission: &Admission,
        socket: TcpStream,
        certificate: &X509Ref,
        private_key: &PKeyRef<Private>,
        identity: &ConservativeIdentity,
        expected: ConservativePeerId,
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
        let (initiator, responder) = contexts(&stream, expected, local)?;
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
