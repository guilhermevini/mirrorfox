mod engine;
mod hub;

use std::path::PathBuf;

use mirrorfox_core::protocol::Browser;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
#[cfg(target_os = "macos")]
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};

use engine::Status;

enum UserEvent {
    Menu(MenuEvent),
    Status(Status),
}

fn status_text(s: &Status) -> String {
    match s {
        Status::Waiting(missing) => {
            let names: Vec<&str> = missing.iter().map(|b| if *b == Browser::Chrome { "Chrome" } else { "Firefox" }).collect();
            format!("Waiting for {}", names.join(" and "))
        }
        Status::Syncing => "Syncing…".into(),
        Status::InSync => "Firefox is in sync with Chrome".into(),
        Status::NeedsConfirm { removals } => format!("First sync will delete {removals} Firefox-only bookmarks"),
        Status::Error(e) => format!("Error: {e}"),
    }
}

fn support_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/Mirrorfox")
}

/// A simple template icon: a ring with its left half filled, like a mirror.
fn icon() -> Icon {
    const N: u32 = 44;
    let c = (N as f32 - 1.0) / 2.0;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let ring = (17.0..=21.0).contains(&d);
            let half = dx < -1.0 && d <= 12.0;
            if ring || half {
                let i = ((y * N + x) * 4) as usize;
                rgba[i + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, N, N).expect("valid icon")
}

fn main() {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    event_loop.set_activation_policy(ActivationPolicy::Accessory); // menu bar only, no Dock icon

    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    })));

    let proxy = event_loop.create_proxy();
    let hub = hub::Hub::new(
        support_dir().join("state.json"),
        Box::new(move |s| {
            let _ = proxy.send_event(UserEvent::Status(s));
        }),
    );
    match hub.listen(&mirrorfox_host::socket_path()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // Exit successfully so launchd doesn't keep relaunching a duplicate.
            eprintln!("mirrorfox: already running");
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("mirrorfox: cannot listen on {}: {e}", mirrorfox_host::socket_path().display());
            std::process::exit(1);
        }
    }

    let status_item = MenuItem::new("Waiting for Chrome and Firefox", false, None);
    let sync_item = MenuItem::new("Sync now", true, None);
    let confirm_item = MenuItem::new("Confirm first sync", false, None);
    let quit_item = MenuItem::new("Quit Mirrorfox", true, None);
    let menu = Menu::new();
    menu.append_items(&[&status_item, &PredefinedMenuItem::separator(), &sync_item, &confirm_item, &PredefinedMenuItem::separator(), &quit_item])
        .expect("menu");

    let mut tray = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                // Create the icon once the loop is running (see tray-icon issue #90).
                tray = Some(
                    TrayIconBuilder::new()
                        .with_menu(Box::new(menu.clone()))
                        .with_icon_templated(icon())
                        .with_tooltip("Mirrorfox")
                        .with_autosave_name("dev.mirrorfox.tray")
                        .build()
                        .expect("tray icon"),
                );
                #[cfg(target_os = "macos")]
                if let Some(rl) = objc2_core_foundation::CFRunLoop::main() {
                    rl.wake_up();
                }
            }
            Event::UserEvent(UserEvent::Status(s)) => {
                let text = status_text(&s);
                status_item.set_text(&text);
                confirm_item.set_enabled(matches!(s, Status::NeedsConfirm { .. }));
                if let Some(t) = &tray {
                    let _ = t.set_tooltip(Some(format!("Mirrorfox: {text}")));
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == quit_item.id() {
                    tray.take();
                    *control_flow = ControlFlow::Exit;
                    // Exit code 0 tells launchd (KeepAlive.SuccessfulExit = false) not to restart us.
                    std::process::exit(0);
                } else if e.id == sync_item.id() {
                    hub.dispatch(engine::Event::SyncNow);
                } else if e.id == confirm_item.id() {
                    hub.dispatch(engine::Event::Confirm);
                }
            }
            _ => {}
        }
    })
}
