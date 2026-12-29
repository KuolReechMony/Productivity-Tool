//! Alerts from the server as notifications of the operating system.

use idazmahai_engine::remote::Alert;

/// Shows an alert. It is done on another thread, because the system's notification service may
/// take its time; without one nothing happens, and the alert is still in Notifications.
pub fn show(a: Alert) {
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new().appname("Idazmahai").summary(&a.title).body(&a.body).show();
    });
}
