use crate::host::MAX_MESSAGE;
use crate::policy::{Observation, PolicyEngine, Reason};
use crate::tcp::{Session, MAX_TCP_MESSAGE};
use im_core::identity::PEER_ID_LEN;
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
}

struct Inner {
    state: State,
    active: bool,
    policy: Option<DevicePolicy>,
    tcp: Option<Session>,
    tcp_revoked: bool,
}

impl Inner {
    fn environment_at(&self, now: Instant) -> Reason {
        self.policy
            .as_ref()
            .map_or(Reason::Ready, |policy| policy.environment_at(now))
    }

    fn revoke_tcp(&mut self) {
        self.tcp = None;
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
                tcp: None,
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
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if inner.state != State::Running
            || !inner
                .environment_at(Instant::now())
                .allows_direct_transfer()
            || inner.tcp.as_ref().is_some_and(|session| !session.is_open())
        {
            inner.revoke_tcp();
        }
        Ok(inner.tcp.is_some())
    }

    pub fn open_tcp(
        &self,
        stream: TcpStream,
        seed: &[u8; 32],
        peer: &[u8; PEER_ID_LEN],
        responder: bool,
    ) -> Result<(), TcpError> {
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        drop(operation.take_tcp().map_err(TcpError::Supervisor)?);
        let session = Session::open(stream, seed, peer, responder).map_err(TcpError::Transport)?;
        operation.retain_tcp(session).map_err(TcpError::Supervisor)
    }

    pub fn send_tcp(&self, data: &[u8]) -> Result<(), TcpError> {
        if data.is_empty() || data.len() > MAX_TCP_MESSAGE {
            return Err(TcpError::Transport(crate::host::Error::InvalidInput));
        }
        let operation = self.begin().map_err(TcpError::Supervisor)?;
        let mut session = operation
            .take_tcp()
            .map_err(TcpError::Supervisor)?
            .ok_or(TcpError::Missing)?;
        let result = session.send(data).map_err(TcpError::Transport);
        operation
            .retain_tcp(session)
            .map_err(TcpError::Supervisor)?;
        result
    }

    pub fn receive_tcp(&self, output: &mut [u8]) -> Result<usize, TcpError> {
        output.fill(0);
        let result = (|| {
            if output.len() < MAX_TCP_MESSAGE {
                return Err(TcpError::Transport(crate::host::Error::InvalidInput));
            }
            let operation = self.begin().map_err(TcpError::Supervisor)?;
            let mut session = operation
                .take_tcp()
                .map_err(TcpError::Supervisor)?
                .ok_or(TcpError::Missing)?;
            let result = session.receive(output).map_err(TcpError::Transport);
            operation
                .retain_tcp(session)
                .map_err(TcpError::Supervisor)?;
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
    fn take_tcp(&self) -> Result<Option<Session>, Error> {
        let mut inner = self.0.inner.lock().map_err(|_| Error::Poisoned)?;
        inner.check_tcp()?;
        Ok(inner.tcp.take())
    }

    fn retain_tcp(&self, session: Session) -> Result<(), Error> {
        let mut inner = self.0.inner.lock().map_err(|_| Error::Poisoned)?;
        inner.check_tcp()?;
        if session.is_open() {
            inner.tcp = Some(session);
        }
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
        let session = operation.take_tcp().unwrap().unwrap();
        assert_eq!(a.command(Command::Pause), Ok(State::Pausing));
        assert_eq!(operation.retain_tcp(session), Err(Error::InvalidTransition));
        drop(operation);
        assert_eq!(a.state(), Ok(State::Paused));
        assert_eq!(a.tcp_connected(), Ok(false));
        assert!(b.receive_tcp(&mut output).is_err());
        assert_eq!(output, [0; MAX_MESSAGE]);
        assert_eq!(b.tcp_connected(), Ok(false));
    }
}
