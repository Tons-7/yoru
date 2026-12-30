mod exit;
mod menu;
mod news;
mod page;
mod sheet;

#[allow(unused_imports)]
pub use exit::ask as ask_exit;
#[allow(unused_imports)]
pub use menu::{Face, menu};
#[allow(unused_imports)]
pub use news::{Teller, open as open_news};
pub use page::People;
