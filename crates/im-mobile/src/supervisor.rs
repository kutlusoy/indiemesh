use std::sync::Mutex;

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
}

struct Inner {
    state: State,
    active: bool,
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
        Self {
            inner: Mutex::new(Inner {
                state: State::Stopped,
                active: false,
            }),
        }
    }

    pub fn state(&self) -> Result<State, Error> {
        Ok(self.inner.lock().map_err(|_| Error::Poisoned)?.state)
    }

    pub fn command(&self, command: Command) -> Result<State, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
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
        Ok(inner.state)
    }

    pub fn begin(&self) -> Result<Operation<'_>, Error> {
        let mut inner = self.inner.lock().map_err(|_| Error::Poisoned)?;
        if inner.state != State::Running {
            return Err(Error::InvalidTransition);
        }
        if inner.active {
            return Err(Error::Busy);
        }
        inner.active = true;
        Ok(Operation(self))
    }
}

/// Dropping the operation releases admission even after an I/O failure.
#[must_use]
pub struct Operation<'a>(&'a Supervisor);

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
}
