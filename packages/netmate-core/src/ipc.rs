//! Local IPC transport used by the desktop UI and the background agent.
//!
//! Wire format: a 4-byte big-endian length followed by that many UTF-8 JSON
//! bytes. The length is capped by [`MAX_FRAME`] before allocation, so a corrupt
//! or malicious peer cannot request an arbitrary buffer.
//!
//! Unix uses a Unix-domain socket with mode 0600 and checks the peer UID.
//! Windows uses a named pipe whose DACL grants access only to the current owner
//! and SYSTEM. Both transports are local-only; there is no TCP fallback.

use crate::{
    protocol::*,
    store::{data_dir, private_dir},
};
use anyhow::{Result, bail};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Reads one length-prefixed JSON frame.
///
/// The size check happens before `vec![0; n]`, which is the important ordering
/// for untrusted input.
pub async fn read_frame<T: serde::de::DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<T> {
    let n = stream.read_u32().await? as usize;
    if n == 0 || n > MAX_FRAME {
        bail!("IPC frame size invalid")
    }
    let mut bytes = vec![0; n];
    stream.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(Into::into)
}

/// Serializes and writes one frame, flushing immediately so a request cannot sit
/// in a userspace buffer while the peer waits for it.
pub async fn write_frame<T: serde::Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    value: &T,
) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_FRAME {
        bail!("IPC response too large")
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
#[cfg(windows)]
pub type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

/// Stable endpoint derived from the per-user data directory.
///
/// On Windows the pipe name includes a hash of the directory, so two profiles
/// or test directories do not share a server.
pub fn endpoint() -> Result<String> {
    #[cfg(unix)]
    {
        Ok(data_dir()?.join("agent.sock").to_string_lossy().into())
    }
    #[cfg(windows)]
    {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(data_dir()?.to_string_lossy().as_bytes());
        Ok(format!(r"\\.\pipe\NetMateNative-{:x}", hash)[..60].to_string())
    }
}

/// Connects to the running agent, retrying briefly while a Windows pipe
/// instance is between accepts. A missing agent fails fast so the UI can start
/// it instead of hanging on a non-existent server.
pub async fn connect() -> Result<Stream> {
    #[cfg(unix)]
    {
        Ok(Stream::connect(endpoint()?).await?)
    }
    #[cfg(windows)]
    {
        // Every server instance may be serving another client; Windows reports that as busy.
        // Between one accept and the next instance there may also briefly be none.
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
        let name = endpoint()?;
        let started = tokio::time::Instant::now();
        loop {
            match tokio::net::windows::named_pipe::ClientOptions::new().open(&name) {
                Ok(client) => return Ok(client),
                Err(error) => {
                    let waited = started.elapsed();
                    let retry = match error.raw_os_error() {
                        Some(code) if code == ERROR_PIPE_BUSY.0 as i32 => {
                            waited < std::time::Duration::from_secs(2)
                        }
                        // A missing agent must still fail fast so the UI can start it.
                        Some(code) if code == ERROR_FILE_NOT_FOUND.0 as i32 => {
                            waited < std::time::Duration::from_millis(200)
                        }
                        _ => false,
                    };
                    if !retry {
                        return Err(error.into());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await
                }
            }
        }
    }
}

/// Sends one command and returns its result.
///
/// A protocol-version mismatch is an error, not a compatibility negotiation:
/// both binaries are shipped together and must agree on the snapshot schema.
pub async fn request(command: Command) -> Result<serde_json::Value> {
    let mut stream = connect().await?;
    write_frame(&mut stream, &Request::new(command)).await?;
    let response: Response = read_frame(&mut stream).await?;
    if response.version != VERSION {
        bail!("后台协议版本不一致")
    }
    if let Some(error) = response.error {
        bail!("{error}")
    }
    response
        .result
        .ok_or_else(|| anyhow::anyhow!("后台响应为空"))
}

/// Single-instance Unix listener.
///
/// The lock file is held for the lifetime of the process. The socket is removed
/// on drop, but a stale socket from a crashed process is also removed before
/// binding, after the lock proves no live agent owns it.
#[cfg(unix)]
pub struct Listener {
    listener: tokio::net::UnixListener,
    _lock: std::fs::File,
    path: std::path::PathBuf,
}
#[cfg(unix)]
impl Listener {
    pub fn bind() -> Result<Self> {
        use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
        let dir = data_dir()?;
        private_dir(&dir)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("agent.lock"))?;
        // LOCK_NB makes a second agent exit immediately instead of queueing
        // behind the first one. The lock is the authority; the socket path alone
        // is not, because a crashed agent can leave a stale file behind.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            bail!("NetMate 后台已运行")
        }
        let path = dir.join("agent.sock");
        if path.exists() {
            std::fs::remove_file(&path)?
        }
        let listener = tokio::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            listener,
            _lock: lock,
            path,
        })
    }
    pub async fn accept(&self) -> Result<tokio::net::UnixStream> {
        let (stream, _) = self.listener.accept().await?;
        // File permissions are not enough on every Unix; explicitly compare the
        // effective UID of the peer before serving any command.
        if stream.peer_cred()?.uid() != unsafe { libc::geteuid() } {
            bail!("IPC peer is not current user")
        }
        Ok(stream)
    }
}
#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Single-instance Windows named-pipe listener.
///
/// Windows requires the next pipe instance to exist before the current client
/// disconnects, otherwise a new client can see `ERROR_PIPE_BUSY` or
/// `ERROR_FILE_NOT_FOUND`. `next` intentionally holds one spare instance.
#[cfg(windows)]
pub struct Listener {
    next: std::sync::Mutex<Option<tokio::net::windows::named_pipe::NamedPipeServer>>,
}
#[cfg(windows)]
impl Listener {
    pub fn bind() -> Result<Self> {
        let _ = data_dir().and_then(|d| private_dir(&d));
        Ok(Self {
            next: std::sync::Mutex::new(Some(pipe(true)?)),
        })
    }
    pub async fn accept(&self) -> Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        // A failed connect or instance creation leaves `next` empty; recreate it
        // here instead of failing every later accept. Only one instance listens
        // at a time, so no client can attach to an instance nobody is waiting on.
        let taken = self.next.lock().unwrap().take();
        let server = match taken {
            Some(server) => server,
            None => pipe(false)?,
        };
        server.connect().await?;
        *self.next.lock().unwrap() = pipe(false).ok();
        Ok(server)
    }
}

/// Creates a pipe instance with an explicit DACL.
#[cfg(windows)]
fn pipe(first: bool) -> Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use windows::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
    };
    // Owner Rights (OW) and SYSTEM (SY) only. This excludes the Everyone and
    // anonymous access that the default named-pipe DACL would otherwise allow.
    let sddl: Vec<u16> = "D:P(A;;GA;;;OW)(A;;GA;;;SY)\0".encode_utf16().collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows::core::PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let result = tokio::net::windows::named_pipe::ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                endpoint()?,
                (&sa as *const SECURITY_ATTRIBUTES).cast_mut().cast(),
            );
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sd.0)));
        Ok(result?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn oversized_frame_is_rejected_before_allocation() {
        let (mut a, mut b) = tokio::io::duplex(16);
        a.write_u32((MAX_FRAME + 1) as u32).await.unwrap();
        assert!(read_frame::<Request>(&mut b).await.is_err());
    }
}
