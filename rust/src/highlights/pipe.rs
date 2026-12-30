use super::{Client, Status, Update};
use std::{
    io::{self, ErrorKind, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile,
        WriteFile,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED},
        Pipes::*,
    },
};

const NAME: &str = r"\\.\pipe\NvMessageBusBroadcast";
const MAX_FRAME: usize = 4 * 1024 * 1024;

// Only used if CreateSDKInstance didn't supply a recognizable game name.
// Check the connecting PID's image name without opening the game's process.
pub(super) fn hunt_executable(pid: u32) -> bool {
    // SAFETY: The snapshot handle has a single owner and dwSize describes
    // the writable buffer used for both enumeration calls.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return false;
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while ok != 0 {
            if entry.th32ProcessID == pid {
                let name = entry
                    .szExeFile
                    .split(|c| *c == 0)
                    .next()
                    .unwrap_or_default();
                let name = String::from_utf16_lossy(name);
                return name.eq_ignore_ascii_case("HuntGame.exe")
                    || name.eq_ignore_ascii_case("Hunt.exe");
            }
            ok = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
    }
    false
}

pub fn listen(consume: impl FnOnce(Receiver<Update>)) {
    listen_on(NAME, consume);
}

fn listen_on(name: &str, consume: impl FnOnce(Receiver<Update>)) {
    struct Shutdown<'a>(&'a AtomicBool, thread::Thread);
    impl Drop for Shutdown<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
            self.1.unpark();
        }
    }
    let stop = AtomicBool::new(false);
    let (tx, rx) = mpsc::sync_channel(128);
    thread::scope(|scope| {
        let worker = scope.spawn(|| run(name, &stop, tx));
        let _shutdown = Shutdown(&stop, worker.thread().clone());
        consume(rx); // Drops the receiver before waiting for a blocked sender.
    });
}

fn run(name: &str, stop: &AtomicBool, tx: SyncSender<Update>) {
    let mut state: Option<Status> = None;
    let mut send = |update| {
        if let Update::State(status) = update {
            // Keep the last failure visible after an immediate disconnect.
            // The next JOIN or any successful transition replaces the warning.
            if state == Some(status)
                || (status == Status::Waiting && state.is_some_and(Status::diagnostic))
            {
                return Ok(());
            }
            state = Some(status);
        }
        tx.send(update)
            .map_err(|_| io::Error::from(ErrorKind::BrokenPipe))
    };
    while !stop.load(Ordering::Relaxed) {
        let mut pipe = match Pipe::bind(name, stop) {
            Ok(pipe) => pipe,
            Err(e) => {
                let status = match e.raw_os_error().map(|code| code as u32) {
                    Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY) => Status::Busy,
                    _ => Status::Unavailable,
                };
                if send(Update::State(status)).is_err() {
                    break;
                }
                thread::park_timeout(Duration::from_secs(5));
                continue;
            }
        };
        if send(Update::State(Status::Waiting)).is_err() {
            return;
        }
        while !stop.load(Ordering::Relaxed) {
            let Ok(pid) = pipe.connect() else { break };
            let result = pipe.serve(pid, &mut send);
            // SAFETY: all outstanding operations have finished on this handle.
            unsafe {
                DisconnectNamedPipe(pipe.handle.as_raw_handle());
            }
            let status = match result.err().map(|e| e.kind()) {
                Some(ErrorKind::InvalidData) => Status::Unsupported,
                Some(ErrorKind::Unsupported) => Status::Encrypted,
                _ => Status::Waiting,
            };
            if send(Update::State(status)).is_err() {
                return;
            }
        }
    }
}

struct Pipe<'a> {
    handle: OwnedHandle,
    stop: &'a AtomicBool,
    deadline: Option<Instant>,
}

impl<'a> Pipe<'a> {
    fn bind(name: &str, stop: &'a AtomicBool) -> io::Result<Self> {
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the path is terminated. Never attach to another server's
        // pipe or accept clients from a different machine.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                0,
                null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            // SAFETY: the newly created handle has one owner.
            handle: unsafe { OwnedHandle::from_raw_handle(handle) },
            stop,
            deadline: None,
        })
    }

    // One outstanding operation per handle. The handle itself is the wait
    // object. The timeout checks shutdown and incomplete frames.
    fn io(&self, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ErrorKind::TimedOut.into());
        }
        let h = self.handle.as_raw_handle();
        let mut ov = OVERLAPPED::default();
        let operation = &raw mut ov;
        let mut n = 0;
        if start(h, operation) == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(e);
            }
        }
        // SAFETY: h, ov and the caller's buffer stay alive through completion,
        // including the race where the I/O finishes during cancellation.
        unsafe {
            loop {
                if GetOverlappedResultEx(h, operation, &mut n, 100, 0) != 0 {
                    return Ok(n as usize);
                }
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(WAIT_TIMEOUT as i32) {
                    return Err(e);
                }
                if self.stop.load(Ordering::Relaxed)
                    || self.deadline.is_some_and(|d| Instant::now() >= d)
                {
                    CancelIoEx(h, operation);
                    GetOverlappedResult(h, operation, &mut n, 1);
                    return Err(ErrorKind::TimedOut.into());
                }
            }
        }
    }

    fn connect(&mut self) -> io::Result<u32> {
        self.deadline = None;
        // SAFETY: io waits for the operation to finish before returning.
        if let Err(e) = self.io(|h, ov| unsafe { ConnectNamedPipe(h, ov) })
            && e.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32)
        {
            return Err(e);
        }
        let mut pid = 0;
        // SAFETY: a live server handle and writable process ID.
        if unsafe { GetNamedPipeClientProcessId(self.handle.as_raw_handle(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }

    fn serve(
        &mut self,
        pid: u32,
        send: &mut impl FnMut(Update) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut client = Client {
            pid,
            ..Client::default()
        };
        let mut frame = Vec::new();
        let mut handshake = Instant::now() + Duration::from_secs(10);
        loop {
            self.deadline = client.status.initializing().then_some(handshake);
            let mut header = [0; 4];
            let n = self.read(&mut header)?;
            if n == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            // A quiet match can be arbitrarily long. Once the first byte
            // arrives, bound how long the rest of the frame can take.
            self.deadline = Some(Instant::now() + Duration::from_secs(10));
            self.read_exact(&mut header[n..])?;
            let len = u32::from_be_bytes(header) as usize;
            if !(1..=MAX_FRAME).contains(&len) {
                return Err(ErrorKind::InvalidData.into());
            }
            frame.resize(len, 0);
            self.read_exact(&mut frame)?;
            let previous = client.status;
            let output = client.handle(&frame)?;
            if let Some(issue) = output.issue {
                send(Update::State(issue))?;
            } else if client.status != previous || output.event.is_some() {
                if client.status == Status::Waiting {
                    handshake = Instant::now() + Duration::from_secs(10);
                }
                send(Update::State(client.status))?;
            }
            if let Some(event) = output.event {
                send(Update::Combat(event))?;
            }
            for msg in output.frames {
                self.write_all(&(msg.0.len() as u32).to_be_bytes())?;
                self.write_all(&msg.0)?;
            }
        }
    }
}

impl Read for Pipe<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // SAFETY: io completes the read while the slice is exclusively borrowed.
        self.io(|h, ov| unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, null_mut(), ov) })
    }
}

impl Write for Pipe<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // SAFETY: io completes the write before releasing the slice.
        self.io(|h, ov| unsafe { WriteFile(h, buf.as_ptr(), buf.len() as u32, null_mut(), ov) })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game_log::Event, highlights::wire::Msg};
    use std::{fs::OpenOptions, process};

    fn next(rx: &Receiver<Update>) -> Update {
        rx.recv_timeout(Duration::from_secs(3)).unwrap()
    }

    #[test]
    fn exclusive_pipe_recovers_from_bad_length_and_stops_mid_read() {
        let name = format!(r"\\.\pipe\HuntStatsTest_{}", process::id());
        let open = || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(&name)
                .unwrap()
        };
        let mut stalled = None;
        listen_on(&name, |rx| {
            assert_eq!(next(&rx), Update::State(Status::Waiting));
            listen_on(&name, |other| {
                assert_eq!(next(&other), Update::State(Status::Busy))
            });
            open().write_all(&u32::MAX.to_be_bytes()).unwrap();
            assert_eq!(next(&rx), Update::State(Status::Unsupported));

            // Exercise the Windows transport with a split JOIN header and two
            // different kills plus a replay. Keep replies below the pipe buffer.
            let mut peer = open();
            let mut send = |msg: Msg| {
                let len = (msg.0.len() as u32).to_be_bytes();
                peer.write_all(&len[..1]).unwrap();
                peer.write_all(&len[1..]).unwrap();
                peer.write_all(&msg.0).unwrap();
            };
            send(
                Msg::default()
                    .put(1, "join")
                    .put(2, "test")
                    .put(3, "sdk")
                    .num(5, 1),
            );
            let mut call = |id: &str, n, arg: Msg| {
                let req = Msg::default().num(1, 1).num(2, 0).num(5, 1).put(n, arg);
                let generic = Msg::default().num(1, 1).put(2, Msg::default().put(1, req));
                send(Msg::default().put(1, id).put(20, generic));
            };
            call(
                "create",
                19,
                Msg::default()
                    .put(1, "test")
                    .num(2, process::id().into())
                    .put(3, "HuntGame.exe"),
            );
            call(
                "configure",
                16,
                Msg::default()
                    .put(3, Msg::default().put(1, "HUNTER_KILLED"))
                    .put(3, Msg::default().put(1, "PLAYER_DOWNED")),
            );
            call("group", 11, Msg::default().put(1, "g"));
            for id in ["1", "2", "2"] {
                call(id, 14, Msg::default().put(2, "g").put(3, "HUNTER_KILLED"));
            }
            call("3", 14, Msg::default().put(2, "g").put(3, "PLAYER_DOWNED"));
            assert_eq!(next(&rx), Update::State(Status::Joined));
            assert_eq!(next(&rx), Update::State(Status::Connected));
            assert_eq!(next(&rx), Update::State(Status::Ready));
            assert_eq!(next(&rx), Update::State(Status::InGroup));
            assert_eq!(next(&rx), Update::State(Status::Live));
            assert_eq!(next(&rx), Update::Combat(Event::Kill));
            assert_eq!(next(&rx), Update::Combat(Event::Kill));
            assert_eq!(next(&rx), Update::Combat(Event::Death));
            peer.write_all(&[0, 0]).unwrap();
            stalled = Some(peer);
        });
        drop(stalled);
        // A stopped listener releases its name even with no further connects.
        listen_on(&name, |rx| {
            assert_eq!(next(&rx), Update::State(Status::Waiting))
        });
    }
}
