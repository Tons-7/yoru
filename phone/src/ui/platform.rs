use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use futures::channel::oneshot::{self, Receiver};
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, ClipboardItem, CursorStyle, DummyKeyboardMapper, ForegroundExecutor,
    GestureTuning, Keymap, Menu, MenuItem, OperatingSystem, PathPromptOptions, Platform, PlatformDisplay,
    PlatformGestures, PlatformInfo, PlatformKeyboardLayout, PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem,
    PlatformWindow, ScrollPhysics, Task, ThermalState, WindowAppearance, WindowParams,
};

use super::window::{Pane, PhoneWindow};

pub struct Phone {
    pub pane: Rc<Pane>,
    pub executor: ForegroundExecutor,
    pub text: Arc<dyn PlatformTextSystem>,
}

struct Touches;

impl PlatformGestures for Touches {
    fn tuning(&self) -> GestureTuning {
        GestureTuning { scroll_physics: ScrollPhysics::android(), ..GestureTuning::default() }
    }
}

struct Keys;

impl PlatformKeyboardLayout for Keys {
    fn id(&self) -> &str {
        "android"
    }

    fn name(&self) -> &str {
        "Android"
    }
}

fn missing<T>(what: &str) -> Result<T> {
    Err(anyhow!("{what} is not there on Android yet"))
}

fn told<T>(answer: Result<T>) -> Receiver<Result<T>> {
    let (send, receive) = oneshot::channel();
    send.send(answer).ok();
    receive
}

impl Platform for Phone {
    fn platform_info(&self) -> PlatformInfo {
        PlatformInfo { os: OperatingSystem::Android, target: PlatformTarget::Native }
    }

    fn gestures(&self) -> Option<Rc<dyn PlatformGestures>> {
        Some(Rc::new(Touches))
    }

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.executor.clone()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text.clone()
    }

    fn run(&self, launched: Box<dyn 'static + FnOnce()>) {
        launched();
    }

    fn quit(&self) {
        crate::leave();
    }

    fn restart(&self, _: Option<PathBuf>, _: Vec<OsString>) {}

    fn activate(&self, _: bool) {}

    fn hide(&self) {}

    fn hide_other_apps(&self) {}

    fn unhide_other_apps(&self) {}

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        Vec::new()
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn on_displays_changed(&self, _: Box<dyn FnMut()>) {}

    fn active_window(&self) -> Option<AnyWindowHandle> {
        None
    }

    fn open_window(&self, _: AnyWindowHandle, _: WindowParams) -> Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(PhoneWindow::new(&self.pane)?))
    }

    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }

    fn open_url(&self, link: &str) {
        if crate::server::is_ours(link) {
            crate::follow(link);
        } else if link.starts_with("https://") || link.starts_with("http://") {
            crate::browse(link);
        }
    }

    fn on_open_urls(&self, _: Box<dyn FnMut(Vec<String>)>) {}

    fn register_url_scheme(&self, _: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn prompt_for_paths(&self, asked: PathPromptOptions) -> Receiver<Result<Option<Vec<PathBuf>>>> {
        if asked.files { crate::choose_file() } else { told(missing("choosing a folder")) }
    }

    fn prompt_for_new_path(&self, _: &Path, name: Option<&str>) -> Receiver<Result<Option<PathBuf>>> {
        let folder = crate::outgoing().map_err(|error| anyhow!("There's no room to save here: {error}"));
        told(folder.map(|folder| Some(folder.join(name.unwrap_or("yoru")))))
    }

    fn can_select_mixed_files_and_dirs(&self) -> bool {
        false
    }

    fn reveal_path(&self, _: &Path) {}

    fn open_with_system(&self, _: &Path) {}

    fn on_quit(&self, _: Box<dyn FnMut() -> bool>) {}

    fn on_reopen(&self, _: Box<dyn FnMut()>) {}

    fn on_system_sleep(&self, _: Box<dyn FnMut()>) {}

    fn on_system_wake(&self, _: Box<dyn FnMut()>) {}

    fn set_menus(&self, _: Vec<Menu>, _: &Keymap) {}

    fn set_dock_menu(&self, _: Vec<MenuItem>, _: &Keymap) {}

    fn on_app_menu_action(&self, _: Box<dyn FnMut(&dyn Action)>) {}

    fn on_will_open_app_menu(&self, _: Box<dyn FnMut()>) {}

    fn on_validate_app_menu_command(&self, _: Box<dyn FnMut(&dyn Action) -> bool>) {}

    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }

    fn on_thermal_state_change(&self, _: Box<dyn FnMut()>) {}

    fn prevent_idle_sleep(&self, _: &str) -> Task<Result<ActivityGuard>> {
        Task::ready(missing("keeping the screen on"))
    }

    fn app_path(&self) -> Result<PathBuf> {
        missing("the app's path")
    }

    fn path_for_auxiliary_executable(&self, _: &str) -> Result<PathBuf> {
        missing("a program's path")
    }

    fn set_cursor_style(&self, _: CursorStyle) {}

    fn hide_cursor_until_mouse_moves(&self) {}

    fn is_cursor_visible(&self) -> bool {
        false
    }

    fn should_auto_hide_scrollbars(&self) -> bool {
        true
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        crate::pasted().map(ClipboardItem::new_string)
    }

    fn write_to_clipboard(&self, item: ClipboardItem) {
        if let Some(text) = item.text() {
            crate::copy(&text);
        }
    }

    fn write_credentials(&self, _: &str, _: &str, _: &[u8]) -> Task<Result<()>> {
        Task::ready(missing("saving a password"))
    }

    fn read_credentials(&self, _: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }

    fn delete_credentials(&self, _: &str) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(Keys)
    }

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }

    fn on_keyboard_layout_change(&self, _: Box<dyn FnMut()>) {}
}
