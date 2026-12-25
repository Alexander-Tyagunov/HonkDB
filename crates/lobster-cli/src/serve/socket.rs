//! A Unix socket in a private folder. Only programs of the same user of this computer can reach it,
//! and a client can check who the server is before it sends its token. A port has neither.

/// The name of the server in a request over the socket.
pub const HOST: &str = "lobster.sock";

#[cfg(all(unix, test))]
pub use on_unix::check_folder;
#[cfg(unix)]
pub use on_unix::{Socket, Stream};

#[cfg(unix)]
mod on_unix {
    use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
    use std::io::{self, ErrorKind};
    use std::os::unix::fs::{
        DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt,
    };
    use std::path::{Path, PathBuf};
    use std::task::{Context, Poll};

    use anyhow::{Context as _, Result, bail};
    use rustix::fs::OFlags;
    use rustix::process::geteuid;
    use tokio::net::UnixListener;

    use crate::log;

    pub type Stream = tokio::net::UnixStream;

    /// macOS has the smallest limit, 104 bytes with the zero at the end.
    const MAX_PATH: usize = 103;

    pub struct Socket {
        listener: UnixListener,
        path: PathBuf,
        /// The file that this server made: its disk and its number there.
        file: (u64, u64),
        /// The user of the server. Nobody else gets an answer.
        pub user: u32,
        /// It is free only when the server is gone, also after a crash. It is the last field, so the
        /// listener ends before it.
        _lock: Lock,
    }

    /// A program that the process starts at this moment has a copy of the open file for a short time.
    /// So the end gives the lock back, and does not only close the file.
    struct Lock(File);

    impl Drop for Lock {
        fn drop(&mut self) {
            // After an error, the close gives the lock back.
            let _ = self.0.unlock();
        }
    }

    impl Socket {
        /// Makes `lobster.sock` in the folder `dir`. The caller has the lock of the database already.
        pub async fn new(dir: &Path) -> Result<Self> {
            // Without a slash at the end, the system looks at a link itself and not at its target.
            let dir: PathBuf = dir.components().collect();
            let path = dir.join(super::HOST);
            if path.as_os_str().len() > MAX_PATH {
                bail!(
                    "{} is too long for a socket: use a folder with a shorter path, at most \
                     {MAX_PATH} bytes with the name of the socket",
                    path.display()
                );
            }
            match DirBuilder::new().mode(0o700).create(&dir) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                    return Err(error).with_context(|| format!("cannot make {}", dir.display()));
                }
                _ => {}
            }
            let user = geteuid().as_raw();
            check_folder(&dir, user)?;
            let lock = lock(&dir)?;
            remove_old(&path, user).await?;
            let listener = UnixListener::bind(&path)
                .with_context(|| format!("cannot listen on {}", path.display()))?;
            let made = fs::symlink_metadata(&path)?;
            let file = (made.dev(), made.ino());
            let socket = Self { listener, path, file, user, _lock: lock };
            fs::set_permissions(&socket.path, Permissions::from_mode(0o600))?;
            Ok(socket)
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        /// What a program has that the process starts at this moment.
        #[cfg(test)]
        pub fn copy_of_lock(&self) -> io::Result<File> {
            self._lock.0.try_clone()
        }

        pub fn poll_accept(&self, context: &mut Context<'_>) -> Poll<io::Result<Stream>> {
            loop {
                let Poll::Ready(accepted) = self.listener.poll_accept(context) else {
                    return Poll::Pending;
                };
                let stream = accepted?.0;
                // The folder keeps other users out. This also refuses them when somebody opened it.
                if stream.peer_cred().is_ok_and(|other| other.uid() == self.user) {
                    return Poll::Ready(Ok(stream));
                }
                log::line(&serde_json::json!({ "event": "another user on the socket" }));
            }
        }
    }

    impl Drop for Socket {
        fn drop(&mut self) {
            // A new file can get the number of a removed one.
            let ours = |file: &fs::Metadata| {
                file.file_type().is_socket() && (file.dev(), file.ino()) == self.file
            };
            if fs::symlink_metadata(&self.path).is_ok_and(|file| ours(&file)) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }

    /// `user` is another one in a test.
    pub fn check_folder(dir: &Path, user: u32) -> Result<()> {
        let found =
            fs::symlink_metadata(dir).with_context(|| format!("cannot read {}", dir.display()))?;
        let dir = dir.display();
        if !found.is_dir() {
            bail!("{dir} is not a folder. A link to one does not work here");
        }
        if found.uid() != user {
            bail!("{dir} belongs to another user: use a folder of the user that runs the server");
        }
        if found.mode() & 0o077 != 0 {
            bail!("other users can open {dir}: use a new folder, or run chmod 700 {dir}");
        }
        Ok(())
    }

    /// Two servers that start at the same time would both remove an old socket, and one of them
    /// would remove the new one of the other.
    fn lock(dir: &Path) -> Result<Lock> {
        let path = dir.join("lobster.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(OFlags::NOFOLLOW.bits() as i32)
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Lock(file)),
            Err(TryLockError::WouldBlock) => bail!("another server uses {}", dir.display()),
            Err(TryLockError::Error(error)) => {
                Err(error).with_context(|| format!("cannot lock {}", path.display()))
            }
        }
    }

    /// A server that crashed leaves its socket. Nothing else is removed.
    async fn remove_old(path: &Path, user: u32) -> Result<()> {
        let shown = path.display();
        let found = match fs::symlink_metadata(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            found => found.with_context(|| format!("cannot read {shown}"))?,
        };
        if !found.file_type().is_socket() || found.uid() != user {
            bail!("{shown} is not a socket of this server: move it away, or use another folder");
        }
        match Stream::connect(path).await {
            Ok(_) => bail!("another program answers on {shown}"),
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                fs::remove_file(path).with_context(|| format!("cannot remove {shown}"))
            }
            Err(error) => Err(error).with_context(|| format!("cannot look at {shown}")),
        }
    }
}

#[cfg(not(unix))]
pub struct Socket;

#[cfg(not(unix))]
pub type Stream = tokio::net::TcpStream;

#[cfg(not(unix))]
#[allow(clippy::unused_async, clippy::unused_self, reason = "the other system needs them")]
impl Socket {
    pub async fn new(_: &std::path::Path) -> anyhow::Result<Self> {
        anyhow::bail!("--socket works only on Linux and macOS")
    }

    pub fn path(&self) -> &std::path::Path {
        std::path::Path::new(HOST)
    }

    pub fn poll_accept(
        &self,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<Stream>> {
        std::task::Poll::Pending
    }
}
