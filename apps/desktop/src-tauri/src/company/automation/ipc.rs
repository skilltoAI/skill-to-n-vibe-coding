use super::*;
use snv_ipc::{address, check, read, sign, write};
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(windows)]
fn make(first: bool) -> Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SECURITY_ATTRIBUTES,
        },
    };
    let s: Vec<u16> = "D:P(A;;GA;;;OW)".encode_utf16().chain([0]).collect();
    let mut desc = std::ptr::null_mut();
    // Protected DACL for the object's owner. Windows copies it at creation.
    unsafe {
        ensure!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                s.as_ptr(),
                1,
                &mut desc,
                std::ptr::null_mut()
            ) != 0
        );
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as _,
            lpSecurityDescriptor: desc,
            bInheritHandle: 0,
        };
        let pipe = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(first)
            .create_with_security_attributes_raw(
                address()?,
                (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(desc);
        Ok(pipe?)
    }
}
pub(super) async fn listen(app: AppHandle) -> Result<()> {
    let limit = Arc::new(tokio::sync::Semaphore::new(32));
    #[cfg(windows)]
    let mut server = make(true)?;
    #[cfg(unix)]
    let server = {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let addr = std::path::PathBuf::from(address()?);
        let dir = addr.parent().unwrap();
        if !dir.exists() {
            std::fs::DirBuilder::new().mode(0o700).create(dir)?;
        }
        let m = dir.symlink_metadata()?;
        ensure!(
            m.is_dir()
                && m.mode() & 0o077 == 0
                && m.uid() == std::fs::metadata(dirs::home_dir().context("home")?)?.uid()
        );
        if addr.exists() {
            ensure!(tokio::net::UnixStream::connect(&addr).await.is_err());
            std::fs::remove_file(&addr)?;
        }
        tokio::net::UnixListener::bind(addr)?
    };
    loop {
        #[cfg(windows)]
        let pipe = {
            server.connect().await?;
            std::mem::replace(&mut server, make(false)?)
        };
        #[cfg(unix)]
        let pipe = server.accept().await?.0;
        let Ok(permit) = limit.clone().try_acquire_owned() else {
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let owner = nonce();
            let _ = serve(pipe, app, &owner).await;
            disconnect(&owner).await;
        });
    }
}
async fn serve(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    app: AppHandle,
    owner: &str,
) -> Result<()> {
    loop {
        let hello = read(&mut stream, 1024).await?;
        let profile = profile(&hello)?;
        let n = field(&hello, "nonce")?;
        let binding = binding_name(profile)?;
        let key = saved(&binding)?.context("binding")?;
        let challenge = nonce();
        write(&mut stream, &sign(&key, "hello", n, &json!(challenge))?).await?;
        let raw =
            tokio::time::timeout(Duration::from_secs(10), read(&mut stream, 256 * 1024)).await??;
        let msg = check(&key, "req", &challenge, &raw)?;
        let tool = field(&msg, "tool")?;
        let id = field(&msg, "requestId")?;
        ensure!(
            id.len() <= 128
                && tool.len() <= 48
                && tool.starts_with("snv_")
                && tool.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        );
        let ctx = Ctx {
            app: app.clone(),
            profile: profile.into(),
            owner: owner.into(),
            account: account().unwrap_or_default(),
        };
        ensure!(
            binding == binding_name(profile)? && saved(&binding)?.as_ref() == Some(&key),
            "AUTH_CHANGED"
        );
        let result = handle(&ctx, tool, &msg["args"], id).await;
        if profile == "happy" {
            ensure!(
                enabled()
                    && binding == binding_name(profile)?
                    && saved(&binding)?.as_ref() == Some(&key),
                "AUTH_CHANGED"
            );
        }
        let reply = match result {
            Ok(v) => json!({"ok":true,"requestId":id,"data":v}),
            Err(e) => {
                let raw = e.to_string();
                let code =
                    if raw.len() < 64 && raw.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
                        raw.as_str()
                    } else if raw.contains("端口占用") {
                        "PORT_IN_USE"
                    } else if raw.contains("口令") {
                        "PASSWORD_REQUIRED"
                    } else if raw.contains("P2P") {
                        "DIRECT_FAILED"
                    } else if raw.contains("中继") {
                        "RELAY_FAILED"
                    } else {
                        "REQUEST_FAILED"
                    };
                json!({"ok":false,"requestId":id,"error":{"code":code,"message":code,"retryable":false}})
            }
        };
        let _ = audit(&ctx, tool, &msg["args"], id, &reply);
        write(&mut stream, &sign(&key, "res", n, &reply)?).await?;
    }
}
