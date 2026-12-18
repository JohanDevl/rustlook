//! One Rustlook per data folder. A second start hands over to the one that runs, which shows
//! its window, and ends.
//!
//! A lock on a file of the data folder says who runs: the OS lets go of it when the process
//! ends, however it ends. The question to the one that runs goes through a Unix socket in
//! the data folder, or a named pipe on Windows, which other users cannot write to.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

use crate::shell::Request;

const LOCK_FILE: &str = "instance.lock";
const SHOW: &[u8; 4] = b"show";
const DONE: &[u8; 4] = b"done";

/// How long one question may take.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a second start waits for an instance that does not answer: it may be starting,
/// or closing its browser on its way out.
const PATIENCE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(100);

/// The outcome of a start.
pub enum Claim {
    /// Nobody else runs: this process is the one.
    First(Instance),
    /// The one that runs shows its window.
    HandedOver,
}

/// The right to be the only one, held until the process ends.
pub struct Instance {
    _lock: Option<File>,
    listener: Option<JoinHandle<()>>,
}

impl Instance {
    /// No later start is answered any more: it waits for this process to end and takes over.
    /// For the moment the app quits.
    pub fn stop_listening(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.abort();
        }
    }
}

/// Makes this process the only one on `folder`, or asks the one that runs to show itself.
/// The requests of later starts go to `requests`.
///
/// What goes wrong here never keeps the app from starting: it then runs as if it were alone,
/// and the browser profile has a lock of its own.
pub fn claim(folder: &Path, runtime: &Runtime, requests: UnboundedSender<Request>) -> Claim {
    claim_within(folder, runtime, requests, PATIENCE)
}

fn claim_within(
    folder: &Path,
    runtime: &Runtime,
    requests: UnboundedSender<Request>,
    patience: Duration,
) -> Claim {
    let alone = |lock| {
        Claim::First(Instance {
            _lock: lock,
            listener: None,
        })
    };
    let lock = match open_lock(folder) {
        Ok(lock) => lock,
        Err(error) => {
            tracing::warn!(%error, "a second start will not be noticed");
            return alone(None);
        }
    };
    let started = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => {
                tracing::warn!(%error, "a second start will not be noticed");
                return alone(None);
            }
        }
        if runtime.block_on(ask_to_show(folder)) {
            return Claim::HandedOver;
        }
        if started.elapsed() >= patience {
            tracing::warn!("another Rustlook runs and does not answer");
            return alone(None);
        }
        std::thread::sleep(RETRY);
    }
    let _runtime = runtime.enter();
    match platform::Listener::bind(folder) {
        Ok(listener) => Claim::First(Instance {
            _lock: Some(lock),
            listener: Some(runtime.spawn(listen(listener, requests))),
        }),
        Err(error) => {
            tracing::warn!(%error, "a second start will not be answered");
            alone(Some(lock))
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stop_listening();
    }
}

fn open_lock(folder: &Path) -> io::Result<File> {
    std::fs::create_dir_all(folder)?;
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK_FILE))
}

async fn listen(mut listener: platform::Listener, requests: UnboundedSender<Request>) {
    loop {
        match listener.accept().await {
            Ok(connection) => {
                // One at a time, each within its time: nobody holds up the others for long.
                let answer = tokio::time::timeout(ANSWER_TIMEOUT, answer(connection, &requests));
                if let Ok(Err(error)) = answer.await {
                    tracing::debug!(%error, "a second start went away");
                }
            }
            Err(error) => {
                tracing::debug!(%error, "a second start could not be heard");
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

async fn answer(
    mut connection: impl AsyncRead + AsyncWrite + Unpin,
    requests: &UnboundedSender<Request>,
) -> io::Result<()> {
    let mut question = [0; SHOW.len()];
    connection.read_exact(&mut question).await?;
    if &question != SHOW || requests.send(Request::Show).is_err() {
        return Ok(());
    }
    connection.write_all(DONE).await?;
    // A named pipe loses what was not read when it closes: the other side closes first.
    _ = connection.read(&mut question).await;
    Ok(())
}

/// Whether the instance that runs answered that it shows its window.
async fn ask_to_show(folder: &Path) -> bool {
    let ask = async {
        let mut connection = platform::connect(folder).await?;
        connection.write_all(SHOW).await?;
        let mut reply = [0; DONE.len()];
        connection.read_exact(&mut reply).await?;
        io::Result::Ok(&reply == DONE)
    };
    matches!(
        tokio::time::timeout(ANSWER_TIMEOUT, ask).await,
        Ok(Ok(true))
    )
}

#[cfg(unix)]
mod platform {
    use std::io;
    use std::path::{Path, PathBuf};

    use tokio::net::{UnixListener, UnixStream};

    fn address(folder: &Path) -> PathBuf {
        folder.join("instance.sock")
    }

    pub struct Listener(UnixListener);

    impl Listener {
        /// To be called with the lock held: a socket found there is one of a past run.
        pub fn bind(folder: &Path) -> io::Result<Listener> {
            let address = address(folder);
            match std::fs::remove_file(&address) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            UnixListener::bind(address).map(Listener)
        }

        pub async fn accept(&mut self) -> io::Result<UnixStream> {
            Ok(self.0.accept().await?.0)
        }
    }

    pub async fn connect(folder: &Path) -> io::Result<UnixStream> {
        UnixStream::connect(address(folder)).await
    }
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::path::Path;

    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    /// The longest name of a pipe is 256 characters, with its prefix.
    const LONGEST: usize = 200;

    /// Named after the folder, whose path holds the name of the user.
    fn address(folder: &Path) -> String {
        let name: Vec<char> = folder
            .to_string_lossy()
            .chars()
            .map(|character| {
                if character.is_alphanumeric() {
                    character
                } else {
                    '-'
                }
            })
            .collect();
        let end: String = name[name.len().saturating_sub(LONGEST)..].iter().collect();
        format!(r"\\.\pipe\rustlook-{end}")
    }

    pub struct Listener {
        address: String,
        /// The end of the pipe the next start connects to.
        next: NamedPipeServer,
    }

    impl Listener {
        pub fn bind(folder: &Path) -> io::Result<Listener> {
            let address = address(folder);
            let next = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&address)?;
            Ok(Listener { address, next })
        }

        pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            self.next.connect().await?;
            // The next end exists before this one is used, so that the name never goes away.
            let next = ServerOptions::new().create(&self.address)?;
            Ok(std::mem::replace(&mut self.next, next))
        }
    }

    pub async fn connect(folder: &Path) -> io::Result<NamedPipeClient> {
        ClientOptions::new().open(address(folder))
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;

    /// Short: the tests that wait for it want the app to start in the end.
    const SHORT: Duration = Duration::from_millis(300);

    struct Started {
        claim: Claim,
        requests: UnboundedReceiver<Request>,
    }

    fn start(folder: &Path, runtime: &Runtime, patience: Duration) -> Started {
        let (sender, requests) = unbounded_channel();
        Started {
            claim: claim_within(folder, runtime, sender, patience),
            requests,
        }
    }

    fn runtime() -> Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    /// A folder with a short path: that of a Unix socket may not be long.
    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_second_start_hands_over_to_the_first_one_every_time() {
        let (folder, runtime) = (folder(), runtime());
        let mut first = start(folder.path(), &runtime, PATIENCE);
        assert!(matches!(first.claim, Claim::First(_)));
        assert!(first.requests.try_recv().is_err(), "nobody asked yet");
        for _ in 0..3 {
            let later = start(folder.path(), &runtime, PATIENCE);
            assert!(matches!(later.claim, Claim::HandedOver));
            assert_eq!(first.requests.try_recv(), Ok(Request::Show));
        }
    }

    #[test]
    fn another_data_folder_is_another_app() {
        let (one, other, runtime) = (folder(), folder(), runtime());
        let first = start(one.path(), &runtime, PATIENCE);
        let second = start(other.path(), &runtime, PATIENCE);
        assert!(matches!(first.claim, Claim::First(_)));
        assert!(matches!(second.claim, Claim::First(_)));
    }

    #[test]
    fn a_start_takes_over_what_a_past_run_left() {
        let (folder, runtime) = (folder(), runtime());
        // The files stay behind, the lock does not.
        drop(open_lock(folder.path()).unwrap());
        #[cfg(unix)]
        drop(std::os::unix::net::UnixListener::bind(folder.path().join("instance.sock")).unwrap());
        let mut next = start(folder.path(), &runtime, PATIENCE);
        assert!(matches!(next.claim, Claim::First(_)));
        let later = start(folder.path(), &runtime, PATIENCE);
        assert!(matches!(later.claim, Claim::HandedOver));
        assert_eq!(next.requests.try_recv(), Ok(Request::Show));
    }

    #[test]
    fn a_start_while_the_first_one_quits_waits_for_its_end() {
        let (folder, runtime) = (folder(), runtime());
        let Claim::First(mut first) = start(folder.path(), &runtime, PATIENCE).claim else {
            panic!("the first start is the only one");
        };
        first.stop_listening();
        let quitting = std::thread::spawn(move || {
            std::thread::sleep(SHORT);
            drop(first);
        });
        let next = start(folder.path(), &runtime, PATIENCE);
        assert!(matches!(next.claim, Claim::First(_)), "not lost");
        quitting.join().unwrap();
    }

    #[test]
    fn an_instance_that_never_answers_does_not_keep_the_app_from_starting() {
        let (folder, runtime) = (folder(), runtime());
        let lock = open_lock(folder.path()).unwrap();
        lock.try_lock().unwrap();
        let next = start(folder.path(), &runtime, SHORT);
        assert!(matches!(next.claim, Claim::First(_)));
    }

    #[test]
    fn a_folder_that_cannot_be_used_does_not_keep_the_app_from_starting() {
        let (folder, runtime) = (folder(), runtime());
        let file = folder.path().join("file");
        std::fs::write(&file, "").unwrap();
        let start = start(&file, &runtime, SHORT);
        assert!(matches!(start.claim, Claim::First(_)));
    }
}
