//! Tiny AppKit bridge: Dock tile image + badge, and a native confirmation alert.

use objc2::rc::Retained;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSImage};
use objc2_foundation::{NSData, NSString};

/// Replace the Dock icon with a PNG (only visible while the app has a Dock presence).
pub fn set_icon(png: &[u8], badge: Option<&str>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let data = NSData::with_bytes(png);
    let img: Option<Retained<NSImage>> = NSImage::initWithData(NSImage::alloc(), &data);
    if let Some(img) = img {
        unsafe { app.setApplicationIconImage(Some(&img)) };
    }
    let tile = app.dockTile();
    let b = badge.map(NSString::from_str);
    tile.setBadgeLabel(b.as_deref());
}

/// Bring the app forward so the popover can take keyboard focus.
pub fn activate() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).activate();
    }
}

/// Modal "Delete / Cancel" alert. Returns true when the user confirmed.
pub fn confirm(title: &str, body: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(body));
    alert.addButtonWithTitle(&NSString::from_str("Delete"));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    NSApplication::sharedApplication(mtm).activate();
    alert.runModal() == NSAlertFirstButtonReturn
}
