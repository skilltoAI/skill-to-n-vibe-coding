//! A managed Happy launch never reads or rotates the persisted MCP binding.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::Path,
    process::{Child, Command, Stdio},
};

struct Active {
    child: Child,
    account: String,
    key: String,
}
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

pub(crate) fn clear() {
    if let Some(mut prior) = ACTIVE.lock().unwrap().take() {
        std::thread::spawn(move || {
            let _ = prior.child.wait();
        });
    }
}
pub(super) fn key(profile: &str, parent: u32) -> Result<String> {
    ensure!(
        profile == "happy" && enabled() && parent > 0,
        "HAPPY_UNTRUSTED"
    );
    let scope = account()?;
    let mut state = ACTIVE.lock().unwrap();
    let app = state.as_mut().context("HAPPY_UNTRUSTED")?;
    ensure!(
        app.account == scope && app.child.id() == parent && app.child.try_wait()?.is_none(),
        "AUTH_CHANGED"
    );
    Ok(app.key.clone())
}
// Hash the whole managed runtime, including Electron resources, code, and DLLs.
// The release pipeline supplies the expected hash. Never learn it from a caller.
fn fingerprint(root: &Path) -> Result<String> {
    fn walk(base: &Path, p: &Path, files: &mut Vec<String>) -> Result<()> {
        let m = p.symlink_metadata()?;
        // Electron frameworks on macOS use relative aliases. Hash the link
        // itself and independently hash the target via its real directory.
        if m.is_symlink() {
            ensure!(
                cfg!(target_os = "macos")
                    && p != base
                    && std::fs::read_link(p)?.is_relative()
                    && p.canonicalize()?.starts_with(base.canonicalize()?),
                "HAPPY_UNTRUSTED"
            );
            files.push(
                p.strip_prefix(base)?
                    .to_str()
                    .context("HAPPY_UNTRUSTED")?
                    .to_owned(),
            );
            return Ok(());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(m.file_attributes() & 0x400 == 0, "HAPPY_UNTRUSTED");
        }
        if m.is_dir() {
            for ent in p.read_dir()? {
                walk(base, &ent?.path(), files)?;
            }
        } else {
            ensure!(m.is_file(), "HAPPY_UNTRUSTED");
            files.push(
                p.strip_prefix(base)?
                    .to_str()
                    .context("HAPPY_UNTRUSTED")?
                    .replace('\\', "/"),
            );
        }
        Ok(())
    }
    let mut paths = vec![];
    walk(root, root, &mut paths)?;
    paths.sort();
    let mut sum = Sha256::new();
    let mut buf = vec![0; 65536];
    for name in paths {
        let path = root.join(&name);
        if path.symlink_metadata()?.is_symlink() {
            sum.update(b"\xfflink\0");
            sum.update(name.as_bytes());
            sum.update([0]);
            sum.update(Sha256::digest(
                std::fs::read_link(path)?
                    .to_str()
                    .context("HAPPY_UNTRUSTED")?
                    .as_bytes(),
            ));
            continue;
        }
        let mut f = std::fs::File::open(path)?;
        sum.update(name.as_bytes());
        sum.update([0]);
        let mut item = Sha256::new();
        loop {
            let count = f.read(&mut buf)?;
            if count == 0 {
                break;
            }
            item.update(&buf[..count]);
        }
        sum.update(item.finalize());
    }
    Ok(format!("{:x}", sum.finalize()))
}
pub(super) fn launch() -> Result<V> {
    ensure!(enabled(), "MCP_DISABLED");
    let scope = account()?;
    ensure!(
        cfg!(any(windows, target_os = "macos")),
        "HAPPY_NOT_PROVISIONED"
    );
    let expected = option_env!("SNV_HAPPY_PACKAGE_SHA256").context("HAPPY_NOT_PROVISIONED")?;
    let dir = std::env::current_exe()?.with_file_name("HappyVibe");
    ensure!(
        expected.len() == 64 && fingerprint(&dir)? == expected,
        "HAPPY_UNTRUSTED"
    );
    let exe = dir.join(if cfg!(windows) {
        "Happy Vibe.exe"
    } else {
        "Happy Vibe.app/Contents/MacOS/Happy Vibe"
    });
    ensure!(
        exe.symlink_metadata()?.is_file() && exe.canonicalize()?.starts_with(dir.canonicalize()?),
        "HAPPY_NOT_PROVISIONED"
    );
    ensure!(account()? == scope && enabled(), "AUTH_CHANGED");
    let mut state = ACTIVE.lock().unwrap();
    if let Some(app) = state.as_mut() {
        ensure!(app.child.try_wait()?.is_some(), "HAPPY_ALREADY_RUNNING");
    }
    let mut cmd = Command::new(exe);
    // Native input methods and graphics drivers may write relative caches.
    // A managed package must remain byte-identical across launches.
    let work = dirs::data_local_dir()
        .context("HAPPY_NOT_PROVISIONED")?
        .join("skillto-n-vibe")
        .join("HappyRuntime");
    std::fs::create_dir_all(&work)?;
    cmd.current_dir(&work)
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::null());
    for k in [
        "SystemRoot",
        "SystemDrive",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "WINDIR",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
        "HOME",
        "TMPDIR",
        "LANG",
        "USER",
        "USERNAME",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let proof = nonce();
    let child = cmd.env("SNV_HAPPY_SESSION", &proof).spawn()?;
    *state = Some(Active {
        child,
        account: scope,
        key: hash(&proof),
    });
    Ok(json!({"started":true}))
}
#[test]
fn package_identity_covers_javascript_and_extra_files() -> Result<()> {
    let root = std::env::temp_dir().join(nonce());
    std::fs::create_dir(&root)?;
    let js = root.join("main.mjs");
    let extra = root.join("preload.cjs");
    std::fs::write(&js, "first")?;
    let known = fingerprint(&root)?;
    std::fs::write(&js, "other")?;
    assert_ne!(fingerprint(&root)?, known);
    std::fs::write(&js, "first")?;
    std::fs::write(&extra, "added")?;
    assert_ne!(fingerprint(&root)?, known);
    std::fs::remove_file(js)?;
    std::fs::remove_file(extra)?;
    std::fs::remove_dir(root)?;
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn framework_aliases_are_bound_to_the_package() -> Result<()> {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("HappyVibe");
    std::fs::create_dir(&root)?;
    for file in ["a", "b"] {
        std::fs::write(root.join(file), "same")?;
    }
    let link = root.join("Current");
    symlink("a", &link)?;
    let known = fingerprint(&root)?;
    std::fs::remove_file(&link)?;
    symlink("b", &link)?;
    assert_ne!(known, fingerprint(&root)?);
    std::fs::remove_file(&link)?;
    symlink("..", &link)?;
    assert!(fingerprint(&root).is_err());
    Ok(())
}
