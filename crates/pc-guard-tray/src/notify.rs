/// Balão da bandeja na sessão do usuário (Sessão 1).
///
/// `tray-icon` 0.14 não expõe HWND/uID; localizamos o ícone pela classe
/// `tray_icon_app` e por `Shell_NotifyIconGetRect`.

#[cfg(windows)]
pub fn show_balloon(title: &str, body: &str, error: bool) {
    if let Err(err) = show_balloon_windows(title, body, error) {
        eprintln!("pc-guard-tray: falha ao mostrar notificação: {err}");
    }
}

#[cfg(not(windows))]
pub fn show_balloon(_title: &str, _body: &str, _error: bool) {}

#[cfg(windows)]
fn show_balloon_windows(title: &str, body: &str, error: bool) -> windows::core::Result<()> {
    use std::mem::size_of;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_INFO, NIIF_ERROR, NIIF_INFO, NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

    let class: Vec<u16> = "tray_icon_app"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = match unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) } {
        Ok(hwnd) if hwnd != HWND::default() => hwnd,
        _ => return Ok(()),
    };

    let Some(uid) = find_tray_uid(hwnd) else {
        return Ok(());
    };

    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: uid,
        uFlags: NIF_INFO,
        dwInfoFlags: if error { NIIF_ERROR } else { NIIF_INFO },
        ..Default::default()
    };
    write_wide(&mut nid.szInfoTitle, title);
    write_wide(&mut nid.szInfo, body);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
    Ok(())
}

#[cfg(windows)]
fn find_tray_uid(hwnd: windows::Win32::Foundation::HWND) -> Option<u32> {
    use std::mem::size_of;

    use windows::Win32::UI::Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};

    for uid in 1..256 {
        let ident = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd,
            uID: uid,
            ..Default::default()
        };
        if unsafe { Shell_NotifyIconGetRect(&ident) }.is_ok() {
            return Some(uid);
        }
    }
    None
}

#[cfg(windows)]
fn write_wide(dest: &mut [u16], value: &str) {
    let encoded: Vec<u16> = value.encode_utf16().collect();
    let limit = dest.len().saturating_sub(1);
    let n = encoded.len().min(limit);
    dest[..n].copy_from_slice(&encoded[..n]);
    dest[n] = 0;
}
