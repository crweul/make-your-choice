//! Windows specifics.

pub mod firewall;
pub mod toast;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::netinfo::{NetInfo, routed_v4};

/// Process creation flag that keeps console tools (schtasks, ipconfig) from flashing a window.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A command that never shows a window.
pub fn hidden_command(program: &str) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// True when the process runs with administrator rights.
pub fn is_elevated() -> bool {
    // SAFETY: plain Win32 calls on our own process token, closed before returning.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// The Windows build number (22000 and up is Windows 11).
pub fn os_build() -> Option<u32> {
    let key = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    key.get_string("CurrentBuildNumber").ok()?.trim().parse().ok()
}

#[link(name = "dnsapi")]
unsafe extern "system" {
    fn DnsFlushResolverCache() -> i32;
}

pub fn flush_dns() {
    // SAFETY: no arguments; documented to be callable from any process.
    let ok = unsafe { DnsFlushResolverCache() } != 0;
    if !ok {
        let _ = hidden_command("ipconfig").arg("/flushdns").output();
    }
}

/// Rounded corners for a frameless window on Windows 11 (no effect on Windows 10).
pub fn round_corners(hwnd: isize) {
    let pref = DWMWCP_ROUND;
    // SAFETY: the attribute value is a 4-byte enum that outlives the call.
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as *mut _),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const pref).cast(),
            size_of_val(&pref) as u32,
        );
    }
}

/// Sends this process's output to the terminal it was started from, if any (the app is a
/// GUI-subsystem program, so it has no console of its own). Never opens a new console.
pub fn attach_parent_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: no pointers; failure just means there's no parent console.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// A screen rectangle in physical pixels: left, top, right, bottom.
pub type ScreenRect = (i32, i32, i32, i32);

/// The mouse position and the work area (screen minus taskbar) of the monitor it is on, in
/// physical pixels.
pub fn cursor_and_work_area() -> Option<((i32, i32), ScreenRect)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    // SAFETY: plain queries writing into locals.
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let r = info.rcWork;
        Some(((pt.x, pt.y), (r.left, r.top, r.right, r.bottom)))
    }
}

/// Makes a right-click on this thread's Slint tray icon act like a left-click, so both buttons
/// open the app's own flyout instead of right-click opening a native menu. Slint offers no hook
/// for this, so its hidden tray window ("SlintSystemTrayWindow", which receives the
/// `WM_APP + 1` notify-icon callbacks for icon id 1) is subclassed. Returns false when that
/// window isn't there (not created yet, or Slint changed); the native menu then stays.
pub fn tray_right_click_opens_flyout() -> bool {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GetClassNameW, WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_RBUTTONUP,
    };
    use windows::core::BOOL;

    unsafe extern "system" fn subclass(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if msg == WM_APP + 1 && wparam.0 == 1 {
            let event = (lparam.0 as u32) & 0xFFFF;
            if event == WM_CONTEXTMENU {
                return LRESULT(0);
            }
            if event == WM_RBUTTONUP {
                let as_left = LPARAM((lparam.0 & !0xFFFF) | WM_LBUTTONUP as isize);
                // SAFETY: forwarding to the next window procedure in the chain.
                return unsafe { DefSubclassProc(hwnd, msg, wparam, as_left) };
            }
        }
        // SAFETY: as above.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut class = [0u16; 64];
        // SAFETY: writes at most class.len() characters.
        let n = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
        if String::from_utf16_lossy(&class[..n]) != "SlintSystemTrayWindow" {
            return true.into();
        }
        // SAFETY: the window belongs to this thread (enumerated by thread id); `found` points at
        // the caller's bool, which outlives the enumeration.
        unsafe {
            if SetWindowSubclass(hwnd, Some(subclass), 1, 0).as_bool() {
                *(found.0 as *mut bool) = true;
            }
        }
        false.into()
    }

    let mut found = false;
    // SAFETY: `each` only runs during this call, while `found` is alive.
    unsafe {
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(each), LPARAM(&mut found as *mut bool as isize));
    }
    found
}

thread_local! {
    static ON_SESSION_END: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

/// Calls `on_end` (once) when Windows ends the session, or when the Restart Manager closes the
/// app because an installer is updating it. Both send WM_ENDSESSION to every top-level window,
/// so this subclasses all of this thread's windows; call it again after a window is created.
/// Without it the app would only hide in the tray, and an update would wait for it in vain.
pub fn on_session_end(on_end: Box<dyn Fn()>) {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, WM_ENDSESSION, WM_QUERYENDSESSION};
    use windows::core::BOOL;

    unsafe extern "system" fn subclass(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if msg == WM_QUERYENDSESSION {
            return LRESULT(1);
        }
        if msg == WM_ENDSESSION && wparam.0 != 0 {
            // Take the callback out, so it runs once even though every window gets the message.
            if let Some(f) = ON_SESSION_END.with(|cell| cell.borrow_mut().take()) {
                f();
            }
            return LRESULT(0);
        }
        // SAFETY: forwarding to the next window procedure in the chain.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL {
        // SAFETY: a window of this thread; setting the same subclass twice only updates it.
        let _ = unsafe { SetWindowSubclass(hwnd, Some(subclass), 2, 0) };
        true.into()
    }

    ON_SESSION_END.with(|cell| *cell.borrow_mut() = Some(on_end));
    // SAFETY: `each` only touches the window it is given.
    unsafe {
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(each), LPARAM(0));
    }
}

/// Initializes COM on this thread for the life of the guard.
pub struct ComGuard(bool);

impl ComGuard {
    pub fn new() -> ComGuard {
        // SAFETY: balanced by CoUninitialize in Drop when it succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        ComGuard(hr.is_ok())
    }
}

impl Default for ComGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx above, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub fn netinfo() -> NetInfo {
    let mut info = NetInfo::default();
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..3 {
        buf.resize((size as usize).div_ceil(8), 0);
        // SAFETY: the buffer is at least `size` bytes and 8-byte aligned, as the API requires.
        let rc =
            unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr().cast()), &mut size) };
        if rc == 0 {
            // SAFETY: on success the buffer holds a linked list of adapters that lives as long as `buf`.
            unsafe { walk_adapters(buf.as_ptr().cast(), &mut info) };
            break;
        }
        if rc != 111 {
            // anything but ERROR_BUFFER_OVERFLOW
            break;
        }
    }
    // With several adapters, only the routing knows which one the internet goes through; a VPN's may
    // not even have a gateway. Without an answer, the first adapter with a gateway has to do.
    info.primary_v4 = routed_v4().filter(|ip| info.local_v4.contains(ip)).or(info.primary_v4);
    info
}

/// # Safety
/// `first` must point to a list filled in by GetAdaptersAddresses.
unsafe fn walk_adapters(first: *const IP_ADAPTER_ADDRESSES_LH, info: &mut NetInfo) {
    let mut adapter = first;
    while let Some(a) = unsafe { adapter.as_ref() } {
        adapter = a.Next;
        if a.OperStatus != IfOperStatusUp || a.IfType == 24 {
            continue; // down, or loopback
        }
        let has_gateway = !a.FirstGatewayAddress.is_null();
        let mut u = a.FirstUnicastAddress;
        while let Some(ua) = unsafe { u.as_ref() } {
            u = ua.Next;
            if let Some(IpAddr::V4(v4)) = unsafe { sockaddr(&ua.Address) }
                && !v4.is_loopback()
                && !v4.is_link_local()
            {
                info.local_v4.push(v4);
                if has_gateway && info.primary_v4.is_none() {
                    info.primary_v4 = Some(v4);
                }
            }
        }
        if has_gateway {
            let mut d = a.FirstDnsServerAddress;
            while let Some(da) = unsafe { d.as_ref() } {
                d = da.Next;
                if let Some(ip) = unsafe { sockaddr(&da.Address) } {
                    let usable = match ip {
                        IpAddr::V4(v) => !v.is_unspecified() && !v.is_loopback(),
                        // fec0::/10 site-local defaults Windows lists when nothing is configured
                        IpAddr::V6(v) => !v.is_loopback() && (v.segments()[0] & 0xffc0) != 0xfec0,
                    };
                    if usable && !info.dns_servers.contains(&ip) {
                        info.dns_servers.push(ip);
                    }
                }
            }
        }
    }
    // IPv4 servers first: the DNS client asks over UDP from an IPv4 socket by default.
    info.dns_servers.sort_by_key(|ip| ip.is_ipv6());
}

/// # Safety
/// `a` must describe a valid socket address of at least the stated length.
unsafe fn sockaddr(a: &SOCKET_ADDRESS) -> Option<IpAddr> {
    let sa: &SOCKADDR = unsafe { a.lpSockaddr.as_ref()? };
    if sa.sa_family == AF_INET && a.iSockaddrLength as usize >= size_of::<SOCKADDR_IN>() {
        let sin = unsafe { &*a.lpSockaddr.cast::<SOCKADDR_IN>() };
        // SAFETY: S_addr is always a valid view of the union.
        let raw = unsafe { sin.sin_addr.S_un.S_addr };
        Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(raw))))
    } else if sa.sa_family == AF_INET6 && a.iSockaddrLength as usize >= size_of::<SOCKADDR_IN6>() {
        let sin6 = unsafe { &*a.lpSockaddr.cast::<SOCKADDR_IN6>() };
        let bytes = unsafe { sin6.sin6_addr.u.Byte };
        Some(IpAddr::V6(Ipv6Addr::from(bytes)))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_on_the_address_used_for_the_internet() {
        let info = netinfo();
        // Offline there may be neither address.
        if let Some(ip) = info.primary_v4 {
            assert!(info.local_v4.contains(&ip));
        }
        if let Some(ip) = routed_v4().filter(|ip| info.local_v4.contains(ip)) {
            assert_eq!(info.primary_v4, Some(ip));
        }
    }
}
