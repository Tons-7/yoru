use anyhow::{Context as _, Result};

use super::super::Post;
use super::super::shell::{self, Alert, Shell};
use super::{Click, Notice};

pub struct Notices;

impl Notices {
    pub fn new(_: Post<Click>, _: bool) -> Result<Self> {
        Ok(Self)
    }

    fn shell() -> Result<&'static Shell> {
        shell::get().context("this phone's alerts aren't ready")
    }

    pub fn allowed(&self) -> bool {
        Self::shell().is_ok_and(|shell| (shell.alerts)())
    }

    pub fn show(&mut self, notice: &Notice) -> Result<()> {
        let picture = notice.picture.as_deref().and_then(|picture| picture.to_str());
        (Self::shell()?.alert)(&Alert {
            tag: notice.tag.clone(),
            title: notice.title.clone(),
            body: notice.body.clone(),
            link: notice.link.address(),
            picture: picture.unwrap_or_default().into(),
        });
        Ok(())
    }

    pub fn close(&mut self, tag: &str) -> Result<()> {
        (Self::shell()?.unalert)(tag);
        Ok(())
    }
}
