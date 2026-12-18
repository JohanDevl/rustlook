//! The icon in the menu bar (macOS) or in the notification area (Windows, Linux). It brings
//! the window back after it was closed, and quits.
//!
//! macOS and Windows go through `tray-icon`. Linux talks to the desktop with `ksni`
//! (StatusNotifierItem: KDE natively, GNOME with the AppIndicator extension), which says
//! when no desktop is there to show the icon.

use tokio::sync::mpsc::UnboundedSender;

use crate::shell::Request;

#[cfg(target_os = "linux")]
pub use linux::Tray;
#[cfg(not(target_os = "linux"))]
pub use native::Tray;

/// The pixels of a PNG, as RGBA, with its width and height.
fn pixels(png: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Ok((image.into_raw(), width, height))
}

#[cfg(not(target_os = "linux"))]
mod native {
    use std::sync::Arc;

    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    use super::{Request, UnboundedSender, pixels};
    use crate::i18n::{Text, t};

    const OPEN: &str = "open";
    const QUIT: &str = "quit";

    /// One color on a transparent ground: macOS paints it to suit the menu bar.
    #[cfg(target_os = "macos")]
    const ICON: &[u8] = include_bytes!("../assets/tray-template.png");
    #[cfg(not(target_os = "macos"))]
    const ICON: &[u8] = include_bytes!("../../../assets/logo/rustlook-32.png");

    pub struct Tray {
        /// The icon is gone with it.
        _icon: TrayIcon,
    }

    impl Tray {
        /// Shows the icon. What the user picks goes to `requests`. To be called on the main
        /// thread, with the event loop running.
        pub fn new(requests: UnboundedSender<Request>) -> Result<Tray, String> {
            let (rgba, width, height) = pixels(ICON)?;
            let icon = Icon::from_rgba(rgba, width, height).map_err(|error| error.to_string())?;
            let menu = Menu::with_items(&[
                &MenuItem::with_id(OPEN, t(Text::OpenRustlook), true, None),
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id(QUIT, t(Text::Quit), true, None),
            ])
            .map_err(|error| error.to_string())?;

            let picked = requests.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                let request = match event.id.0.as_str() {
                    OPEN => Request::Show,
                    QUIT => Request::Quit,
                    _ => return,
                };
                _ = picked.send(request);
            })));
            // On macOS a click opens the menu, as it does for every icon of the menu bar.
            let click_opens_menu = cfg!(target_os = "macos");
            TrayIconEvent::set_event_handler(Some(move |event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                    && !click_opens_menu
                {
                    _ = requests.send(Request::Show);
                }
            }));

            let builder = TrayIconBuilder::new();
            #[cfg(target_os = "macos")]
            let builder = builder.with_icon_templated(icon);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_icon(icon);
            let icon = builder
                .with_tooltip(rustlook_core::APP_NAME)
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(click_opens_menu)
                .build()
                .map_err(|error| error.to_string())?;
            Ok(Tray { _icon: icon })
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use ksni::blocking::{Handle, TrayMethods as _};
    use ksni::menu::StandardItem;
    use ksni::{Category, Icon, MenuItem, ToolTip};

    use super::{Request, UnboundedSender, pixels};
    use crate::i18n::{Text, t};

    /// The desktop picks the size closest to its panel.
    const ICONS: [&[u8]; 2] = [
        include_bytes!("../../../assets/logo/rustlook-32.png"),
        include_bytes!("../../../assets/logo/rustlook-64.png"),
    ];

    struct Item {
        requests: UnboundedSender<Request>,
        icons: Vec<Icon>,
    }

    impl Item {
        fn entry(text: Text, request: Request) -> MenuItem<Item> {
            StandardItem {
                label: t(text).to_owned(),
                activate: Box::new(move |item: &mut Item| _ = item.requests.send(request)),
                ..StandardItem::default()
            }
            .into()
        }
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "rustlook".into()
        }

        fn title(&self) -> String {
            rustlook_core::APP_NAME.into()
        }

        fn category(&self) -> Category {
            Category::Communications
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            self.icons.clone()
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip {
                title: rustlook_core::APP_NAME.into(),
                ..ToolTip::default()
            }
        }

        fn activate(&mut self, _: i32, _: i32) {
            _ = self.requests.send(Request::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                Item::entry(Text::OpenRustlook, Request::Show),
                MenuItem::Separator,
                Item::entry(Text::Quit, Request::Quit),
            ]
        }
    }

    pub struct Tray {
        handle: Handle<Item>,
    }

    impl Tray {
        /// Shows the icon. What the user picks goes to `requests`. An error when there is no
        /// session bus or no desktop to show the icon.
        pub fn new(requests: UnboundedSender<Request>) -> Result<Tray, String> {
            let icons = ICONS
                .into_iter()
                .map(argb_icon)
                .collect::<Result<Vec<Icon>, String>>()?;
            Item { requests, icons }
                .spawn()
                .map(|handle| Tray { handle })
                .map_err(|error| error.to_string())
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            // Not waited for: the app is on its way out.
            let _ = self.handle.shutdown();
        }
    }

    /// The protocol wants the alpha first.
    fn argb_icon(png: &[u8]) -> Result<Icon, String> {
        let (mut data, width, height) = pixels(png)?;
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1);
        }
        Ok(Icon {
            width: width as i32,
            height: height as i32,
            data,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn every_size_of_the_icon_is_whole() {
            for (png, size) in ICONS.into_iter().zip([32, 64]) {
                let icon = argb_icon(png).unwrap();
                assert_eq!((icon.width, icon.height), (size, size));
                assert_eq!(icon.data.len(), (size * size * 4) as usize);
            }
        }
    }
}
