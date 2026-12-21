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
#[cfg(windows)]
fn managed_peer(pipe: &tokio::net::windows::named_pipe::NamedPipeServer) -> bool {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetNamedPipeClientProcessId(pipe: RawHandle, pid: *mut u32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
        fn QueryFullProcessImageNameW(
            process: RawHandle,
            flags: u32,
            path: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: RawHandle) -> i32;
    }
    let mut pid = 0;
    let mut buf = vec![0u16; 32768];
    let mut size = buf.len() as u32;
    unsafe {
        if GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) == 0 {
            return false;
        }
        let handle = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if handle.is_null() {
            return false;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 {
            return false;
        }
    }
    let Ok(path) = String::from_utf16(&buf[..size as usize]) else {
        return false;
    };
    std::env::current_exe()
        .is_ok_and(|exe| exe.with_file_name("snv-mcp.exe") == std::path::Path::new(&path))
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
            #[cfg(windows)]
            let trusted = managed_peer(&pipe);
            #[cfg(target_os="macos")]
            let trusted = managed_mac_peer(&pipe).unwrap_or(false);
            #[cfg(all(unix,not(target_os="macos")))]
            let trusted = false;
            let _ = serve(pipe, app, &owner, trusted).await;
            disconnect(&owner).await;
        });
    }
}
async fn serve(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    app: AppHandle,
    owner: &str,
    trusted: bool,
) -> Result<()> {
    loop {
        let hello = read(&mut stream, 1024).await?;
        let started=std::time::Instant::now();
        let profile = profile(&hello)?;
        let n = field(&hello, "nonce")?;
        let binding = binding_name(profile)?;
        let lookup = || -> Result<String> {
            match hello.get("managedParent") {
                Some(_) if !trusted => bail!("HAPPY_UNTRUSTED"),
                Some(pid) => happy::key(
                    profile,
                    u32::try_from(pid.as_u64().context("HAPPY_UNTRUSTED")?)?,
                ),
                None => saved(&binding)?.context("binding"),
            }
        };
        let key = lookup()?;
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
            binding == binding_name(profile)? && lookup()? == key,
            "AUTH_CHANGED"
        );
        let args = &msg["args"];
        let result = if profile == "happy" && (args["local"] == true || args["grantId"] == "local")
        {
            if hello.get("managedParent").is_some() {
                local_catalog::request(tool, args).await
            } else {
                Err(anyhow::anyhow!("PERMISSION_DENIED"))
            }
        } else {
            handle(&ctx, tool, args, id).await
        };
        if profile == "happy" {
            ensure!(
                enabled() && binding == binding_name(profile)? && lookup()? == key,
                "AUTH_CHANGED"
            );
        }
        let reply = match result {
            Ok(v) => json!({"ok":true,"requestId":id,"data":v}),
            Err(e) => {
                let raw = e.to_string();
                let rejection=raw.strip_prefix("REJECTED_");
                let raw=rejection.unwrap_or(&raw).to_owned();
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
                let mut response=json!({"ok":false,"requestId":id,"error":{"code":code,"message":code,"retryable":false}});
                if matches!(tool,"snv_vibe_create"|"snv_vibe_dispatch") {
                    response["error"]["requestId"]=json!(id);
                    response["error"]["acceptance"]=json!(if rejection.is_some(){"rejected"}else{"unknown"});
                }
                response
            }
        };
        let _ = audit(&ctx, tool, &msg["args"], id, &reply);
        if profile=="happy"&&hello.get("managedParent").is_some(){
            let ms=started.elapsed().as_millis() as i64;
            let wait=msg["ipcWaitMs"].as_i64().unwrap_or(0).clamp(0,100000);
            let _=db().and_then(|db|{
                db.execute("INSERT INTO happy_rpc_ms VALUES(unixepoch(),?,?,?)",params![tool,wait,ms])?;
                Ok(())
            });
        }
        write(&mut stream, &sign(&key, "res", n, &reply)?).await?;
    }
}

#[cfg(target_os="macos")]
fn managed_mac_peer(pipe:&tokio::net::UnixStream)->Result<bool>{
    use std::os::unix::ffi::OsStrExt;
    let cred=pipe.peer_cred()?;
    ensure!(cred.uid()==unsafe{libc::geteuid()},"HAPPY_UNTRUSTED");
    let pid=cred.pid().filter(|pid|*pid>1).context("HAPPY_UNTRUSTED")?;
    let mut buf=[0u8;4096];
    let n=unsafe{libc::proc_pidpath(pid,buf.as_mut_ptr().cast(),buf.len() as u32)};
    ensure!(n>0 && (n as usize)<buf.len(),"HAPPY_UNTRUSTED");
    let peer=std::path::Path::new(std::ffi::OsStr::from_bytes(&buf[..n as usize]));
    let exe=std::env::current_exe()?.with_file_name("snv-mcp");
    Ok(exe.symlink_metadata()?.is_file() && exe.canonicalize()?==peer)
}
