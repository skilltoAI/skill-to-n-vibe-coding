use super::*;
use std::{
    io::Write,
    process::{Command, Stdio},
};
// No secret in process arguments, script text, UI state or logs.
pub fn show(pass: &str, device: &str, copy: bool) -> Result<()> {
    #[cfg(windows)]
    let mut process = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(
            std::path::PathBuf::from(std::env::var_os("SystemRoot").context("windows")?)
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        c.creation_flags(0x08000000).args(["-NoProfile","-NonInteractive","-STA","-Command",r#"
 $ErrorActionPreference='Stop'
 Add-Type -AssemblyName System.Runtime.WindowsRuntime
 $v=[Windows.Security.Credentials.UI.UserConsentVerifier,Windows.Security.Credentials.UI,ContentType=WindowsRuntime]
 $t=[Windows.Security.Credentials.UI.UserConsentVerificationResult,Windows.Security.Credentials.UI,ContentType=WindowsRuntime]
 $a=[System.WindowsRuntimeSystemExtensions].GetMethods()|Where-Object {$_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetGenericArguments().Length -eq 1 -and $_.GetParameters().Length -eq 1}|Select-Object -First 1
 $task=$a.MakeGenericMethod($t).Invoke($null,@($v::RequestVerificationAsync('skillto-n-vibe: access local passcode')))
 if($task.Result.ToString() -ne 'Verified'){exit 1}
 $reader=New-Object IO.StreamReader([Console]::OpenStandardInput(),[Text.Encoding]::UTF8)
 if($reader.ReadLine() -eq 'view'){
 Add-Type -AssemblyName PresentationFramework
 [void][System.Windows.MessageBox]::Show($reader.ReadToEnd(),'skillto-n-vibe')
 }
 "#]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut process = {
        let mut c = Command::new("/usr/bin/osascript");
        c.args(["-l","JavaScript","-e",r#"ObjC.import('LocalAuthentication');ObjC.import('Foundation');
 const ctx=$.LAContext.alloc.init;let done=false,ok=false;
 ctx.evaluatePolicyLocalizedReasonReply(1,"View or copy local access passcode", function(success){ok=!!success;done=true});
 while(!done){$.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.1))}
 if(!ok)throw Error('Denied');
 const s=$.NSString.alloc.initWithDataEncoding($.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile,4).js;
 if(s.startsWith('view\n')){const app=Application.currentApplication();app.includeStandardAdditions=true;app.displayDialog(s.slice(5),{buttons:['OK']})}"#]);
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut process = Command::new("false");
    let mut child = process
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdin.take().context("verification")?;
    if copy {
        pipe.write_all(b"copy\n")?
    } else {
        write!(pipe, "view\n{pass}")?
    }
    drop(pipe);
    ensure!(
        child.wait()?.success(),
        "系统身份验证未通过 / Device authentication required"
    );
    if copy {
        arboard::Clipboard::new()?.set_text(format!("skillto-n-vibe\n设备 ID / Device ID: {device}\n口令 / Passcode: {pass}\nhttps://github.com/skilltoAI/skill-to-n-vibe-coding/releases/latest"))?;
    }
    Ok(())
}
