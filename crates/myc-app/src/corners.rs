//! Whether the window can round its own corners, which it does by leaving them see-through.
//!
//! Windows rounds frameless windows itself. A Linux desktop leaves that to the app, and shows see-through
//! corners as black ones when it doesn't blend windows, so then they stay square.

#[cfg(target_os = "linux")]
use slint::winit_030::winit::{
    raw_window_handle::{HasWindowHandle as _, RawWindowHandle},
    window::Window,
};

/// Whether the desktop shows what is behind a see-through window. Wayland always does; X11 needs a compositor.
#[cfg(target_os = "linux")]
pub fn blended() -> bool {
    // How winit picks between the two.
    let wayland =
        ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
    wayland || x11_compositor().unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
pub fn blended() -> bool {
    false
}

/// Whether the Vulkan driver Slint draws with can leave this window see-through. On Wayland they all do; on X11 some
/// only show solid windows.
#[cfg(target_os = "linux")]
pub fn vulkan_blends(window: &Window) -> bool {
    use wgpu::CompositeAlphaMode::{PostMultiplied, PreMultiplied};

    if window.window_handle().is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_))) {
        return true;
    }
    let (instance, adapters) = vulkan();
    let (Some(adapter), Ok(surface)) = (adapters.first(), instance.create_surface(window)) else { return false };
    let modes = surface.get_capabilities(adapter).alpha_modes;
    modes.contains(&PreMultiplied) || modes.contains(&PostMultiplied)
}

/// The Vulkan drivers, in the order Slint tries them.
#[cfg(target_os = "linux")]
pub fn vulkan() -> (wgpu::Instance, Vec<wgpu::Adapter>) {
    use std::task::{Context, Poll, Waker};

    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::VULKAN;
    let instance = wgpu::Instance::new(descriptor);
    let adapters = std::pin::pin!(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    // Only a browser makes this wait.
    let adapters = match adapters.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(adapters) => adapters,
        Poll::Pending => Vec::new(),
    };
    (instance, adapters)
}

/// A running X11 compositor owns the selection _NET_WM_CM_S<screen> (Extended Window Manager Hints).
#[cfg(target_os = "linux")]
fn x11_compositor() -> Option<bool> {
    use x11rb::protocol::xproto::ConnectionExt as _;

    let (connection, screen) = x11rb::connect(None).ok()?;
    let name = format!("_NET_WM_CM_S{screen}");
    let atom = connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom;
    let owner = connection.get_selection_owner(atom).ok()?.reply().ok()?.owner;
    Some(owner != x11rb::NONE)
}
