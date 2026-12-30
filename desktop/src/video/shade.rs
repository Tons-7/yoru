use anyhow::{Context as _, Result};

const MADE: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/shaders.rs"));

pub fn made(name: &str) -> Result<&'static [u8]> {
    let found = MADE.iter().find(|(known, _)| *known == name);
    found.map(|(_, code)| *code).with_context(|| format!("no shader called {name}"))
}

#[cfg(test)]
pub fn compile(source: &str, entry: windows::core::PCSTR, model: windows::core::PCSTR) -> Result<Vec<u8>> {
    use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};

    let mut code = None;
    let flags = D3DCOMPILE_OPTIMIZATION_LEVEL3;
    unsafe {
        D3DCompile(source.as_ptr().cast(), source.len(), None, None, None, entry, model, flags, 0, &mut code, None)?;
        let code = code.context("no picture code")?;
        Ok(std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize()).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use windows::core::s;

    use super::*;

    #[test]
    fn shaders_come_ready_with_the_app() {
        let fresh = compile(include_str!("film.hlsl"), s!("color"), s!("ps_5_0")).unwrap();
        assert!(made("film/color").unwrap() == fresh);
        assert!(MADE.iter().all(|(_, code)| code.starts_with(b"DXBC")));
        assert!(made("film/other").is_err());
    }
}
