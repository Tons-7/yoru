use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, define_class, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSSet, NSString, NSURL};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationAttachment, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationDismissActionIdentifier, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::super::Post;
use super::super::link::SCHEME;
use super::{Button, Click, Notice};

const LINK: &str = "link";
const ANSWERS_WITHIN: Duration = Duration::from_secs(3);

type Known = Arc<Mutex<HashSet<String>>>;

enum Way {
    Clicks(Post<Click>),
    Links(Post<Vec<String>>),
}

struct Ears {
    way: Way,
    known: Known,
}

thread_local! {
    static EARLY: RefCell<Option<Retained<Listener>>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "YoruNoticeEars"]
    #[ivars = Ears]
    struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl UNUserNotificationCenterDelegate for Listener {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn arrives(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let whole = UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound;
            done.call((whole,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            self.hear(response);
            done.call(());
        }
    }
);

impl Listener {
    fn new(ears: Ears) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ears);
        unsafe { msg_send![super(this), init] }
    }

    fn hear(&self, response: &UNNotificationResponse) {
        let pressed = response.actionIdentifier();
        if *pressed == *unsafe { UNNotificationDismissActionIdentifier } {
            return;
        }
        let request = response.notification().request();
        let tag = request.identifier().to_string();
        if let Way::Clicks(post) = &self.ivars().way
            && known(&self.ivars().known, |tags| tags.remove(&tag))
        {
            post.send(Click { tag, button: Button::read(&pressed.to_string()) });
            return;
        }
        let link = request.content().userInfo().objectForKey(&NSString::from_str(LINK));
        let link = link.and_then(|link| link.downcast::<NSString>().ok()).map(|link| link.to_string());
        let Some(link) = link.filter(|link| link.starts_with(SCHEME)) else { return };
        if let Way::Links(post) = &self.ivars().way {
            post.send(vec![link]);
        } else if let Some(link) = NSURL::URLWithString(&NSString::from_str(&link)) {
            NSWorkspace::sharedWorkspace().openURL(&link);
        }
    }
}

pub fn hear_early(links: Post<Vec<String>>) {
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let listener = Listener::new(Ears { way: Way::Links(links), known: Known::default() });
    let center = UNUserNotificationCenter::currentNotificationCenter();
    center.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
    EARLY.set(Some(listener));
}

fn known<T>(known: &Known, act: impl FnOnce(&mut HashSet<String>) -> T) -> T {
    act(&mut known.lock().unwrap_or_else(PoisonError::into_inner))
}

pub struct Notices {
    center: Retained<UNUserNotificationCenter>,
    links: bool,
    known: Known,
    kinds: BTreeMap<String, Retained<UNNotificationCategory>>,
    _listener: Option<Retained<Listener>>,
}

impl Notices {
    pub fn new(post: Post<Click>, links: bool) -> Result<Self> {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            bail!("alerts on a Mac need Yoru.app, this copy was started without it");
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let known = Known::default();
        let listener = (!links).then(|| {
            let listener = Listener::new(Ears { way: Way::Clicks(post), known: known.clone() });
            center.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
            EARLY.take();
            let wanted = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
            let answered = RcBlock::new(|_: Bool, error: *mut NSError| {
                if let Some(error) = unsafe { error.as_ref() } {
                    eprintln!("alerts: {}", error.localizedDescription());
                }
            });
            center.requestAuthorizationWithOptions_completionHandler(wanted, &answered);
            listener
        });
        Ok(Self { center, links, known, kinds: BTreeMap::new(), _listener: listener })
    }

    pub fn allowed(&self) -> bool {
        let (tell, told) = sync_channel(1);
        let answered = RcBlock::new(move |settings: std::ptr::NonNull<UNNotificationSettings>| {
            let _ = tell.try_send(unsafe { settings.as_ref() }.authorizationStatus());
        });
        self.center.getNotificationSettingsWithCompletionHandler(&answered);
        let status = told.recv_timeout(ANSWERS_WITHIN);
        status.is_ok_and(|status| {
            [UNAuthorizationStatus::Authorized, UNAuthorizationStatus::Provisional].contains(&status)
        })
    }

    fn kind(&mut self, buttons: &[Button]) -> Retained<NSString> {
        let ids: Vec<_> = buttons.iter().map(|button| button.id()).collect();
        let name = ids.join("+");
        let kind = NSString::from_str(&name);
        if !self.kinds.contains_key(&name) {
            let actions: Vec<_> = buttons
                .iter()
                .map(|button| {
                    let (id, label) = (NSString::from_str(button.id()), NSString::from_str(button.label()));
                    let quietly = UNNotificationActionOptions::empty();
                    UNNotificationAction::actionWithIdentifier_title_options(&id, &label, quietly)
                })
                .collect();
            let made = UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
                &kind,
                &NSArray::from_retained_slice(&actions),
                &NSArray::new(),
                UNNotificationCategoryOptions::empty(),
            );
            self.kinds.insert(name, made);
            let all: Vec<_> = self.kinds.values().cloned().collect();
            self.center.setNotificationCategories(&NSSet::from_retained_slice(&all));
        }
        kind
    }

    pub fn show(&mut self, notice: &Notice) -> Result<()> {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        if !notice.quiet {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        if !notice.buttons.is_empty() {
            content.setCategoryIdentifier(&self.kind(&notice.buttons));
        }
        let link = NSString::from_str(&notice.link.address());
        let more: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[&*NSString::from_str(LINK)], &[AsRef::<AnyObject>::as_ref(&*link)]);
        unsafe { content.setUserInfo(more.cast_unchecked()) };
        if let Some(picture) = notice.picture.as_deref() {
            match attached(picture) {
                Ok(picture) => content.setAttachments(&NSArray::from_retained_slice(&[picture])),
                Err(error) => eprintln!("alert picture: {error}"),
            }
        }
        let name = NSString::from_str(&notice.tag);
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&name, &content, None);
        let (tell, told) = sync_channel(1);
        let added = RcBlock::new(move |error: *mut NSError| {
            let error = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
            if let Some(error) = &error {
                eprintln!("alert: {error}");
            }
            let _ = tell.try_send(error);
        });
        self.center.addNotificationRequest_withCompletionHandler(&request, Some(&added));
        if self.links {
            return match told.recv_timeout(ANSWERS_WITHIN).context("the Mac did not answer")? {
                Some(error) => Err(anyhow!(error)),
                None => Ok(()),
            };
        }
        known(&self.known, |tags| tags.insert(notice.tag.clone()));
        Ok(())
    }

    pub fn close(&mut self, tag: &str) -> Result<()> {
        known(&self.known, |tags| tags.remove(tag));
        self.take_away(&[tag.into()]);
        Ok(())
    }

    fn take_away(&self, tags: &[String]) {
        let names: Vec<_> = tags.iter().map(|tag| NSString::from_str(tag)).collect();
        self.center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&names));
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        if self.links {
            return;
        }
        let left: Vec<_> = known(&self.known, |tags| tags.drain().collect());
        self.take_away(&left);
        self.center.setDelegate(None);
    }
}

fn attached(picture: &Path) -> Result<Retained<UNNotificationAttachment>> {
    let name = picture.file_name().context("no name")?.to_string_lossy();
    let copy = std::env::temp_dir().join(format!("yoru-{}-{name}", std::process::id()));
    std::fs::copy(picture, &copy)?;
    let place = NSURL::fileURLWithPath(&NSString::from_str(copy.to_str().context("odd name")?));
    let made =
        unsafe { UNNotificationAttachment::attachmentWithIdentifier_URL_options_error(&NSString::new(), &place, None) };
    made.map_err(|error| {
        let _ = std::fs::remove_file(&copy);
        anyhow!(error.localizedDescription().to_string())
    })
}
