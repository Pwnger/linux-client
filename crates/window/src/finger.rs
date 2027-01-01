//! Whoever may uncover the locked window with a finger. On Linux the reader belongs to `fprintd`, a service of the system;
//! macOS and Windows have their own question, and their programs bring it along.
//!
//! The keys are in memory while the window is locked, or no letter could arrive. So this is a question about the person, not
//! a second lock on the database: whoever can change the memory of the program does not need the finger.

use std::pin::Pin;

pub type Answer = Pin<Box<dyn Future<Output = bool>>>;

#[derive(Clone, Copy)]
pub struct Finger {
    /// There is a reader, and it knows this person.
    pub ready: fn() -> Answer,
    /// Asks the person. The words are for the question of the system. Dropping the answer takes the question back.
    pub ask: fn(&str) -> Answer,
    /// The system asks in a window of its own, and ours is not in front meanwhile.
    pub window: bool,
}

#[cfg(target_os = "linux")]
pub const FPRINTD: Finger = Finger {
    ready: || Box::pin(async { linux::enrolled().await.is_some() }),
    ask: |_| Box::pin(async { linux::verify().await.is_some() }),
    window: false,
};

#[cfg(target_os = "linux")]
mod linux {
    use gtk::prelude::*;
    use gtk::{gio, glib};
    use tokio::sync::{mpsc, oneshot};

    const NAME: &str = "net.reactivated.Fprint";
    /// The reader itself allows any number.
    const TRIES: usize = 3;

    async fn proxy(path: &str, interface: &str) -> Option<gio::DBusProxy> {
        let flags = gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES;
        let bus = gio::BusType::System;
        gio::DBusProxy::for_bus_future(bus, flags, None, NAME, path, interface).await.ok()
    }

    async fn call(to: &gio::DBusProxy, method: &str, with: Option<&str>) -> Option<glib::Variant> {
        let with = with.map(|with| (with,).to_variant());
        // However long it takes: after a time-out nobody would hear that the reader is ours.
        to.call_future(method, with.as_ref(), gio::DBusCallFlags::NONE, i32::MAX).await.ok()
    }

    /// The reader, if it knows a finger of this person.
    pub async fn enrolled() -> Option<gio::DBusProxy> {
        let manager = proxy("/net/reactivated/Fprint/Manager", "net.reactivated.Fprint.Manager");
        let found = call(&manager.await?, "GetDefaultDevice", None).await?;
        let path = found.try_child_value(0)?;
        let device = proxy(path.str()?, "net.reactivated.Fprint.Device").await?;
        // An empty name is the person who runs the program.
        let fingers = call(&device, "ListEnrolledFingers", Some("")).await?;
        (fingers.try_child_value(0)?.n_children() > 0).then_some(device)
    }

    /// The reader is ours until this is dropped: the lock screen of the computer needs it too.
    struct Held(gio::DBusProxy);

    impl Drop for Held {
        fn drop(&mut self) {
            for method in ["VerifyStop", "Release"] {
                let flags = gio::DBusCallFlags::NONE;
                self.0.call(method, None, flags, -1, gio::Cancellable::NONE, |_| ());
            }
        }
    }

    /// `Some` if the finger was recognised.
    pub async fn verify() -> Option<()> {
        let device = enrolled().await?;
        // Whoever asked may leave while the reader is still opening. It becomes ours all the same, and then it is let go.
        let (give, taken) = oneshot::channel();
        glib::spawn_future_local(async move {
            if call(&device, "Claim", Some("")).await.is_some() {
                let _ = give.send(Held(device));
            }
        });
        let device = taken.await.ok()?;
        let (tell, mut told) = mpsc::unbounded_channel::<String>();
        let gone = tell.clone();
        device.0.connect_g_signal(move |_, _, signal, with| {
            if signal == "VerifyStatus" {
                let result = with.try_child_value(0).and_then(|result| result.get::<String>());
                let _ = tell.send(result.unwrap_or_default());
            }
        });
        // The service has stopped or started anew, and knows nothing of our question.
        device.0.connect_g_name_owner_notify(move |_| _ = gone.send("verify-disconnected".into()));
        for _ in 0..TRIES {
            call(&device.0, "VerifyStart", Some("any")).await?;
            loop {
                match told.recv().await?.as_str() {
                    "verify-match" => return Some(()),
                    "verify-no-match" => break,
                    "verify-disconnected" | "verify-unknown-error" => return None,
                    // Too short, too fast, off the middle: it goes on listening by itself.
                    _ => {}
                }
            }
            call(&device.0, "VerifyStop", None).await?;
        }
        None
    }
}
