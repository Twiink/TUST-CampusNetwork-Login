//! 桌面界面与后台代理之间的本地 IPC 传输层。
//!
//! 线格式：4 字节大端长度，后跟该长度的 UTF-8 JSON。读取长度后先检查
//! [`MAX_FRAME`]，再分配缓冲区，因此损坏或恶意的对端无法要求任意大小内存。
//!
//! Unix 使用权限 `0600` 的 Unix domain socket，并显式校验对端 UID；Windows
//! 使用 DACL 仅允许当前用户和 SYSTEM 的命名管道。两端都只支持本机通信，
//! 不提供 TCP 回退，避免把控制接口暴露到网络。

use crate::{
    protocol::*,
    store::{data_dir, private_dir},
};
use anyhow::{Result, bail};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// 读取一个长度前缀 JSON 帧。
///
/// 必须先检查长度再执行 `vec![0; n]`；顺序反过来，攻击者只需发送一个超大
/// 长度值就能让进程尝试分配巨量内存。长度为 0 也视为非法，避免空帧混淆。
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

/// 序列化并写入一个帧，并立即 flush。
///
/// 不 flush 时请求可能停留在用户态缓冲区，而对端已经在等待数据，表现为
/// 双方互相等待。响应过大则在写长度头之前直接拒绝。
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

/// 由当前用户数据目录派生出的稳定连接端点。
///
/// Unix 使用数据目录下的 `agent.sock`；Windows 的管道名包含目录路径的
/// SHA-256 摘要，因此不同配置目录或测试目录不会误连到同一个后台。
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

/// 连接正在运行的后台代理。
///
/// Windows 命名管道在一个实例刚被占用、下一个实例尚未创建时可能短暂返回
/// `ERROR_PIPE_BUSY`，因此这里做短时间重试；但“管道不存在”只等 200 ms，
/// 让界面可以尽快启动新后台，而不是挂在一个不存在的服务上。
pub async fn connect() -> Result<Stream> {
    #[cfg(unix)]
    {
        Ok(Stream::connect(endpoint()?).await?)
    }
    #[cfg(windows)]
    {
        // 当前管道实例可能正在服务别的客户端，Windows 会返回 busy；
        // 一个实例被 accept 到下一个实例创建之间，也可能短暂没有可用实例。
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
                        // 后台不存在时必须快速失败，否则界面无法及时拉起它。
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

/// 发送一个命令并返回结果。
///
/// 协议版本不一致按错误处理，不做兼容协商：界面和后台随同一版本发布，
/// 必须对快照字段含义保持一致。若允许静默互通，旧界面可能把新字段当成缺省值。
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

/// Unix 上的单实例监听器。
///
/// 锁文件在进程生命周期内保持打开；socket 在 `Drop` 时删除。若进程崩溃留下
/// 陈旧 socket，新进程会在取得锁之后、绑定之前删除它。锁才是单实例的权威
/// 依据，不能只看 socket 文件是否存在。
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
        // 使用 LOCK_NB 让第二个后台立即失败退出，而不是排队等待第一个后台。
        // 锁文件才是权威依据：崩溃的后台可能留下 socket，但无法留下仍被持有的锁。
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
        // 并非所有 Unix 都严格依赖文件权限；服务任何命令前再比较一次
        // 对端有效 UID，防止同机其他用户绕过目录权限。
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

/// Windows 上的单实例命名管道监听器。
///
/// Windows 要求当前客户端断开前已经存在下一个管道实例，否则新客户端会看到
/// `ERROR_PIPE_BUSY` 或 `ERROR_FILE_NOT_FOUND`。因此 `next` 始终预创建并保留
/// 一个备用实例。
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
        // 连接失败或实例创建失败会让 `next` 变空；这里重新补建，避免之后所有
        // accept 都失败。同一时刻只有一个实例处于监听状态，因此不会出现客户端
        // 连上一个没人负责 accept 的管道。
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

#[cfg(any(windows, test))]
fn pipe_sddl_for_user(user_sid: &str) -> String {
    // 必须使用当前用户的真实 SID，而不能用 SDDL 的 OW（OWNER_RIGHTS，S-1-3-4）。
    // OW 仅用于限定对象所有者的隐式权限，不会在 DACL 检查中向当前用户授予 GENERIC_ALL。
    format!("D:P(A;;GA;;;{user_sid})(A;;GA;;;SY)\0")
}

/// 读取当前进程令牌所属用户的真实 SID 字符串（如 `S-1-5-21-...`）。
#[cfg(windows)]
fn current_user_sid() -> Result<String> {
    use windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HLOCAL, LocalFree},
            Security::{
                Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY,
                TOKEN_USER, TokenUser,
            },
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        },
        core::PWSTR,
    };

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    struct LocalMemGuard(*mut core::ffi::c_void);
    impl Drop for LocalMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = LocalFree(Some(HLOCAL(self.0)));
                }
            }
        }
    }

    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let _token_guard = HandleGuard(token);

        let mut needed = 0u32;
        if let Err(err) = GetTokenInformation(token, TokenUser, None, 0, &mut needed)
            && err.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult()
        {
            return Err(err.into());
        }
        if needed < std::mem::size_of::<TOKEN_USER>() as u32 {
            bail!("无法读取当前用户 SID");
        }
        // 使用 u64 数组保证指针满足 TOKEN_USER 的对齐要求。
        let mut buffer = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )?;
        let user = &*(buffer.as_ptr().cast::<TOKEN_USER>());
        let mut sid_ptr = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_ptr)?;
        let _sid_guard = LocalMemGuard(sid_ptr.0.cast());
        let sid = sid_ptr.to_string()?;
        if sid.is_empty() {
            bail!("当前用户 SID 为空");
        }
        Ok(sid)
    }
}

/// 创建一个带显式 DACL 的命名管道实例。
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
    let user_sid = current_user_sid()?;
    let sddl: Vec<u16> = pipe_sddl_for_user(&user_sid).encode_utf16().collect();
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
    #[test]
    fn windows_pipe_sddl_grants_real_user_sid_and_system() {
        let sddl = pipe_sddl_for_user("S-1-5-21-100-200-300-1001");
        assert_eq!(sddl, "D:P(A;;GA;;;S-1-5-21-100-200-300-1001)(A;;GA;;;SY)\0");
        assert!(!sddl.contains(";OW)"));
    }
}
