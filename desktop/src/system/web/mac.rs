use std::cell::Cell;
use std::path::Path;
use std::ptr::NonNull;

use anyhow::{Context as _, Result};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSColor, NSEvent, NSEventMask, NSResponder, NSView};
use objc2_foundation::{NSError, NSHTTPURLResponse, NSPoint, NSRect, NSSize, NSString, NSURL};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKFrameInfo, WKFullscreenState, WKMediaCaptureType, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy,
    WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};

use super::{Area, Page, Told};
use crate::system::Post;

const ESCAPE: u16 = 53;
const FORWARD: usize = 1;
const SOUNDS: &str = "autoplay=1&amp;";
const SILENT: &str = "autoplay=1&amp;mute=1&amp;";

struct Ears {
    own: String,
    post: Post<Told>,
    first: Cell<bool>,
    answered: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "YoruWebEars"]
    #[ivars = Ears]
    struct Listener;

    impl Listener {
        #[unsafe(method(_webView:takeFocus:))]
        fn leaves(&self, _: &WKWebView, way: usize) {
            self.ivars().post.send(Told::Out { forward: way == FORWARD });
        }
    }

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl WKNavigationDelegate for Listener {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn goes(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            decide: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let whole_page = unsafe { action.targetFrame().is_some_and(|frame| frame.isMainFrame()) };
            let address = address_of(action);
            let stays = !whole_page || address == self.ivars().own || address == "about:blank";
            if stays {
                decide.call((WKNavigationActionPolicy::Allow,));
            } else {
                decide.call((WKNavigationActionPolicy::Cancel,));
                self.ivars().post.send(Told::Outside(address));
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn answers(
            &self,
            _: &WKWebView,
            answer: &WKNavigationResponse,
            decide: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            if unsafe { !answer.isForMainFrame() }
                && !self.ivars().answered.get()
                && let Ok(response) = unsafe { answer.response() }.downcast::<NSHTTPURLResponse>()
            {
                match response.statusCode() {
                    200..400 => self.ivars().answered.set(true),
                    status => self.once(Told::Broken(format!("the page did not load: {status}"))),
                }
            }
            decide.call((if unsafe { answer.canShowMIMEType() } {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn arrives(&self, _: &WKWebView, _: Option<&WKNavigation>) {
            let answered = self.ivars().answered.get();
            self.once(if answered { Told::Shown } else { Told::Broken("the page did not load".into()) });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn does_not_begin(&self, _: &WKWebView, _: Option<&WKNavigation>, error: &NSError) {
            self.once(Told::Broken(error.localizedDescription().to_string()));
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn does_not_arrive(&self, _: &WKWebView, _: Option<&WKNavigation>, error: &NSError) {
            self.once(Told::Broken(error.localizedDescription().to_string()));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn stops(&self, _: &WKWebView) {
            self.ivars().post.send(Told::Broken("the web view stopped".into()));
        }
    }

    unsafe impl WKUIDelegate for Listener {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn opens(
            &self,
            _: &WKWebView,
            _: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            self.ivars().post.send(Told::Outside(address_of(action)));
            None
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn asks(
            &self,
            _: &WKWebView,
            _: &WKSecurityOrigin,
            _: &WKFrameInfo,
            _: WKMediaCaptureType,
            decide: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
        }
    }
);

impl Listener {
    fn once(&self, told: Told) {
        if self.ivars().first.replace(false) {
            self.ivars().post.send(told);
        }
    }
}

fn address_of(action: &WKNavigationAction) -> String {
    let address = unsafe { action.request() }.URL().and_then(|address| address.absoluteString());
    address.map(|address| address.to_string()).unwrap_or_default()
}

pub fn ready() -> bool {
    true
}

pub struct Web {
    host: Retained<NSView>,
    view: Retained<WKWebView>,
    keys: Option<Retained<AnyObject>>,
    area: Cell<Area>,
    _listener: Retained<Listener>,
}

fn holds_keys(view: &WKWebView) -> bool {
    let holder: Option<Retained<NSResponder>> = view.window().and_then(|window| window.firstResponder());
    holder.and_then(|holder| holder.downcast::<NSView>().ok()).is_some_and(|holder| holder.isDescendantOf(view))
}

fn fills_the_screen(view: &WKWebView) -> bool {
    unsafe { view.fullscreenState() != WKFullscreenState::NotInFullscreen }
}

fn listen_for_escape(view: &Retained<WKWebView>, post: Post<Told>) -> Option<Retained<AnyObject>> {
    let view = view.clone();
    let hear = RcBlock::new(move |event: NonNull<NSEvent>| {
        let leaves = unsafe { event.as_ref() }.keyCode() == ESCAPE && holds_keys(&view) && !fills_the_screen(&view);
        if leaves {
            post.send(Told::Leave);
            return std::ptr::null_mut();
        }
        event.as_ptr()
    });
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &hear) }
}

impl Web {
    pub fn open(window: isize, _: &Path, page: Page, post: Post<Told>) -> Result<Self> {
        let main = MainThreadMarker::new().context("not on the main thread")?;
        let host = unsafe { Retained::retain(window as *mut NSView) }.context("no window")?;
        let address = NSURL::URLWithString(&NSString::from_str(&page.address)).context("no address")?;
        let html = if page.quiet { page.html.replace(SOUNDS, SILENT) } else { page.html };
        let ears = Ears { own: page.address, post: post.clone(), first: Cell::new(true), answered: Cell::default() };
        let listener = Listener::alloc(main).set_ivars(ears);
        let listener: Retained<Listener> = unsafe { msg_send![super(listener), init] };
        let view = unsafe {
            let how = WKWebViewConfiguration::new(main);
            how.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::empty());
            let likes = how.preferences();
            likes.setElementFullscreenEnabled(true);
            likes.setTabFocusesLinks(true);
            let view = WKWebView::alloc(main);
            let view: Retained<WKWebView> = msg_send![view, initWithFrame: NSRect::ZERO, configuration: &*how];
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*listener)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*listener)));
            view.setUnderPageBackgroundColor(Some(&NSColor::blackColor()));
            view.setAllowsMagnification(false);
            view.setAllowsBackForwardNavigationGestures(false);
            view
        };
        view.setHidden(true);
        host.addSubview(&view);
        let keys = listen_for_escape(&view, post);
        unsafe { view.loadHTMLString_baseURL(&NSString::from_str(&html), Some(&address)) };
        Ok(Self { host, view, keys, area: Cell::default(), _listener: listener })
    }

    fn in_front(&self) -> bool {
        self.host.window().is_some_and(|window| window.isKeyWindow())
    }

    pub fn lay(&self, area: Area) {
        if self.area.get() == area || fills_the_screen(&self.view) {
            return;
        }
        self.area.set(area);
        let scale = self.host.window().map_or(1., |window| window.backingScaleFactor());
        let side = |dots: i32| f64::from(dots) / scale;
        let (left, top, width, height) = (side(area.0), side(area.1), side(area.2.max(0)), side(area.3.max(0)));
        let bottom_up = self.host.bounds().size.height - top - height;
        let top = if self.host.isFlipped() { top } else { bottom_up };
        self.view.setFrame(NSRect::new(NSPoint::new(left, top), NSSize::new(width, height)));
    }

    pub fn show(&self, visible: bool) {
        if self.view.isHidden() == visible && !fills_the_screen(&self.view) {
            self.view.setHidden(!visible);
        }
    }

    pub fn moved(&self) {}

    pub fn enter(&self) {
        if self.in_front()
            && let Some(window) = self.host.window()
        {
            window.makeFirstResponder(Some(&self.view));
        }
    }

    pub fn leave(&self) {
        if self.in_front()
            && let Some(window) = self.host.window()
        {
            window.makeFirstResponder(Some(&self.host));
        }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.leave();
        unsafe {
            if let Some(keys) = self.keys.take() {
                NSEvent::removeMonitor(&keys);
            }
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.view.closeAllMediaPresentationsWithCompletionHandler(None);
            self.view.stopLoading();
            self.view.loadHTMLString_baseURL(&NSString::new(), None);
        }
        self.view.removeFromSuperview();
    }
}
