//! One-click VB-Cable install: download the official driver pack, unzip, run its setup elevated.
//! Windows shows one UAC prompt; that cannot (and should not) be skipped.

use std::os::windows::process::CommandExt;
use std::process::Command;

const PACK: &str = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip";
pub const PAGE: &str = "https://vb-audio.com/Cable/";

/// Blocks until setup finishes. Err carries a short reason for the toast.
pub fn install() -> Result<(), String> {
    let setup = if cfg!(target_pointer_width = "64") { "VBCABLE_Setup_x64.exe" } else { "VBCABLE_Setup.exe" };
    // -i -h = install silently; exit code 0 means done. Declining UAC throws, which lands in catch.
    let script = format!(
        "$ErrorActionPreference='Stop'; try {{ \
         $d=Join-Path $env:TEMP 'vsdeck-vbcable'; Remove-Item $d -Recurse -Force -ErrorAction SilentlyContinue; \
         New-Item -ItemType Directory $d | Out-Null; \
         [Net.ServicePointManager]::SecurityProtocol='Tls12'; \
         Invoke-WebRequest '{PACK}' -OutFile \"$d\\pack.zip\" -UseBasicParsing; \
         Expand-Archive \"$d\\pack.zip\" $d -Force; \
         $p=Start-Process \"$d\\{setup}\" -ArgumentList '-i','-h' -Verb RunAs -Wait -PassThru; exit $p.ExitCode \
         }} catch {{ [Console]::Error.Write($_.Exception.Message); exit 1 }}"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.is_empty() { format!("exit {}", out.status.code().unwrap_or(-1)) } else { msg })
    }
}

pub fn open_page() {
    let _ = Command::new("explorer").arg(PAGE).spawn();
}
