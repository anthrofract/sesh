use super::{Backend, RawSession};
use crate::config::Window;
use anyhow::Result;
use std::{env, path::Path};

pub struct Rex;

impl Backend for Rex {
    fn exists(&self, _name: &str) -> Result<bool> {
        todo!()
    }

    fn create(
        &self,
        _name: &str,
        _dir: &Path,
        _windows: &[Window],
        _prompt: Option<&str>,
    ) -> Result<()> {
        todo!()
    }

    fn switch(&self, _name: &str) -> Result<()> {
        todo!()
    }

    fn kill(&self, _name: &str) -> Result<()> {
        todo!()
    }

    fn list(&self) -> Result<Vec<RawSession>> {
        todo!()
    }
}

pub fn inside() -> bool {
    env::var_os("REX_BLOCK").is_some()
}
