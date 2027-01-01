use std::collections::HashMap;

use anyhow::{Context as _, Result};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_VIEWPORT, ID3D11BlendState, ID3D11PixelShader, ID3D11SamplerState, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT};

use super::super::film::texture;
use super::super::gpu::{Gpu, Target, View};
use super::super::shade::made;
use super::Size;

const ENTRIES: [&str; 12] =
    ["shrink", "blank", "copy", "look", "count", "keep", "spread", "cut", "halve", "heal", "lift", "put"];

pub struct Sheet {
    pub view: View,
    pub target: Target,
    pub size: Size,
    pub around: Size,
}

unsafe impl Send for Sheet {}
unsafe impl Sync for Sheet {}

impl Sheet {
    pub fn new(gpu: &Gpu, size: Size, around: Size, deep: bool) -> Result<Self> {
        let format = if deep { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_R8G8B8A8_UNORM };
        let texture = texture(gpu, size, format, (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0)?;
        let (mut view, mut target) = (None, None);
        unsafe {
            gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            gpu.device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
        }
        Ok(Self { view: view.context("no view")?, target: target.context("no target")?, size, around })
    }
}

pub struct Brush {
    cover: ID3D11VertexShader,
    colors: HashMap<&'static str, ID3D11PixelShader>,
    even: ID3D11SamplerState,
    over: ID3D11BlendState,
}

pub struct Work<'a> {
    gpu: &'a Gpu,
    brush: &'a Brush,
}

impl Brush {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut blending = D3D11_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let (mut cover, mut even, mut over) = (None, None, None);
        unsafe {
            gpu.device.CreateVertexShader(made("letters/cover")?, None, Some(&mut cover))?;
            gpu.device.CreateSamplerState(&sampler, Some(&mut even))?;
            gpu.device.CreateBlendState(&blending, Some(&mut over))?;
        }
        let mut colors = HashMap::new();
        for entry in ENTRIES {
            let mut color = None;
            unsafe { gpu.device.CreatePixelShader(made(&format!("letters/{entry}"))?, None, Some(&mut color))? };
            colors.insert(entry, color.context("no shader")?);
        }
        Ok(Self {
            cover: cover.context("no shader")?,
            colors,
            even: even.context("no sampler")?,
            over: over.context("no blending")?,
        })
    }

    pub fn work(&self, gpu: &Gpu, work: impl FnOnce(&mut Work<'_>) -> Result<()>) -> Result<()> {
        work(&mut Work { gpu, brush: self })
    }
}

impl Work<'_> {
    pub fn pass(&mut self, entry: &'static str, given: &[&View], target: &Target, size: Size) -> Result<()> {
        let (context, brush) = (&self.gpu.context, self.brush);
        let color = brush.colors.get(entry).context("an unknown step")?;
        let viewport =
            D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1., ..Default::default() };
        let views: Vec<Option<View>> = given.iter().map(|view| Some((*view).clone())).collect();
        unsafe {
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&brush.cover, None);
            context.PSSetShader(color, None);
            context.PSSetSamplers(0, Some(&[Some(brush.even.clone())]));
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.OMSetBlendState((entry == "put").then_some(&brush.over), None, u32::MAX);
            context.RSSetViewports(Some(&[viewport]));
            context.PSSetShaderResources(0, Some(&views));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[None, None, None]));
            context.OMSetBlendState(None, None, u32::MAX);
            context.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
