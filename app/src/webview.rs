// SPDX-License-Identifier: Apache-2.0

//! Installs WebView2, which draws the windows. Windows 11 always has it, Windows 10 sometimes not.

use std::{
    ffi::c_void,
    fs::{self, File},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::Path,
    process::Command,
};

use padtray_host::log;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HWND},
        Security::{
            Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE},
            WinTrust::{
                WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
                WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2,
                WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
                WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
            },
        },
        Storage::FileSystem::FILE_SHARE_READ,
        System::{Com::Urlmon::URLDownloadToFileW, Threading::CREATE_NO_WINDOW},
    },
};

use crate::{dialogs, shell, texts::texts};

/// Microsoft's small installer, which downloads the newest version. The address is the one Microsoft documents for
/// programs that install WebView2.
const INSTALLER: PCWSTR = w!("https://go.microsoft.com/fwlink/p/?LinkId=2124703");
const PUBLISHER: &str = "Microsoft Corporation";
/// For the user, when the installation does not work.
const DOWNLOAD_PAGE: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";

/// Asks the user and installs WebView2. Returns whether it is there now.
pub fn offer() -> bool {
    let t = texts();
    if dialogs::ask(t.webview_title, t.webview_text, t.webview_install, None).is_none() {
        return false;
    }
    match dialogs::while_busy(t.webview_running, install) {
        Ok(()) => true,
        Err(reason) => {
            log::warn(&format!("WebView2 could not be installed: {reason}"));
            let page = t.webview_download;
            if dialogs::ask(t.webview_failed_title, t.webview_failed_text, page, None).is_some() {
                // The user sees whether the browser opens.
                let _ = shell::open(DOWNLOAD_PAGE);
            }
            false
        }
    }
}

/// Needs no administrator rights: without them it is installed for this user.
fn install() -> Result<(), String> {
    let folder = shell::data_folder().map_err(|e| e.to_string())?;
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let file = folder.join(format!("WebView2-{:016x}.exe", shell::random()));
    let result = download_and_run(&file);
    let _ = fs::remove_file(&file);
    result?;
    match tauri::webview_version() {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("it is not there after its installation: {e}")),
    }
}

fn download_and_run(file: &Path) -> Result<(), String> {
    let name = HSTRING::from(file.as_os_str());
    // SAFETY: Both strings are valid for the call, and there is no caller interface and no callback.
    unsafe { URLDownloadToFileW(None, INSTALLER, &name, 0, None) }
        .map_err(|e| format!("the download failed: {e}"))?;
    // Nobody can change it between the check and the start.
    let held = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(file)
        .map_err(|e| e.to_string())?;
    let signer = signer(file, &held);
    if signer.as_deref() != Some(PUBLISHER) {
        return Err(format!(
            "the download is not from Microsoft, but from {signer:?}"
        ));
    }
    let status = Command::new(file)
        .args(["/silent", "/install"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .map_err(|e| e.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("its installer ended with {status}"))
}

/// Who signed a program, if the signature is valid and Windows trusts it.
fn signer(path: &Path, file: &File) -> Option<String> {
    let path = HSTRING::from(path.as_os_str());
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        // Works without a connection, too.
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let mut verify = |data: &mut WINTRUST_DATA| {
        // SAFETY: The structures have their sizes set, and everything they point to outlives the call. No window.
        unsafe {
            WinVerifyTrust(
                HWND::default(),
                &mut action,
                (data as *mut WINTRUST_DATA).cast::<c_void>(),
            )
        }
    };
    let trusted = verify(&mut data) == 0;
    let name = trusted
        .then(|| {
            // SAFETY: The state is valid until it is closed below, and so is everything that is reached from it. Each step
            // is checked before the next.
            unsafe {
                let state = WTHelperProvDataFromStateData(data.hWVTStateData);
                let signer = (!state.is_null())
                    .then(|| WTHelperGetProvSignerFromChain(state, 0, false, 0))?;
                let certificate =
                    (!signer.is_null()).then(|| WTHelperGetProvCertFromChain(signer, 0))?;
                let certificate = certificate.as_ref()?.pCert;
                let mut buffer = [0u16; 256];
                let length = CertGetNameStringW(
                    certificate,
                    CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    0,
                    None,
                    Some(&mut buffer),
                ) as usize;
                // With the zero at the end.
                (length > 1).then(|| String::from_utf16_lossy(&buffer[..length - 1]))
            }
        })
        .flatten();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    verify(&mut data);
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signer_of(path: &Path) -> Option<String> {
        signer(path, &File::open(path).unwrap())
    }

    #[test]
    fn signatures_name_their_owner() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../third_party/vigembus");
        let driver = folder.join("ViGEmBus_1.22.0_x64_x86_arm64.exe");
        assert_eq!(
            signer_of(&driver).as_deref(),
            Some("Nefarius Software Solutions e.U.")
        );
        assert_eq!(signer_of(&folder.join("LICENSE")), None);
        // One changed byte in the middle.
        let mut content = fs::read(&driver).unwrap();
        let middle = content.len() / 2;
        content[middle] ^= 1;
        let changed = std::env::temp_dir().join(format!("PadTray-{:016x}.exe", shell::random()));
        fs::write(&changed, content).unwrap();
        let signer = signer_of(&changed);
        fs::remove_file(&changed).unwrap();
        assert_eq!(signer, None);
    }
}
