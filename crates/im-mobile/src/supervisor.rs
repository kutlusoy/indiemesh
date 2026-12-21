use crate::host::MAX_MESSAGE;
use crate::policy::{Observation, PolicyEngine, Reason};
use crate::tcp::{PathId, PathQuality, Paths, Session, MAX_TCP_MESSAGE, MAX_TCP_PATHS};
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN};
use im_session::{fragment::group::Group, EntropySource};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const OBSERVATION_TTL: Duration = Duration::from_secs(5);
const MIN_ADMISSION_INTERVAL: Duration = Duration::from_secs(1);
const PAYLOAD_RESERVATION_BUDGET: usize = 4 * 1024 * 1024;

struct DevicePolicy {
    engine: PolicyEngine,
    last: Option<(Instant, Reason)>,
    reserved: usize,
    last_admitted: Option<Instant>,
}

impl DevicePolicy {
    fn environment_at(&self, now: Instant) -> Reason {
        match self.last {
            None => Reason::AwaitingObservation,
            Some((time, _)) if now.saturating_duration_since(time) >= OBSERVATION_TTL => {
                Reason::StaleObservation
            }
            Some((_, reason)) => reason,
        }
    }

    fn reason_at(&self, now: Instant) -> Reason {
        let reason = self.environment_at(now);
        if !reason.allows_direct_transfer() {
            return reason;
        }
        if self.reserved > PAYLOAD_RESERVATION_BUDGET - MAX_MESSAGE {
            return Reason::PayloadBudget;
        }
        if self
            .last_admitted
            .is_some_and(|last| now.saturating_duration_since(last) < MIN_ADMISSION_INTERVAL)
        {
            return Reason::Pacing;
        }
        reason
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum State {
    Stopped = 0,
    Running = 1,
    Pausing = 2,
    Paused = 3,
    Stopping = 4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Start,
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Busy,
    InvalidTransition,
    Poisoned,
    PolicyBlocked(Reason),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TcpError {
    Supervisor(Error),
    Transport(crate::host::Error),
    Missing,
    Capacity,
    Binding,
    IdExhausted,
}

struct Inner {
    state: State,
    active: bool,
    policy: Option<DevicePolicy>,
    tcp: Paths,
    next_tcp_id: u64,
    tcp_revoked: bool,
}

impl Inner {
    fn environment_at(&self, now: Instant) -> Reason {
        self.policy
            .as_ref()
            .map_or(Reason::Ready, |policy| policy.environment_at(now))
    }

    fn revoke_tcp(&mut self) {
        self.tcp = Paths::new();
        self.tcp_revoked = true;
    }

    fn check_tcp(&self) -> Result<(), Error> {
        if self.state != State::Running || self.tcp_revoked {
            return Err(Error::InvalidTransition);
        }
        let reason = self.environment_at(Instant::now());
        if !reason.allows_direct_transfer() {
            return Err(Error::PolicyBlocked(reason));
        }
        Ok(())
    }
}

/// A local supervisor for bounded direct endpoint operations.
pub struct Supervisor {
    inner: Mutex<Inner>,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Supervisor {
    pub const fn new() -> Self {
        Self::with_policy(None)
    }

    pub const fn with_device_policy() -> Self {
        Self::with_policy(Some(DevicePolicy {
            engine: PolicyEngine::new(),
            last: None,
            reserved: 0,
            last_admitted: None,
        }))
    }

    const fn with_policy(policy: Option<DevicePolicy>) -> Self {
        Self {
            inner: Mutex::new(Inner {
                state: State::Stopped,
                active: false,
                policy,
                tcp: Paths::new(),
                next_tcp_id: 0,
                tcp_revoked: false,
            }),
        }
    }

    pub fn observe(&self, observation: Observation) -> Result<Reason, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        let policy = inner.policy.as_mut().ok_or(Error::InvalidTransition)?;
        let reason = policy.engine.evaluate(observation);
        let now = Instant::now();
        policy.last = Some((now, reason));
        let reason_at = policy.reason_at(now);
        if !reason.allows_direct_transfer() {
            inner.revoke_tcp();
        }
        Ok(reason_at)
    }

    pub fn policy_reason(&self) -> Result<Reason, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        let now = Instant::now();
        if !inner.environment_at(now).allows_direct_transfer() {
            inner.revoke_tcp();
        }
        Ok(inner
            .policy
            .as_ref()
            .map_or(Reason::Ready, |policy| policy.reason_at(now)))
    }

    pub fn state(&self) -> Result<State, Error> {
        Ok(self.inner.lock().map_err(|_| Error::Poisoned)?.state)
    }

    pub fn command(&self, command: Command) -> Result<State, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if command == Command::Start && inner.state == State::Stopped {
            if let Some(policy) = &mut inner.policy {
                policy.last = None;
                policy.reserved = 0;
                policy.last_admitted = None;
            }
        }
        inner.state = match (command, inner.state) {
            (Command::Start, State::Stopped)
            | (Command::Resume, State::Paused)
            | (Command::Start | Command::Resume, State::Running) => State::Running,
            (Command::Pause, State::Running) if inner.active => State::Pausing,
            (Command::Pause, State::Running) => State::Paused,
            (Command::Pause, State::Pausing | State::Paused) => inner.state,
            (Command::Stop, _) if inner.active => State::Stopping,
            (Command::Stop, _) => State::Stopped,
            _ => return Err(Error::InvalidTransition),
        };
        if matches!(command, Command::Pause | Command::Stop) {
            inner.revoke_tcp();
        }
        Ok(inner.state)
    }

    pub fn close_tcp(&self) -> Result<(), Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        inner.revoke_tcp();
        Ok(())
    }

    pub fn tcp_connected(&self) -> Result<bool, Error> {
        Ok(self.tcp_paths()?.iter().any(Option::is_some))
    }

    /// An idle snapshot of local path identifiers; not a remote liveness probe.
    pub fn tcp_paths(&self) -> Result<[Option<PathId>; MAX_TCP_PATHS], Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if inner.state != State::Running
            || !inner
                .environment_at(Instant::now())
                .allows_direct_transfer()
        {
            inner.revoke_tcp();
        }
        inner.tcp.prune();
        Ok(inner.tcp.ids())
    }

    /// Local observations for currently live paths; no probes are sent.
    pub fn tcp_quality(&self) -> Result<[Option<PathQuality>; MAX_TCP_PATHS], Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if inner.state != State::Running
            || !inner
                .environment_at(Instant::now())
                .allows_direct_transfer()
        {
            inner.revoke_tcp();
        }
        inner.tcp.prune();
        Ok(inner.tcp.quality())
    }

    /// Legacy single-association open: retire all previous paths first.
    pub fn open_tcp(
        &self,
        stream: TcpStream,
        seed: &[u8; 32],
        peer: &[u8; PEER_ID_LEN],
        responder: bool,
    ) -> Result<(), TcpError> {
        self.establish_tcp(stream, seed, peer, responder, true)
            .map(|_| ())
    }

    /// Add an independently authenticated association without replacing live paths.
    pub fn attach_tcp(
        &self,
        stream: TcpStream,
        seed: &[u8; 32],
        peer: &[u8; PEER_ID_LEN],
        responder: bool,
    ) -> Result<PathId, TcpError> {
        self.establish_tcp(stream, seed, peer, responder, false)
    }

    fn establish_tcp(
        &self,
        stream: TcpStream,
        seed: &[u8; 32],
        peer: &[u8; PEER_ID_LEN],
        responder: bool,
        replace: bool,
    ) -> Result<PathId, TcpError> {
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
        if replace {
            paths = Paths::new();
        }
        let result = (|| {
            if paths.count() >= MAX_TCP_PATHS {
                return Err(TcpError::Capacity);
            }
            let identity_error = |_| TcpError::Transport(crate::host::Error::Identity);
            let local = IdentityKey::from_seed(seed)
                .map_err(identity_error)?
                .peer_id()
                .map_err(identity_error)?;
            let remote = PeerId::decode(peer).map_err(identity_error)?;
            if paths
                .binding()
                .is_some_and(|binding| binding != (local, remote))
            {
                return Err(TcpError::Binding);
            }
            let id = operation.allocate_path()?;
            let session =
                Session::open(stream, seed, peer, responder).map_err(TcpError::Transport)?;
            if !paths.attach(id, session) {
                return Err(TcpError::Binding);
            }
            Ok(id)
        })();
        operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
        result
    }

    /// Retire one idle path, leaving other associations intact.
    pub fn close_tcp_path(&self, id: PathId) -> Result<bool, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if inner.active {
            return Err(Error::Busy);
        }
        Ok(inner.tcp.remove(id))
    }

    /// Negotiate group membership as the first application exchange on a fresh path.
    /// Joining requires a matching group on another live path.
    pub fn negotiate_tcp_group(
        &self,
        id: PathId,
        responder: bool,
        existing: Option<Group>,
        entropy: EntropySource,
    ) -> Result<Group, TcpError> {
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
        let result = if paths.group() != existing {
            Err(TcpError::Binding)
        } else {
            paths
                .get_mut(id)
                .ok_or(TcpError::Missing)
                .and_then(|session| {
                    session
                        .negotiate_group(responder, existing, entropy)
                        .map_err(TcpError::Transport)
                })
        };
        if result.is_err() {
            paths.remove(id);
        }
        operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
        result
    }

    pub fn send_group_tcp_on(&self, id: PathId, group: Group, data: &[u8]) -> Result<(), TcpError> {
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
        let result = paths
            .get_mut(id)
            .ok_or(TcpError::Missing)
            .and_then(|session| session.send_group(group, data).map_err(TcpError::Transport));
        operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
        result
    }

    /// Select only among paths authenticated for this group.
    pub fn send_group_tcp_preferred(&self, group: Group, data: &[u8]) -> Result<PathId, TcpError> {
        if im_session::fragment::multipath::validate_record(data, group.outbound()).is_err() {
            return Err(TcpError::Transport(crate::host::Error::InvalidInput));
        }
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
        let result = (|| {
            let id = paths.select(Some(group), true).ok_or(TcpError::Missing)?;
            paths
                .get_mut(id)
                .ok_or(TcpError::Missing)?
                .send_group(group, data)
                .map_err(TcpError::Transport)?;
            Ok(id)
        })();
        operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
        result
    }

    pub fn receive_group_tcp_on(
        &self,
        id: PathId,
        group: Group,
        output: &mut [u8],
    ) -> Result<usize, TcpError> {
        output.fill(0);
        let result = (|| {
            let operation = self.begin().map_err(TcpError::Supervisor)?;
            let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
            let result = paths
                .get_mut(id)
                .ok_or(TcpError::Missing)
                .and_then(|session| {
                    session
                        .receive_group(group, output)
                        .map_err(TcpError::Transport)
                });
            operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
            result
        })();
        if result.is_err() {
            output.fill(0);
        }
        result
    }

    pub fn send_tcp(&self, data: &[u8]) -> Result<(), TcpError> {
        self.send_selected(None, false, false, data).map(|_| ())
    }

    pub fn send_tcp_on(&self, id: PathId, data: &[u8]) -> Result<(), TcpError> {
        self.send_selected(Some(id), false, false, data).map(|_| ())
    }

    /// Round-robin across live paths; never retry a failed or partial send.
    pub fn send_tcp_next(&self, data: &[u8]) -> Result<PathId, TcpError> {
        self.send_selected(None, true, false, data)
    }

    /// Prefer recent local write observations, with bounded exploration.
    pub fn send_tcp_preferred(&self, data: &[u8]) -> Result<PathId, TcpError> {
        self.send_selected(None, true, true, data)
    }

    fn send_selected(
        &self,
        id: Option<PathId>,
        round_robin: bool,
        preferred: bool,
        data: &[u8],
    ) -> Result<PathId, TcpError> {
        if data.is_empty() || data.len() > MAX_TCP_MESSAGE {
            return Err(TcpError::Transport(crate::host::Error::InvalidInput));
        }
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
        let result = (|| {
            let id = id
                .or_else(|| {
                    if preferred {
                        paths.select(None, true)
                    } else if round_robin {
                        paths.next()
                    } else {
                        paths.first()
                    }
                })
                .ok_or(TcpError::Missing)?;
            paths
                .get_mut(id)
                .ok_or(TcpError::Missing)?
                .send(data)
                .map_err(TcpError::Transport)?;
            Ok(id)
        })();
        operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
        result
    }

    pub fn receive_tcp(&self, output: &mut [u8]) -> Result<usize, TcpError> {
        self.receive_selected(None, output)
    }

    pub fn receive_tcp_on(&self, id: PathId, output: &mut [u8]) -> Result<usize, TcpError> {
        self.receive_selected(Some(id), output)
    }

    fn receive_selected(&self, id: Option<PathId>, output: &mut [u8]) -> Result<usize, TcpError> {
        output.fill(0);
        let result = (|| {
            if output.len() < MAX_TCP_MESSAGE {
                return Err(TcpError::Transport(crate::host::Error::InvalidInput));
            }
            let operation = self.begin().map_err(TcpError::Supervisor)?;
            let mut paths = operation.take_tcp().map_err(TcpError::Supervisor)?;
            let result = id
                .or_else(|| paths.first())
                .and_then(|id| paths.get_mut(id))
                .ok_or(TcpError::Missing)
                .and_then(|session| session.receive(output).map_err(TcpError::Transport));
            operation.retain_tcp(paths).map_err(TcpError::Supervisor)?;
            result
        })();
        if result.is_err() {
            output.fill(0);
        }
        result
    }

    pub fn begin(&self) -> Result<Operation<'_>, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if inner.state != State::Running {
            return Err(Error::InvalidTransition);
        }
        if inner.active {
            return Err(Error::Busy);
        }
        let environment = inner.environment_at(Instant::now());
        if !environment.allows_direct_transfer() {
            inner.revoke_tcp();
            return Err(Error::PolicyBlocked(environment));
        }
        if let Some(policy) = &mut inner.policy {
            let now = Instant::now();
            let reason = policy.reason_at(now);
            if !reason.allows_direct_transfer() {
                return Err(Error::PolicyBlocked(reason));
            }
            policy.reserved += MAX_MESSAGE;
            policy.last_admitted = Some(now);
        }
        inner.active = true;
        inner.tcp_revoked = false;
        Ok(Operation(self))
    }
}

/// Dropping the operation releases admission even after an I/O failure.
#[must_use]
pub struct Operation<'a>(&'a Supervisor);

impl Operation<'_> {
    fn take_tcp(&self) -> Result<Paths, Error> {
        let mut inner = self.0.inner.lock().map_err(|_| Error::Poisoned)?;
        inner.check_tcp()?;
        inner.tcp.prune();
        Ok(core::mem::take(&mut inner.tcp))
    }

    fn allocate_path(&self) -> Result<PathId, TcpError> {
        let mut inner = self
            .0
            .inner
            .lock()
            .map_err(|_| TcpError::Supervisor(Error::Poisoned))?;
        inner.check_tcp().map_err(TcpError::Supervisor)?;
        let id = inner.next_tcp_id;
        i64::try_from(id).map_err(|_| TcpError::IdExhausted)?;
        inner.next_tcp_id = id.checked_add(1).ok_or(TcpError::IdExhausted)?;
        Ok(PathId(id))
    }

    fn retain_tcp(&self, mut paths: Paths) -> Result<(), Error> {
        let mut inner = self.0.inner.lock().map_err(|_| Error::Poisoned)?;
        inner.check_tcp()?;
        paths.prune();
        inner.tcp = paths;
        Ok(())
    }
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.0.inner.lock() {
            inner.active = false;
            inner.state = match inner.state {
                State::Pausing => State::Paused,
                State::Stopping => State::Stopped,
                other => other,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn policy_gate_requires_fresh_observation_and_never_resumes_user_pause() {
        use crate::policy::Transport;

        let supervisor = Supervisor::with_device_policy();
        supervisor.command(Command::Start).unwrap();
        assert!(matches!(
            supervisor.begin(),
            Err(Error::PolicyBlocked(Reason::AwaitingObservation))
        ));
        let good = Observation {
            battery_percent: Some(80),
            charging: false,
            thermal: Some(0),
            transport: Transport::Wifi,
            metered: false,
            roaming: false,
            foreground: true,
            power_save: false,
            data_saver: false,
        };
        assert_eq!(supervisor.observe(good), Ok(Reason::Ready));
        let active = supervisor.begin().unwrap();
        let blocked = Observation {
            metered: true,
            ..good
        };
        assert_eq!(supervisor.observe(blocked), Ok(Reason::Metered));
        drop(active);
        assert!(matches!(
            supervisor.begin(),
            Err(Error::PolicyBlocked(Reason::Metered))
        ));
        supervisor.command(Command::Pause).unwrap();
        supervisor.observe(good).unwrap();
        assert_eq!(supervisor.state(), Ok(State::Paused));
        assert!(supervisor.begin().is_err());
        supervisor.command(Command::Resume).unwrap();
        {
            let mut inner = supervisor.inner.lock().unwrap();
            let policy = inner.policy.as_mut().unwrap();
            policy.last = Some((Instant::now() - OBSERVATION_TTL, Reason::Ready));
        }
        assert!(matches!(
            supervisor.begin(),
            Err(Error::PolicyBlocked(Reason::StaleObservation))
        ));
        supervisor.command(Command::Stop).unwrap();
        supervisor.command(Command::Start).unwrap();
        assert_eq!(supervisor.policy_reason(), Ok(Reason::AwaitingObservation));
        supervisor.observe(good).unwrap();
        drop(supervisor.begin().unwrap());
        assert!(matches!(
            supervisor.begin(),
            Err(Error::PolicyBlocked(Reason::Pacing))
        ));
        {
            let mut inner = supervisor.inner.lock().unwrap();
            let policy = inner.policy.as_mut().unwrap();
            policy.last_admitted = None;
            policy.reserved = PAYLOAD_RESERVATION_BUDGET;
        }
        assert!(matches!(
            supervisor.begin(),
            Err(Error::PolicyBlocked(Reason::PayloadBudget))
        ));
    }

    #[test]
    fn stop_waits_for_operation_and_blocks_new_work() {
        let supervisor = Supervisor::new();
        assert!(supervisor.begin().is_err());
        assert_eq!(supervisor.command(Command::Start), Ok(State::Running));
        let active = supervisor.begin().unwrap();
        assert!(matches!(supervisor.begin(), Err(Error::Busy)));
        thread::scope(|scope| {
            scope
                .spawn(|| {
                    assert_eq!(supervisor.command(Command::Stop), Ok(State::Stopping));
                    assert!(supervisor.begin().is_err());
                    assert!(supervisor.command(Command::Start).is_err());
                })
                .join()
                .unwrap();
        });
        drop(active);
        assert_eq!(supervisor.state(), Ok(State::Stopped));
        assert!(supervisor.begin().is_err());
        assert_eq!(supervisor.command(Command::Start), Ok(State::Running));
    }

    #[test]
    fn pause_drains_and_resume_requires_paused() {
        let supervisor = Supervisor::new();
        supervisor.command(Command::Start).unwrap();
        let active = supervisor.begin().unwrap();
        assert_eq!(supervisor.command(Command::Pause), Ok(State::Pausing));
        assert!(supervisor.command(Command::Resume).is_err());
        assert!(supervisor.begin().is_err());
        drop(active);
        assert_eq!(supervisor.state(), Ok(State::Paused));
        assert!(supervisor.command(Command::Start).is_err());
        assert_eq!(supervisor.command(Command::Resume), Ok(State::Running));
        assert!(supervisor.begin().is_ok());
    }

    #[test]
    fn stop_overrides_pending_pause() {
        let supervisor = Supervisor::new();
        supervisor.command(Command::Start).unwrap();
        let active = supervisor.begin().unwrap();
        supervisor.command(Command::Pause).unwrap();
        assert_eq!(supervisor.command(Command::Stop), Ok(State::Stopping));
        assert!(supervisor.command(Command::Pause).is_err());
        drop(active);
        assert_eq!(supervisor.state(), Ok(State::Stopped));
        assert_eq!(supervisor.command(Command::Stop), Ok(State::Stopped));
    }

    #[test]
    fn idle_pause_and_stop_are_immediate() {
        let supervisor = Supervisor::new();
        supervisor.command(Command::Start).unwrap();
        assert_eq!(supervisor.command(Command::Pause), Ok(State::Paused));
        assert_eq!(supervisor.command(Command::Stop), Ok(State::Stopped));
        assert!(supervisor.command(Command::Resume).is_err());
    }

    #[test]
    fn persistent_tcp_records_and_manual_pause() {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};

        let a = Supervisor::new();
        let b = Supervisor::new();
        a.command(Command::Start).unwrap();
        b.command(Command::Start).unwrap();
        let alice = [1; 32];
        let bob = [2; 32];
        let alice_id = crate::peer_id(&alice).unwrap();
        let bob_id = crate::peer_id(&bob).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (stream, _) = listener.accept().unwrap();
                b.open_tcp(stream, &bob, &alice_id, true).unwrap();
            });
            let stream = TcpStream::connect(address).unwrap();
            a.open_tcp(stream, &alice, &bob_id, false).unwrap();
            server.join().unwrap();
        });
        assert_eq!(a.tcp_connected(), Ok(true));
        assert_eq!(b.tcp_connected(), Ok(true));
        let mut output = [0; MAX_MESSAGE];
        for data in [b"one".as_slice(), b"two".as_slice()] {
            a.send_tcp(data).unwrap();
            let n = b.receive_tcp(&mut output).unwrap();
            assert_eq!(&output[..n], data);
        }
        b.send_tcp(b"reply").unwrap();
        assert_eq!(a.receive_tcp(&mut output), Ok(5));
        assert_eq!(&output[..5], b"reply");
        let operation = a.begin().unwrap();
        let session = operation.take_tcp().unwrap();
        assert_eq!(a.command(Command::Pause), Ok(State::Pausing));
        assert_eq!(operation.retain_tcp(session), Err(Error::InvalidTransition));
        drop(operation);
        assert_eq!(a.state(), Ok(State::Paused));
        assert_eq!(a.tcp_connected(), Ok(false));
        assert!(b.receive_tcp(&mut output).is_err());
        assert_eq!(output, [0; MAX_MESSAGE]);
        assert_eq!(b.tcp_connected(), Ok(false));
    }

    #[test]
    fn two_authenticated_paths_are_independent_and_share_a_binding() {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};

        let a = Supervisor::new();
        let b = Supervisor::new();
        a.command(Command::Start).unwrap();
        b.command(Command::Start).unwrap();
        let alice = [11; 32];
        let bob = [12; 32];
        let alice_id = crate::peer_id(&alice).unwrap();
        let bob_id = crate::peer_id(&bob).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let connect = || {
            thread::scope(|scope| {
                let server = scope.spawn(|| {
                    let (stream, _) = listener.accept().unwrap();
                    b.attach_tcp(stream, &bob, &alice_id, true).unwrap()
                });
                let stream = TcpStream::connect(address).unwrap();
                let left = a.attach_tcp(stream, &alice, &bob_id, false).unwrap();
                (left, server.join().unwrap())
            })
        };
        let (a1, b1) = connect();
        let (a2, b2) = connect();
        assert_ne!(a1, a2);
        assert_eq!(a.tcp_paths().unwrap(), [Some(a1), Some(a2), None, None]);
        let mut output = [0; MAX_MESSAGE];
        assert_eq!(a.send_tcp_next(b"left"), Ok(a1));
        assert_eq!(a.send_tcp_next(b"right"), Ok(a2));
        assert_eq!(b.receive_tcp_on(b2, &mut output), Ok(5));
        assert_eq!(&output[..5], b"right");
        assert_eq!(b.receive_tcp_on(b1, &mut output), Ok(4));
        assert_eq!(&output[..4], b"left");
        let chosen = a.send_tcp_preferred(b"preferred").unwrap();
        let remote = if chosen == a1 { b1 } else { b2 };
        assert_eq!(b.receive_tcp_on(remote, &mut output), Ok(9));
        assert_eq!(&output[..9], b"preferred");
        let metrics = a.tcp_quality().unwrap();
        let sent: u64 = metrics
            .iter()
            .flatten()
            .map(|p| p.quality.sent_records)
            .sum();
        assert_eq!(sent, 3);

        // Explicit application group reconstruction using both authenticated paths.
        use im_session::fragment::{
            multipath::{GroupId, Receiver, Sender},
            Progress,
        };
        let group = GroupId::new([0x73; 16]).unwrap();
        let mut sender = Sender::new(group);
        let mut buffer = [0; 32];
        let mut receiver = Receiver::new(group, &mut buffer, 1000).unwrap();
        let message = b"arbitrary payload";
        let outbound = sender.start(message, 9).unwrap();
        let mut fragment = [0; MAX_TCP_MESSAGE];
        let len = outbound.encode(0, &mut fragment).unwrap();
        a.send_tcp_on(a1, &fragment[..len]).unwrap();
        let len = outbound.encode(1, &mut fragment).unwrap();
        a.send_tcp_on(a2, &fragment[..len]).unwrap();
        let len = b.receive_tcp_on(b2, &mut output).unwrap();
        assert!(matches!(
            receiver.accept_authenticated(&output[..len], 0),
            Ok(Progress::Pending { .. })
        ));
        let len = b.receive_tcp_on(b1, &mut output).unwrap();
        assert_eq!(
            receiver.accept_authenticated(&output[..len], 1),
            Ok(Progress::Complete { id: 1, message })
        );

        // A different local identity must not discard the authenticated paths.
        let stream = TcpStream::connect(address).unwrap();
        let (_unused, _) = listener.accept().unwrap();
        assert_eq!(
            a.attach_tcp(stream, &[13; 32], &bob_id, false),
            Err(TcpError::Binding)
        );
        assert_eq!(a.tcp_paths().unwrap(), [Some(a1), Some(a2), None, None]);
        assert_eq!(a.close_tcp_path(a1), Ok(true));
        assert!(b.receive_tcp_on(b1, &mut output).is_err());
        assert_eq!(output, [0; MAX_MESSAGE]);
        assert_eq!(b.send_tcp_on(b2, b"still live"), Ok(()));
        assert_eq!(a.receive_tcp_on(a2, &mut output), Ok(10));
        assert_eq!(&output[..10], b"still live");
        assert_eq!(a.send_tcp_on(a1, b"stale"), Err(TcpError::Missing));
        let (a3, b3) = connect();
        assert_ne!(a1, a3);
        let (a4, b4) = connect();
        connect();

        fn entropy(output: &mut [u8]) -> Result<(), im_session::EntropyError> {
            use std::sync::atomic::{AtomicU8, Ordering};
            static NEXT: AtomicU8 = AtomicU8::new(1);
            output.fill(NEXT.fetch_add(1, Ordering::Relaxed));
            Ok(())
        }
        let (ga, gb) = thread::scope(|scope| {
            let responder = scope.spawn(|| b.negotiate_tcp_group(b3, true, None, entropy).unwrap());
            let initiator = a.negotiate_tcp_group(a3, false, None, entropy).unwrap();
            (initiator, responder.join().unwrap())
        });
        assert_eq!(ga.outbound(), gb.inbound());
        assert_eq!(ga.inbound(), gb.outbound());
        thread::scope(|scope| {
            let responder = scope.spawn(|| b.negotiate_tcp_group(b4, true, Some(gb), entropy));
            assert_eq!(a.negotiate_tcp_group(a4, false, Some(ga), entropy), Ok(ga));
            assert_eq!(responder.join().unwrap(), Ok(gb));
        });
        assert!(a.send_tcp_on(a3, b"raw").is_err());
        let mut sender = Sender::new(ga.outbound());
        let mut storage = [0; 32];
        let mut receiver = Receiver::new(gb.inbound(), &mut storage, 1000).unwrap();
        let data = b"group-confirmed data";
        let outbound = sender.start(data, 10).unwrap();
        let len = outbound.encode(0, &mut fragment).unwrap();
        let selected = a.send_group_tcp_preferred(ga, &fragment[..len]).unwrap();
        assert!(selected == a3 || selected == a4);
        let (other, first_remote, second_remote) = if selected == a3 {
            (a4, b3, b4)
        } else {
            (a3, b4, b3)
        };
        let len = outbound.encode(1, &mut fragment).unwrap();
        a.send_group_tcp_on(other, ga, &fragment[..len]).unwrap();
        let len = b
            .receive_group_tcp_on(second_remote, gb, &mut output)
            .unwrap();
        assert!(matches!(
            receiver.accept_authenticated(&output[..len], 0),
            Ok(Progress::Pending { .. })
        ));
        let len = b
            .receive_group_tcp_on(first_remote, gb, &mut output)
            .unwrap();
        assert_eq!(
            receiver.accept_authenticated(&output[..len], 1),
            Ok(Progress::Complete {
                id: 1,
                message: data
            })
        );
        let metrics = a.tcp_quality().unwrap();
        for path in metrics
            .iter()
            .flatten()
            .filter(|p| p.id == a3 || p.id == a4)
        {
            assert_eq!(path.quality.sent_records, 1);
        }
        let count = a.tcp_paths().unwrap().iter().flatten().count();
        assert_eq!(count, MAX_TCP_PATHS);
        let stream = TcpStream::connect(address).unwrap();
        let (_unused_capacity, _) = listener.accept().unwrap();
        assert_eq!(
            a.attach_tcp(stream, &alice, &bob_id, false),
            Err(TcpError::Capacity)
        );
        assert_eq!(a.command(Command::Pause), Ok(State::Paused));
        assert_eq!(a.tcp_paths().unwrap(), [None; MAX_TCP_PATHS]);
        assert_eq!(a.tcp_quality().unwrap(), [None; MAX_TCP_PATHS]);
    }
}
