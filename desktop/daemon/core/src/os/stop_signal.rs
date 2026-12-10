//! The OS signals that ask the daemon to stop, and the listeners that turn
//! them into a graceful shutdown instead of the platform's default exit.
//!
//! Unix: `SIGTERM` and `SIGINT`. Windows: the `CTRL_C`, `CTRL_BREAK`,
//! `CTRL_CLOSE` and `CTRL_SHUTDOWN` console events (`CTRL_LOGOFF` is ignored,
//! since it arrives for any user's logoff). [`StopSignals::install`] registers
//! every listener before boot and keeps them for the whole run, so a signal is
//! queued instead of ending the process.

use std::io;

#[cfg(unix)]
use tokio::signal::unix::{Signal, SignalKind, signal};
#[cfg(windows)]
use tokio::signal::windows::{CtrlBreak, CtrlC, CtrlClose, CtrlShutdown};

/// One OS signal that asks the daemon to stop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopSignal {
    /// `SIGTERM`: a service manager or another process asking for a stop.
    #[cfg(unix)]
    Terminate,
    /// `SIGINT`: Ctrl-C in the terminal running the daemon.
    #[cfg(unix)]
    Interrupt,
    /// `CTRL_C_EVENT`: Ctrl-C in the console running the daemon.
    #[cfg(windows)]
    CtrlC,
    /// `CTRL_BREAK_EVENT`: Ctrl-Break, or a parent process asking for a stop.
    #[cfg(windows)]
    CtrlBreak,
    /// `CTRL_CLOSE_EVENT`: the console window is closing.
    #[cfg(windows)]
    CtrlClose,
    /// `CTRL_SHUTDOWN_EVENT`: the system is shutting down.
    #[cfg(windows)]
    CtrlShutdown,
}

impl StopSignal {
    /// The signal's name as the shutdown log line spells it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            #[cfg(unix)]
            Self::Terminate => "SIGTERM",
            #[cfg(unix)]
            Self::Interrupt => "SIGINT",
            #[cfg(windows)]
            Self::CtrlC => "CTRL_C",
            #[cfg(windows)]
            Self::CtrlBreak => "CTRL_BREAK",
            #[cfg(windows)]
            Self::CtrlClose => "CTRL_CLOSE",
            #[cfg(windows)]
            Self::CtrlShutdown => "CTRL_SHUTDOWN",
        }
    }
}

/// Every stop signal's listener, registered for as long as this value lives.
pub struct StopSignals {
    #[cfg(unix)]
    terminate: Signal,
    #[cfg(unix)]
    interrupt: Signal,
    #[cfg(windows)]
    c: CtrlC,
    #[cfg(windows)]
    r#break: CtrlBreak,
    #[cfg(windows)]
    close: CtrlClose,
    #[cfg(windows)]
    shutdown: CtrlShutdown,
}

impl StopSignals {
    /// Register a listener for every stop signal. From this call on, those
    /// signals are queued for [`Self::recv`] instead of ending the process.
    /// Needs a running tokio runtime.
    ///
    /// # Errors
    ///
    /// The OS refused to register a handler.
    pub fn install() -> io::Result<Self> {
        #[cfg(unix)]
        let signals = Self {
            terminate: signal(SignalKind::terminate())?,
            interrupt: signal(SignalKind::interrupt())?,
        };
        #[cfg(windows)]
        let signals = Self {
            c: tokio::signal::windows::ctrl_c()?,
            r#break: tokio::signal::windows::ctrl_break()?,
            close: tokio::signal::windows::ctrl_close()?,
            shutdown: tokio::signal::windows::ctrl_shutdown()?,
        };
        Ok(signals)
    }

    /// The next stop signal, including any that arrived since
    /// [`Self::install`].
    pub async fn recv(&mut self) -> StopSignal {
        #[cfg(unix)]
        let received = tokio::select! {
            Some(()) = self.terminate.recv() => StopSignal::Terminate,
            Some(()) = self.interrupt.recv() => StopSignal::Interrupt,
            else => std::future::pending().await,
        };
        #[cfg(windows)]
        let received = tokio::select! {
            Some(()) = self.c.recv() => StopSignal::CtrlC,
            Some(()) = self.r#break.recv() => StopSignal::CtrlBreak,
            Some(()) = self.close.recv() => StopSignal::CtrlClose,
            Some(()) = self.shutdown.recv() => StopSignal::CtrlShutdown,
            else => std::future::pending().await,
        };
        received
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names the shutdown log line carries. External tests depend on them.
    #[test]
    fn every_signal_names_itself_as_the_os_does() {
        #[cfg(unix)]
        {
            assert_eq!(StopSignal::Terminate.as_str(), "SIGTERM");
            assert_eq!(StopSignal::Interrupt.as_str(), "SIGINT");
        }
        #[cfg(windows)]
        {
            assert_eq!(StopSignal::CtrlC.as_str(), "CTRL_C");
            assert_eq!(StopSignal::CtrlBreak.as_str(), "CTRL_BREAK");
            assert_eq!(StopSignal::CtrlClose.as_str(), "CTRL_CLOSE");
            assert_eq!(StopSignal::CtrlShutdown.as_str(), "CTRL_SHUTDOWN");
        }
    }

    /// Installing registers every listener without consuming a signal.
    #[tokio::test]
    async fn every_listener_installs() {
        StopSignals::install().expect("the OS registers every stop listener");
    }

    /// A signal raised after `install` is queued and read back by `recv`,
    /// instead of taking the platform's default action (ending the process).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_signal_raised_after_install_is_received() {
        let mut signals = StopSignals::install().expect("install");
        rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::TERM)
            .expect("raise SIGTERM");
        let received = tokio::time::timeout(std::time::Duration::from_secs(5), signals.recv())
            .await
            .expect("the queued SIGTERM is read");
        assert_eq!(received, StopSignal::Terminate);
    }
}
