use gpui::{AppContext as _, Context, Task};

pub use crate::player::wires::language;
use crate::server::{Client, Reply};
use crate::state::store;

pub fn ask<V: 'static, T: Send + 'static>(
    cx: &mut Context<V>,
    work: impl FnOnce(&Client) -> Reply<T> + Send + 'static,
    then: impl FnOnce(&mut V, Reply<T>, &mut Context<V>) + 'static,
) -> Task<()> {
    let yoru = store::here(cx).read(cx).yoru().clone();
    away(cx, move || work(&yoru), then)
}

pub fn away<V: 'static, T: Send + 'static>(
    cx: &mut Context<V>,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
) -> Task<()> {
    let done = cx.background_spawn(async move { work() });
    cx.spawn(async move |this, cx| {
        let got = done.await;
        this.update(cx, |view, cx| then(view, got, cx)).ok();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_have_names() {
        assert_eq!(language("pt-BR").as_deref(), Some("Portuguese"));
        assert_eq!(language("ENG").as_deref(), Some("English"));
        assert_eq!(language("pol").as_deref(), Some("Polish"));
        assert_eq!(language("qxx").as_deref(), Some("QXX"));
        assert_eq!((language("und"), language(" ")), (None, None));
    }
}
