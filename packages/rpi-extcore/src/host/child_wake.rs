//! Process-scoped exit notification. A plugin can be unloaded, so never install
//! a process-wide SIGCHLD handler. Neither descriptor consumes the exit status.
use std::{io, os::unix::net::UnixStream};

#[cfg(target_os = "macos")]
use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;

pub(super) struct Wake {
    stop: UnixStream,
    #[cfg(target_os = "linux")]
    process: OwnedFd,
    #[cfg(target_os = "macos")]
    queue: Kqueue,
}

impl Wake {
    pub(super) fn new(child: &std::process::Child) -> io::Result<(UnixStream, Self)> {
        let (sender, stop) = UnixStream::pair()?;
        #[cfg(target_os = "linux")]
        {
            use rustix::process::{pidfd_open, Pid, PidfdFlags};
            let process = pidfd_open(Pid::from_child(child), PidfdFlags::empty())?;
            Ok((sender, Self { stop, process }))
        }
        #[cfg(target_os = "macos")]
        {
            use nix::fcntl::{fcntl, FcntlArg, FdFlag};
            use std::os::fd::{AsFd, AsRawFd};
            let queue = Kqueue::new()?;
            fcntl(
                queue.as_fd().as_raw_fd(),
                FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC),
            )?;
            let changes = [
                KEvent::new(
                    child.id() as usize,
                    EventFilter::EVFILT_PROC,
                    EventFlag::EV_ADD | EventFlag::EV_ONESHOT,
                    FilterFlag::NOTE_EXIT,
                    0,
                    0,
                ),
                KEvent::new(
                    stop.as_raw_fd() as usize,
                    EventFilter::EVFILT_READ,
                    EventFlag::EV_ADD,
                    FilterFlag::empty(),
                    0,
                    0,
                ),
            ];
            queue.kevent(&changes, &mut [], None)?;
            Ok((sender, Self { stop, queue }))
        }
    }

    // Distinguish an actual notification from the periodic safety check.
    pub(super) fn wait(&self) -> io::Result<bool> {
        #[cfg(target_os = "linux")]
        {
            use rustix::event::{poll, PollFd, PollFlags, Timespec};
            let mut fds = [
                PollFd::new(&self.process, PollFlags::IN),
                PollFd::new(&self.stop, PollFlags::IN),
            ];
            Ok(poll(
                &mut fds,
                Some(&Timespec {
                    tv_sec: 1,
                    tv_nsec: 0,
                }),
            )? != 0)
        }
        #[cfg(target_os = "macos")]
        {
            use std::os::fd::AsRawFd;
            let mut events = [KEvent::new(
                self.stop.as_raw_fd() as usize,
                EventFilter::EVFILT_READ,
                EventFlag::empty(),
                FilterFlag::empty(),
                0,
                0,
            )];
            let timeout = nix::libc::timespec {
                tv_sec: 1,
                tv_nsec: 0,
            };
            Ok(self.queue.kevent(&[], &mut events, Some(timeout))? != 0)
        }
    }
}
