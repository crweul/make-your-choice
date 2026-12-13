// System tray via ksni (StatusNotifierItem): KDE Plasma natively, GNOME with the AppIndicator
// extension. The icon shows the app icon with a status bubble (green = preferred server online,
// red = offline, grey = unknown), matching the Windows tray; theme icons serve as fallback.
// ksni runs on its own thread, so menu clicks are sent to the GTK thread over a channel.
use gtk4::gdk_pixbuf;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const APP_ICON_PNG: &[u8] = include_bytes!("../icon.png");
const TRAY_SIZE: i32 = 32;

#[derive(Debug, Clone, Copy)]
pub enum TrayMsg {
    Show,
    Exit,
    /// Whether a tray host (StatusNotifierWatcher) is there to show the icon. Without one,
    /// hiding the window would leave no way back to it.
    Available(bool),
}

#[derive(Clone, Default)]
pub struct TrayIcons {
    online: Vec<ksni::Icon>,
    offline: Vec<ksni::Icon>,
    unknown: Vec<ksni::Icon>,
}

/// Composite a colored status bubble (with white contrast ring) into the bottom-right corner
/// of a 32x32 RGBA base image and return a StatusNotifierItem ARGB32 icon (network byte order).
fn make_status_icon(base_rgba: &[u8], size: i32, bubble: [u8; 3]) -> ksni::Icon {
    let n = (size * size) as usize;
    let mut out = vec![0u8; n * 4];
    // Bottom-right bubble matching Windows MakeStatusIcon (diameter 15 on 32x32).
    let cx = (size - 9) as f32 + 0.5;
    let cy = (size - 9) as f32 + 0.5;
    let r_fill = 7.2_f32;
    let r_ring = 9.2_f32;
    for y in 0..size {
        for x in 0..size {
            let i = (y * size + x) as usize;
            let (mut r, mut g, mut b, mut a) = (
                base_rgba[i * 4],
                base_rgba[i * 4 + 1],
                base_rgba[i * 4 + 2],
                base_rgba[i * 4 + 3],
            );
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if d <= r_ring {
                let (sr, sg, sb, sa) = if d <= r_fill - 0.8 {
                    (bubble[0], bubble[1], bubble[2], 255u8)
                } else if d <= r_fill + 0.4 {
                    // Subtle dark rim around the colored bubble.
                    let blend = |c: u8| ((c as u16 * 120) / 255) as u8;
                    (blend(bubble[0]), blend(bubble[1]), blend(bubble[2]), 255u8)
                } else {
                    // White outer contrast ring, anti-aliased at the edge.
                    let cov = ((r_ring - d).clamp(0.0, 1.0) * 255.0) as u8;
                    (255u8, 255u8, 255u8, cov)
                };
                // Porter-Duff source-over blend onto base pixel.
                let sa_f = sa as f32 / 255.0;
                let da_f = a as f32 / 255.0;
                let out_a = sa_f + da_f * (1.0 - sa_f);
                if out_a > 0.0 {
                    let mix = |s: u8, dst: u8| -> u8 {
                        ((s as f32 * sa_f + dst as f32 * da_f * (1.0 - sa_f)) / out_a).round().clamp(0.0, 255.0) as u8
                    };
                    r = mix(sr, r);
                    g = mix(sg, g);
                    b = mix(sb, b);
                    a = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            // StatusNotifierItem expects big-endian ARGB32.
            out[i * 4] = a;
            out[i * 4 + 1] = r;
            out[i * 4 + 2] = g;
            out[i * 4 + 3] = b;
        }
    }
    ksni::Icon { width: size, height: size, data: out }
}

impl TrayIcons {
    pub fn build() -> Self {
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(APP_ICON_PNG));
        let Ok(pb) = gdk_pixbuf::Pixbuf::from_stream_at_scale(
            &stream,
            TRAY_SIZE,
            TRAY_SIZE,
            true,
            gio::Cancellable::NONE,
        ) else {
            return Self::default();
        };
        let pb = if pb.has_alpha() { pb } else { pb.add_alpha(false, 0, 0, 0).unwrap_or(pb) };
        let stride = pb.rowstride() as usize;
        let pixels = pb.read_pixel_bytes();
        let src = pixels.as_ref();
        let mut rgba = vec![0u8; (TRAY_SIZE * TRAY_SIZE * 4) as usize];
        for y in 0..TRAY_SIZE as usize {
            let row = &src[y * stride..y * stride + TRAY_SIZE as usize * 4];
            rgba[y * TRAY_SIZE as usize * 4..(y + 1) * TRAY_SIZE as usize * 4].copy_from_slice(row);
        }
        Self {
            online: vec![make_status_icon(&rgba, TRAY_SIZE, [50, 205, 50])],   // LimeGreen
            offline: vec![make_status_icon(&rgba, TRAY_SIZE, [220, 20, 60])],  // Crimson
            unknown: vec![make_status_icon(&rgba, TRAY_SIZE, [128, 128, 128])], // Gray
        }
    }
}

#[derive(Default)]
struct TrayState {
    online: Option<bool>,
    tooltip: String,
}

struct MycTray {
    state: Arc<Mutex<TrayState>>,
    icons: TrayIcons,
    tx: UnboundedSender<TrayMsg>,
}

impl ksni::Tray for MycTray {
    fn id(&self) -> String {
        "make-your-choice".into()
    }
    fn title(&self) -> String {
        "Make Your Choice".into()
    }
    fn icon_name(&self) -> String {
        if !self.icons.unknown.is_empty() {
            return String::new();
        }
        match self.state.lock().unwrap().online {
            Some(true) => "network-transmit-receive",
            Some(false) => "network-offline",
            None => "network-idle",
        }
        .into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        match self.state.lock().unwrap().online {
            Some(true) => self.icons.online.clone(),
            Some(false) => self.icons.offline.clone(),
            None => self.icons.unknown.clone(),
        }
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Make Your Choice".into(),
            description: self.state.lock().unwrap().tooltip.clone(),
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayMsg::Show);
    }
    fn watcher_online(&self) {
        let _ = self.tx.send(TrayMsg::Available(true));
    }
    fn watcher_offine(&self) -> bool {
        let _ = self.tx.send(TrayMsg::Available(false));
        true // keep running: the tray host may come back (e.g. a Plasma restart)
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};
        vec![
            StandardItem {
                label: "Show Make Your Choice".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(TrayMsg::Show);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Exit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(TrayMsg::Exit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub struct Tray {
    state: Arc<Mutex<TrayState>>,
    handle: ksni::Handle<MycTray>,
}

impl Tray {
    /// Start the tray service. The receiver yields menu actions.
    pub fn start(icons: TrayIcons) -> (Tray, UnboundedReceiver<TrayMsg>) {
        let (tx, rx) = unbounded_channel();
        let state = Arc::new(Mutex::new(TrayState { online: None, tooltip: "Starting…".into() }));
        let service = ksni::TrayService::new(MycTray { state: state.clone(), icons, tx: tx.clone() });
        let handle = service.handle();
        let _ = std::thread::Builder::new().name("myc-tray".into()).spawn(move || {
            // No session bus: no tray. (ksni's own spawn() would panic the thread.)
            if let Err(e) = service.run() {
                eprintln!("Tray unavailable: {e}");
                let _ = tx.send(TrayMsg::Available(false));
            }
        });
        (Tray { state, handle }, rx)
    }

    /// Update the icon and tooltip; does nothing when they didn't change.
    pub fn update(&self, online: Option<bool>, tooltip: String) {
        {
            let mut s = self.state.lock().unwrap();
            if s.online == online && s.tooltip == tooltip {
                return;
            }
            s.online = online;
            s.tooltip = tooltip;
        }
        self.handle.update(|_| {});
    }

    pub fn shutdown(&self) {
        self.handle.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icons_decode_and_render_status_bubbles() {
        let icons = TrayIcons::build();
        assert_eq!(icons.online.len(), 1);
        assert_eq!(icons.online[0].width, TRAY_SIZE);
        assert_eq!(icons.online[0].height, TRAY_SIZE);
        assert_eq!(icons.online[0].data.len(), (TRAY_SIZE * TRAY_SIZE * 4) as usize);
        // Center of the bottom-right bubble at (23, 23) should carry the bubble's RGB color.
        let i = ((23 * TRAY_SIZE + 23) * 4) as usize;
        assert_eq!(&icons.online[0].data[i..i + 4], &[255, 50, 205, 50]);
        assert_eq!(&icons.offline[0].data[i..i + 4], &[255, 220, 20, 60]);
        assert_eq!(&icons.unknown[0].data[i..i + 4], &[255, 128, 128, 128]);
    }
}
