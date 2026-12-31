#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    Shown,
    Broken(String),
    Full(bool),
    Leave,
    Out { forward: bool },
    Outside(String),
}

#[derive(Clone, Debug)]
pub struct Page {
    pub address: String,
    pub html: String,
    pub quiet: bool,
}

pub type Area = (i32, i32, i32, i32);

pub use here::{Web, ready};

#[cfg(windows)]
mod here {
    use std::cell::{Cell, RefCell};
    use std::path::Path;
    use std::rc::Rc;

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_COLOR, COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
        COREWEBVIEW2_MOVE_FOCUS_REASON, COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS,
        COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, COREWEBVIEW2_PERMISSION_STATE_DENY,
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
        CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2,
        ICoreWebView2_8, ICoreWebView2Controller, ICoreWebView2Controller2, ICoreWebView2Environment,
        ICoreWebView2EnvironmentOptions, ICoreWebView2Settings3, ICoreWebView2Settings4,
    };
    use webview2_com::{
        AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
        CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, MoveFocusRequestedEventHandler, NavigationCompletedEventHandler,
        NavigationStartingEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
        ProcessFailedEventHandler, WebResourceRequestedEventHandler, take_pwstr,
    };
    use windows::Win32::Foundation::{E_UNEXPECTED, HWND, RECT};
    use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::{BOOL, Error, HSTRING, Interface as _, PCWSTR, PWSTR, Result, w};

    use super::{Area, Page, Told};
    use crate::system::Post;

    const PLAYS_AT_ONCE: &str = "--autoplay-policy=no-user-gesture-required";

    pub fn ready() -> bool {
        let mut version = PWSTR::null();
        let found = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) };
        found.is_ok() && !version.is_null() && !take_pwstr(version).is_empty()
    }

    struct Inner {
        window: HWND,
        page: Page,
        post: Post<Told>,
        area: Cell<Area>,
        visible: Cell<bool>,
        closed: Cell<bool>,
        controller: RefCell<Option<ICoreWebView2Controller>>,
    }

    pub struct Web(Rc<Inner>);

    fn missing() -> Error {
        Error::from_hresult(E_UNEXPECTED)
    }

    fn rect((left, top, width, height): Area) -> RECT {
        RECT { left, top, right: left + width.max(0), bottom: top + height.max(0) }
    }

    fn full(web: &ICoreWebView2) -> bool {
        let mut full = BOOL::default();
        unsafe { web.ContainsFullScreenElement(&mut full) }.is_ok() && full.as_bool()
    }

    impl Inner {
        fn in_front(&self) -> bool {
            unsafe { GetForegroundWindow() == self.window }
        }

        fn made(self: &Rc<Self>, environment: &ICoreWebView2Environment) -> Result<()> {
            let inner = self.clone();
            let environment_too = environment.clone();
            let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
                let controller = result.and_then(|()| controller.ok_or_else(missing));
                let made = controller.and_then(|controller| {
                    if inner.closed.get() {
                        return unsafe { controller.Close() };
                    }
                    let begun = inner.begin(&environment_too, &controller);
                    inner.controller.replace(Some(controller));
                    begun
                });
                inner.say(made);
                Ok(())
            }));
            unsafe { environment.CreateCoreWebView2Controller(self.window, &handler) }
        }

        fn say(&self, result: Result<()>) {
            if let Err(error) = result {
                self.post.send(Told::Broken(error.to_string()));
            }
        }

        fn begin(
            self: &Rc<Self>,
            environment: &ICoreWebView2Environment,
            controller: &ICoreWebView2Controller,
        ) -> Result<()> {
            unsafe {
                let web = controller.CoreWebView2()?;
                let black = COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 };
                controller.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(black)?;
                controller.SetBounds(rect(self.area.get()))?;
                controller.SetIsVisible(self.visible.get())?;

                let settings = web.Settings()?;
                settings.SetAreDevToolsEnabled(false)?;
                settings.SetAreDefaultContextMenusEnabled(false)?;
                settings.SetIsStatusBarEnabled(false)?;
                settings.SetIsZoomControlEnabled(false)?;
                settings.SetAreHostObjectsAllowed(false)?;
                settings.SetIsWebMessageEnabled(false)?;
                settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
                let filling = settings.cast::<ICoreWebView2Settings4>()?;
                filling.SetIsPasswordAutosaveEnabled(false)?;
                filling.SetIsGeneralAutofillEnabled(false)?;
                web.cast::<ICoreWebView2_8>()?.SetIsMuted(self.page.quiet)?;

                self.listen(controller, &web)?;
                self.answer(environment, &web)?;
                web.Navigate(&HSTRING::from(&self.page.address))
            }
        }

        unsafe fn answer(&self, environment: &ICoreWebView2Environment, web: &ICoreWebView2) -> Result<()> {
            let (html, environment, mut token) = (self.page.html.clone(), environment.clone(), 0);
            let answers = WebResourceRequestedEventHandler::create(Box::new(move |_, asked| {
                let page = unsafe { SHCreateMemStream(Some(html.as_bytes())) }.ok_or_else(missing)?;
                let kind = w!("Content-Type: text/html; charset=utf-8");
                let answer = unsafe { environment.CreateWebResourceResponse(&page, 200, w!("OK"), kind)? };
                unsafe { asked.ok_or_else(missing)?.SetResponse(&answer) }
            }));
            unsafe {
                web.AddWebResourceRequestedFilter(
                    &HSTRING::from(&self.page.address),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
                )?;
                web.add_WebResourceRequested(&answers, &mut token)
            }
        }

        unsafe fn listen(self: &Rc<Self>, controller: &ICoreWebView2Controller, web: &ICoreWebView2) -> Result<()> {
            let mut token = 0;
            let (post, own) = (self.post.clone(), self.page.address.clone());
            let going = NavigationStartingEventHandler::create(Box::new(move |_, going| {
                let going = going.ok_or_else(missing)?;
                let mut address = PWSTR::null();
                unsafe { going.Uri(&mut address)? };
                let address = take_pwstr(address);
                if address != own {
                    unsafe { going.SetCancel(true)? };
                    post.send(Told::Outside(address));
                }
                Ok(())
            }));
            unsafe { web.add_NavigationStarting(&going, &mut token)? };

            let (post, first) = (self.post.clone(), Cell::new(true));
            let arrived = NavigationCompletedEventHandler::create(Box::new(move |_, arrived| {
                if !first.replace(false) {
                    return Ok(());
                }
                let mut fine = BOOL::default();
                unsafe { arrived.ok_or_else(missing)?.IsSuccess(&mut fine)? };
                post.send(if fine.as_bool() { Told::Shown } else { Told::Broken("the page did not load".into()) });
                Ok(())
            }));
            unsafe { web.add_FrameNavigationCompleted(&arrived, &mut token)? };

            let post = self.post.clone();
            let opens = NewWindowRequestedEventHandler::create(Box::new(move |_, wanted| {
                let wanted = wanted.ok_or_else(missing)?;
                let mut address = PWSTR::null();
                unsafe {
                    wanted.SetHandled(true)?;
                    wanted.Uri(&mut address)?;
                }
                post.send(Told::Outside(take_pwstr(address)));
                Ok(())
            }));
            unsafe { web.add_NewWindowRequested(&opens, &mut token)? };

            let asks = PermissionRequestedEventHandler::create(Box::new(move |_, asked| unsafe {
                asked.ok_or_else(missing)?.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
            }));
            unsafe { web.add_PermissionRequested(&asks, &mut token)? };

            let post = self.post.clone();
            let grows = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |web, _| {
                post.send(Told::Full(web.is_some_and(|web| full(&web))));
                Ok(())
            }));
            unsafe { web.add_ContainsFullScreenElementChanged(&grows, &mut token)? };

            let post = self.post.clone();
            let fails = ProcessFailedEventHandler::create(Box::new(move |_, failed| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                unsafe { failed.ok_or_else(missing)?.ProcessFailedKind(&mut kind)? };
                if [
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                ]
                .contains(&kind)
                {
                    post.send(Told::Broken("the web view stopped".into()));
                }
                Ok(())
            }));
            unsafe { web.add_ProcessFailed(&fails, &mut token)? };

            let (post, shown) = (self.post.clone(), web.clone());
            let keys = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, pressed| {
                let pressed = pressed.ok_or_else(missing)?;
                let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
                unsafe {
                    pressed.KeyEventKind(&mut kind)?;
                    pressed.VirtualKey(&mut key)?;
                }
                if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && key == u32::from(VK_ESCAPE.0) && !full(&shown) {
                    unsafe { pressed.SetHandled(true)? };
                    post.send(Told::Leave);
                }
                Ok(())
            }));
            unsafe { controller.add_AcceleratorKeyPressed(&keys, &mut token)? };

            let post = self.post.clone();
            let leaves = MoveFocusRequestedEventHandler::create(Box::new(move |_, asked| {
                let asked = asked.ok_or_else(missing)?;
                let mut reason = COREWEBVIEW2_MOVE_FOCUS_REASON::default();
                unsafe {
                    asked.Reason(&mut reason)?;
                    asked.SetHandled(true)?;
                }
                post.send(Told::Out { forward: reason != COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS });
                Ok(())
            }));
            unsafe { controller.add_MoveFocusRequested(&leaves, &mut token) }
        }
    }

    impl Web {
        pub fn open(window: isize, folder: &Path, page: Page, post: Post<Told>) -> Result<Self> {
            let inner = Rc::new(Inner {
                window: HWND(window as *mut _),
                page,
                post,
                area: Cell::default(),
                visible: Cell::new(false),
                closed: Cell::new(false),
                controller: RefCell::default(),
            });
            let options = CoreWebView2EnvironmentOptions::default();
            unsafe { options.set_additional_browser_arguments(PLAYS_AT_ONCE.into()) };
            let options = ICoreWebView2EnvironmentOptions::from(options);
            let own = inner.clone();
            let handler =
                CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
                    if !own.closed.get() {
                        let environment = result.and_then(|()| environment.ok_or_else(missing));
                        own.say(environment.and_then(|environment| own.made(&environment)));
                    }
                    Ok(())
                }));
            let folder = HSTRING::from(folder);
            unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, &options, &handler)? };
            Ok(Self(inner))
        }

        fn with(&self, act: impl FnOnce(&ICoreWebView2Controller) -> Result<()>) {
            let controller = self.0.controller.borrow().clone();
            if let Some(Err(error)) = controller.map(|controller| act(&controller)) {
                eprintln!("web view: {error}");
            }
        }

        pub fn lay(&self, area: Area) {
            if self.0.area.replace(area) != area {
                self.with(|controller| unsafe { controller.SetBounds(rect(area)) });
            }
        }

        pub fn show(&self, visible: bool) {
            if self.0.visible.replace(visible) != visible {
                self.with(|controller| unsafe { controller.SetIsVisible(visible) });
            }
        }

        pub fn moved(&self) {
            self.with(|controller| unsafe { controller.NotifyParentWindowPositionChanged() });
        }

        pub fn enter(&self) {
            if self.0.in_front() {
                self.with(|controller| unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) });
            }
        }

        pub fn leave(&self) {
            if self.0.in_front() {
                let _ = unsafe { SetFocus(Some(self.0.window)) };
            }
        }
    }

    impl Drop for Web {
        fn drop(&mut self) {
            self.0.closed.set(true);
            self.leave();
            if let Some(controller) = self.0.controller.take() {
                let _ = unsafe { controller.Close() };
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "web/mac.rs"]
mod here;

#[cfg(any(target_os = "linux", target_os = "android"))]
mod here {
    use std::path::Path;

    use super::{Area, Page, Told};
    use crate::system::Post;

    pub struct Web;

    pub fn ready() -> bool {
        false
    }

    impl Web {
        pub fn open(_: isize, _: &Path, _: Page, _: Post<Told>) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }

        pub fn lay(&self, _: Area) {}

        pub fn show(&self, _: bool) {}

        pub fn moved(&self) {}

        pub fn enter(&self) {}

        pub fn leave(&self) {}
    }
}
