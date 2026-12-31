use super::{Transfers, TrayEvent};
use anyhow::{Context, Result};
use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadOnly, available, define_class, msg_send, rc::Retained, runtime::Bool,
    sel,
};
use objc2_app_kit::{
    NSApplication, NSCellImagePosition, NSEventMask, NSEventModifierFlags, NSEventType, NSImage,
    NSMenu, NSMenuItem, NSStatusBar, NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
    MainThreadMarker, NSBundle, NSError, NSObject, NSObjectProtocol, NSPoint, NSString, NSUUID,
    ns_string,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
    UNUserNotificationCenter,
};
use std::sync::mpsc::Sender;

struct Commands {
    sender: Sender<TrayEvent>,
    menu: Retained<NSMenu>,
}

define_class!(
    // SAFETY: NSObject requires no special subclass initialization. All menu
    // and button actions run on the AppKit thread and only enqueue GPUI work.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Commands]
    struct TideportTrayTarget;

    unsafe impl NSObjectProtocol for TideportTrayTarget {}

    impl TideportTrayTarget {
        #[unsafe(method(statusClick:))]
        fn status_click(&self, button: &NSStatusBarButton) {
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            if event.is_some_and(|event| {
                event.r#type() == NSEventType::RightMouseUp
                    || event.modifierFlags().contains(NSEventModifierFlags::Control)
            }) {
                self.ivars().menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    NSPoint::new(0., 0.),
                    Some(button),
                );
            } else {
                let _ = self.ivars().sender.send(TrayEvent::Show);
            }
        }

        #[unsafe(method(menuClick:))]
        fn menu_click(&self, command: &NSMenuItem) {
            let event = match command.tag() {
                1 => TrayEvent::Show,
                2 => TrayEvent::Tasks,
                3 => TrayEvent::Quit,
                _ => return,
            };
            let _ = self.ivars().sender.send(event);
        }
    }
);

pub(super) struct Item {
    status: Retained<NSStatusItem>,
    button: Retained<NSStatusBarButton>,
    summary: Retained<NSMenuItem>,
    // AppKit keeps only weak references to action targets.
    _target: Retained<TideportTrayTarget>,
}

impl Item {
    pub(super) fn new(sender: Sender<TrayEvent>) -> Result<Self> {
        let mtm = MainThreadMarker::new().context("请在主线程创建菜单栏图标")?;
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let summary = NSMenuItem::new(mtm);
        summary.setEnabled(false);
        menu.addItem(&summary);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let target = TideportTrayTarget::alloc(mtm).set_ivars(Commands { sender, menu });
        // SAFETY: Initialize the NSObject superclass once after installing ivars.
        let target: Retained<TideportTrayTarget> = unsafe { msg_send![super(target), init] };
        for (tag, title) in [(1, "显示汐港"), (2, "查看下载任务"), (3, "退出汐港")] {
            let command = NSMenuItem::new(mtm);
            command.setTitle(&NSString::from_str(title));
            command.setTag(tag);
            // SAFETY: menuClick: accepts its NSMenuItem sender, and Item retains the target.
            unsafe {
                command.setTarget(Some(&target));
                command.setAction(Some(sel!(menuClick:)));
            }
            if tag == 3 {
                target.ivars().menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            target.ivars().menu.addItem(&command);
        }

        let bar = NSStatusBar::systemStatusBar();
        let status = bar.statusItemWithLength(NSVariableStatusItemLength);
        let Some(button) = status.button(mtm) else {
            bar.removeStatusItem(&status);
            anyhow::bail!("无法创建菜单栏图标");
        };
        if available!(macos = 11.0)
            && let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("sailboat.fill"),
                Some(ns_string!("汐港")),
            )
        {
            button.setImage(Some(&icon));
            button.setImagePosition(NSCellImagePosition::ImageLeft);
        }
        // SAFETY: statusClick: accepts this NSStatusBarButton as its sender.
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(statusClick:)));
        }
        button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        Ok(Self {
            status,
            button,
            summary,
            _target: target,
        })
    }

    pub(super) fn update(&self, transfers: Transfers) {
        let summary = transfers.summary();
        self.summary.setTitle(&NSString::from_str(&summary));
        self.button.setToolTip(Some(&NSString::from_str(&format!(
            "汐港 Tideport\n{summary}\n点按显示窗口，右键打开菜单"
        ))));
        let mut title = if self.button.image().is_none() {
            String::from("汐港")
        } else {
            String::new()
        };
        if transfers != Transfers::default() {
            title.push_str(&format!(
                " ↓{} ↑{} · {}",
                compact_speed(transfers.down),
                compact_speed(transfers.up),
                transfers.running
            ));
        }
        self.button.setTitle(&NSString::from_str(&title));
    }
}

fn compact_speed(bytes: u64) -> String {
    crate::display::bytes(bytes)
        .replace(' ', "")
        .trim_end_matches('B')
        .to_owned()
}

impl Drop for Item {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.status);
    }
}

pub fn hide(_: &gpui::Window, cx: &gpui::App) {
    cx.hide();
}

pub fn show(window: &gpui::Window, cx: &gpui::App) {
    cx.activate(true);
    window.activate_window();
}

/// Only pass generic counts and event descriptions. Notification Center may
/// show the message on the lock screen. No script or shell is involved.
pub fn notify(message: &str) {
    // The notification framework raises an exception for unbundled binaries.
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let message = message.to_owned();
    let authorized = RcBlock::new(move |granted: Bool, _: *mut NSError| {
        if !granted.as_bool() {
            return;
        }
        let content = UNMutableNotificationContent::new();
        content.setTitle(ns_string!("汐港 Tideport"));
        content.setBody(&NSString::from_str(&message));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSUUID::UUID().UUIDString(),
            &content,
            None,
        );
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, None);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert,
            &authorized,
        );
}
