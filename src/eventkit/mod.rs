pub mod convert;

#[cfg(target_os = "macos")]
mod client;

#[cfg(target_os = "macos")]
pub use client::{
    EventKitClient, access_undetermined, count_all_events, count_events_by_marker,
    delete_all_events, delete_events_by_marker, request_access,
};

/// Other platforms have no Calendar.app to ask about.
#[cfg(not(target_os = "macos"))]
pub fn access_undetermined() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn request_access() -> crate::error::Result<()> {
    Err(crate::error::Error::EventKit(
        "Calendar.app is only available on macOS".to_string(),
    ))
}

/// A calendar of Calendar.app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarInfo {
    pub title: String,
    /// The account, e.g. "iCloud".
    pub source: Option<String>,
    pub identifier: String,
    /// Events can be added and changed (allowsContentModifications).
    pub writable: bool,
}

/// List the calendars of Calendar.app, asking for calendar access if needed.
#[cfg(target_os = "macos")]
pub fn list_calendars() -> crate::error::Result<Vec<CalendarInfo>> {
    EventKitClient::list_calendars()
}

#[cfg(not(target_os = "macos"))]
pub fn list_calendars() -> crate::error::Result<Vec<CalendarInfo>> {
    Err(crate::error::Error::EventKit(
        "Calendar.app is only available on macOS".to_string(),
    ))
}
