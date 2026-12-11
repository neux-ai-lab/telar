//! Native macOS notifications through UserNotifications, for the packaged app.
//!
//! Telar asks for permission the first time it has something to say, so macOS
//! shows its prompt for Telar (not for a helper). Each notification carries
//! its `telar://focus` URL in `userInfo`; a click reaches the delegate, which
//! hands that URL to the window like any other `telar://` link, also when the
//! click launched Telar.
use super::{Notification, Ordering};
use block2::RcBlock;
use futures::channel::mpsc::UnboundedSender;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, define_class, msg_send};
use objc2_foundation::{NSDictionary, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

/// `userInfo` key holding the notification's `telar://focus` URL.
const URL_KEY: &str = "url";

/// Where clicked notifications send their URL.
static CLICKS: OnceLock<UnboundedSender<String>> = OnceLock::new();
/// macOS refused authorization; the app has not said so yet.
static DENIED: AtomicBool = AtomicBool::new(false);
/// Whether the denial was already reported this session.
static DENIED_REPORTED: AtomicBool = AtomicBool::new(false);

pub(super) fn take_denied_notice() -> bool {
    DENIED.load(Ordering::Relaxed) && !DENIED_REPORTED.swap(true, Ordering::Relaxed)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "TelarNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Telar posts natively only while its window is not active, but the
        /// app can still be frontmost (another Telar window, a sheet): show it.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion
                .call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let info = response.notification().request().content().userInfo();
            let url = info
                .objectForKey(&NSString::from_str(URL_KEY))
                .and_then(|value| value.downcast::<NSString>().ok())
                .map(|url| url.to_string());
            if let (Some(url), Some(clicks)) = (url, CLICKS.get()) {
                let _ = clicks.unbounded_send(url);
            }
            completion.call(());
        }
    }
);

impl Delegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Installs the delegate that receives clicks. The center keeps only a weak
/// reference, so the delegate lives for the rest of the process.
pub(super) fn install_delegate(sender: UnboundedSender<String>) {
    if CLICKS.set(sender).is_err() {
        return;
    }
    let delegate = Delegate::new();
    UNUserNotificationCenter::currentNotificationCenter()
        .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    std::mem::forget(delegate);
}

/// Posts `n`, asking for authorization first. macOS prompts only while the
/// user has not decided; afterwards the request answers at once.
pub(super) fn post(n: &Notification) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&n.title));
    content.setBody(&NSString::from_str(&n.body));
    content.setThreadIdentifier(&NSString::from_str(&n.group));
    if let Some(url) = &n.open {
        let key = NSString::from_str(URL_KEY);
        let value = NSString::from_str(url);
        let info = NSDictionary::<NSString, NSString>::from_slices(&[&*key], &[&*value]);
        // SAFETY: userInfo takes a property-list dictionary; NSString keys and
        // values are property-list types.
        unsafe { content.setUserInfo(Retained::cast_unchecked::<NSDictionary>(info).as_ref()) };
    }
    // Same identifier as the earlier notification of this terminal: macOS
    // replaces it instead of stacking another.
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&n.group),
        &content,
        None,
    );
    let authorized = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        if !granted.as_bool() {
            DENIED.store(true, Ordering::Relaxed);
            eprintln!("telar: macOS notifications are off for Telar");
            return;
        }
        DENIED.store(false, Ordering::Relaxed);
        let posted = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                eprintln!("telar: macOS did not accept the notification");
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, Some(&posted));
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &authorized,
        );
}
