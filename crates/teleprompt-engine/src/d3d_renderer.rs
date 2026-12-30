use anyhow::{Context, Result};
use std::ffi::c_void;
use std::mem::size_of;
use teleprompt_ipc::{RotationDegrees, ScalingMode, TransformConfig};
use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D11_SRV_DIMENSION_TEXTURE2D, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_WRITE_DISCARD, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT,
    D3D11_CPU_ACCESS_WRITE,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;

const HLSL_SHADER: &str = r#"
cbuffer TransformParams : register(b0) {
    float2 out_size;
    float2 draw_size;
    uint horiz_mirror;
    uint vert_flip;
    uint rotation_idx; // 0=0, 1=90, 2=180, 3=270
    uint black_screen;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    // Full-screen triangle covering NDC [-1, 1]
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv = uv;
    return o;
}

Texture2D src_tex : register(t0);
SamplerState lin_samp : register(s0);

float4 PSMain(VSOut inp) : SV_TARGET {
    if (black_screen != 0) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }

    float2 safe_draw = max(draw_size, float2(1.0, 1.0));
    float2 p = (inp.uv - 0.5) * (out_size / safe_draw) + 0.5;

    if (p.x < 0.0 || p.x > 1.0 || p.y < 0.0 || p.y > 1.0) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }

    if (horiz_mirror != 0) {
        p.x = 1.0 - p.x;
    }
    if (vert_flip != 0) {
        p.y = 1.0 - p.y;
    }

    float2 src_uv = p;
    if (rotation_idx == 1) {
        src_uv = float2(p.y, 1.0 - p.x);
    } else if (rotation_idx == 2) {
        src_uv = float2(1.0 - p.x, 1.0 - p.y);
    } else if (rotation_idx == 3) {
        src_uv = float2(1.0 - p.y, p.x);
    }

    return src_tex.Sample(lin_samp, src_uv);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct TransformCBuffer {
    out_size: [f32; 2],
    draw_size: [f32; 2],
    horiz_mirror: u32,
    vert_flip: u32,
    rotation_idx: u32,
    black_screen: u32,
}

pub struct D3dRenderer {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub winrt_device: IDirect3DDevice,
    pub adapter_name: String,
    swap_chain: Option<IDXGISwapChain1>,
    rtv: Option<ID3D11RenderTargetView>,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,
    output_width: u32,
    output_height: u32,
    cached_src_tex: Option<ID3D11Texture2D>,
    cached_srv: Option<ID3D11ShaderResourceView>,
    cached_src_w: u32,
    cached_src_h: u32,
}

impl D3dRenderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;

            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context("Failed to create Direct3D 11 hardware device")?;

            let device = device.context("D3D11 device is null")?;
            let context = context.context("D3D11 device context is null")?;

            let dxgi_device: IDXGIDevice = device.cast()?;
            let adapter = dxgi_device.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&desc.Description[..end]);

            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
                .context("Failed to create WinRT IDirect3DDevice from DXGI device")?;
            let winrt_device: IDirect3DDevice = inspectable.cast()?;

            // Compile shaders
            let vs_blob = compile_shader(HLSL_SHADER, "VSMain\0", "vs_5_0\0")?;
            let ps_blob = compile_shader(HLSL_SHADER, "PSMain\0", "ps_5_0\0")?;

            let mut vs: Option<ID3D11VertexShader> = None;
            device.CreateVertexShader(
                std::slice::from_raw_parts(
                    vs_blob.GetBufferPointer() as *const u8,
                    vs_blob.GetBufferSize(),
                ),
                None,
                Some(&mut vs),
            )?;
            let vs = vs.context("Failed to create vertex shader")?;

            let mut ps: Option<ID3D11PixelShader> = None;
            device.CreatePixelShader(
                std::slice::from_raw_parts(
                    ps_blob.GetBufferPointer() as *const u8,
                    ps_blob.GetBufferSize(),
                ),
                None,
                Some(&mut ps),
            )?;
            let ps = ps.context("Failed to create pixel shader")?;

            let sampler_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler: Option<ID3D11SamplerState> = None;
            device.CreateSamplerState(&sampler_desc, Some(&mut sampler))?;
            let sampler = sampler.context("Failed to create sampler state")?;

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<TransformCBuffer>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut cbuffer: Option<ID3D11Buffer> = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut cbuffer))?;
            let cbuffer = cbuffer.context("Failed to create transform constant buffer")?;

            Ok(Self {
                device,
                context,
                winrt_device,
                adapter_name,
                swap_chain: None,
                rtv: None,
                vs,
                ps,
                sampler,
                cbuffer,
                output_width: 0,
                output_height: 0,
                cached_src_tex: None,
                cached_srv: None,
                cached_src_w: 0,
                cached_src_h: 0,
            })
        }
    }

    pub fn attach_hwnd(&mut self, hwnd: HWND, width: u32, height: u32) -> Result<()> {
        unsafe {
            self.rtv = None;
            self.swap_chain = None;

            let dxgi_device: IDXGIDevice = self.device.cast()?;
            let adapter = dxgi_device.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;

            let w = width.max(1);
            let h = height.max(1);

            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: Default::default(),
                Flags: 0,
            };

            let swap_chain = factory
                .CreateSwapChainForHwnd(&self.device, hwnd, &sc_desc, None, None)
                .context("Failed to create DXGI swap chain for output window")?;

            self.output_width = w;
            self.output_height = h;
            self.swap_chain = Some(swap_chain);
            self.rebuild_rtv()?;
            Ok(())
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.output_width && h == self.output_height {
            return Ok(());
        }
        unsafe {
            self.rtv = None;
            if let Some(sc) = &self.swap_chain {
                sc.ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.output_width = w;
                self.output_height = h;
                self.rebuild_rtv()?;
            }
        }
        Ok(())
    }

    fn rebuild_rtv(&mut self) -> Result<()> {
        unsafe {
            let sc = self.swap_chain.as_ref().context("No swap chain")?;
            let back_buffer: ID3D11Texture2D = sc.GetBuffer(0)?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            self.device
                .CreateRenderTargetView(&back_buffer, None, Some(&mut rtv))?;
            self.rtv = Some(rtv.context("Failed to create RTV")?);
        }
        Ok(())
    }

    pub fn detach(&mut self) {
        self.rtv = None;
        self.swap_chain = None;
        self.output_width = 0;
        self.output_height = 0;
    }

    /// Updates our GPU-resident cached source texture via CopyResource (GPU-to-GPU, zero CPU copy).
    pub fn update_source_texture(&mut self, src_tex: &ID3D11Texture2D, width: u32, height: u32) -> Result<()> {
        unsafe {
            if self.cached_src_tex.is_none() || self.cached_src_w != width || self.cached_src_h != height {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                src_tex.GetDesc(&mut desc);
                desc.Width = width.max(1);
                desc.Height = height.max(1);
                desc.MipLevels = 1;
                desc.ArraySize = 1;
                desc.Usage = D3D11_USAGE_DEFAULT;
                desc.BindFlags = windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE.0 as u32;
                desc.CPUAccessFlags = 0;
                desc.MiscFlags = 0;

                let mut tex: Option<ID3D11Texture2D> = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut tex))?;
                let tex = tex.context("Failed to create cached GPU texture")?;

                let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: desc.Format,
                    ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                    Anonymous: windows::Win32::Graphics::Direct3D11::D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: windows::Win32::Graphics::Direct3D11::D3D11_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                        },
                    },
                };
                let mut srv: Option<ID3D11ShaderResourceView> = None;
                self.device.CreateShaderResourceView(&tex, Some(&srv_desc), Some(&mut srv))?;

                self.cached_src_tex = Some(tex);
                self.cached_srv = Some(srv.context("Failed to create SRV")?);
                self.cached_src_w = width;
                self.cached_src_h = height;
            }

            if let Some(dst) = &self.cached_src_tex {
                self.context.CopyResource(dst, src_tex);
            }
        }
        Ok(())
    }

    pub fn render_frame(&mut self, transform: &TransformConfig, black_screen: bool) -> Result<()> {
        let (sc, rtv) = match (&self.swap_chain, &self.rtv) {
            (Some(s), Some(r)) => (s.clone(), r.clone()),
            _ => return Ok(()),
        };

        self.render_to_rtv(
            &rtv,
            self.output_width.max(1),
            self.output_height.max(1),
            transform,
            black_screen,
        )?;

        unsafe {
            let hr = sc.Present(1, DXGI_PRESENT(0));
            if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                anyhow::bail!("GPU device removed or reset (HRESULT: {:?})", hr);
            }
            hr.ok()?;
        }

        Ok(())
    }

    pub fn render_to_rtv(
        &mut self,
        rtv: &ID3D11RenderTargetView,
        out_width: u32,
        out_height: u32,
        transform: &TransformConfig,
        black_screen: bool,
    ) -> Result<()> {
        let out_w = out_width.max(1) as f32;
        let out_h = out_height.max(1) as f32;
        let src_w = self.cached_src_w.max(1) as f32;
        let src_h = self.cached_src_h.max(1) as f32;

        let (eff_w, eff_h) = match transform.rotation {
            RotationDegrees::Deg90 | RotationDegrees::Deg270 => (src_h, src_w),
            _ => (src_w, src_h),
        };

        let (draw_w, draw_h) = if !transform.preserve_aspect_ratio
            || matches!(transform.scaling, ScalingMode::Stretch)
        {
            (out_w, out_h)
        } else {
            match transform.scaling {
                ScalingMode::Fit => {
                    let scale = (out_w / eff_w).min(out_h / eff_h);
                    (eff_w * scale, eff_h * scale)
                }
                ScalingMode::Fill => {
                    let scale = (out_w / eff_w).max(out_h / eff_h);
                    (eff_w * scale, eff_h * scale)
                }
                ScalingMode::Center => (eff_w, eff_h),
                ScalingMode::Stretch => (out_w, out_h),
            }
        };

        let rotation_idx = match transform.rotation {
            RotationDegrees::Deg0 => 0,
            RotationDegrees::Deg90 => 1,
            RotationDegrees::Deg180 => 2,
            RotationDegrees::Deg270 => 3,
        };

        let cb_data = TransformCBuffer {
            out_size: [out_w, out_h],
            draw_size: [draw_w, draw_h],
            horiz_mirror: u32::from(transform.horizontal_mirror),
            vert_flip: u32::from(transform.vertical_flip),
            rotation_idx,
            black_screen: u32::from(black_screen || self.cached_srv.is_none()),
        };

        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.cbuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            std::ptr::copy_nonoverlapping(
                &cb_data as *const TransformCBuffer as *const u8,
                mapped.pData as *mut u8,
                size_of::<TransformCBuffer>(),
            );
            self.context.Unmap(&self.cbuffer, 0);

            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: out_w,
                Height: out_h,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };

            let rtvs = [Some(rtv.clone())];
            self.context.OMSetRenderTargets(Some(&rtvs), None);
            self.context.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 1.0]);
            self.context.RSSetViewports(Some(&[viewport]));
            self.context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.IASetInputLayout(None);
            self.context.VSSetShader(&self.vs, None);
            self.context.PSSetShader(&self.ps, None);
            self.context.PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
            self.context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

            if let Some(srv) = &self.cached_srv {
                self.context.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
            }

            self.context.Draw(3, 0);
        }

        Ok(())
    }

    pub fn output_dimensions(&self) -> (u32, u32) {
        (self.output_width, self.output_height)
    }

    pub fn source_dimensions(&self) -> (u32, u32) {
        (self.cached_src_w, self.cached_src_h)
    }
}

unsafe fn compile_shader(
    source: &str,
    entry_point_nul: &str,
    target_nul: &str,
) -> Result<windows::Win32::Graphics::Direct3D::ID3DBlob> {
    let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
    let mut err_blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
    let hr = D3DCompile(
        source.as_ptr() as *const c_void,
        source.len(),
        PCSTR::null(),
        None,
        None,
        PCSTR(entry_point_nul.as_ptr()),
        PCSTR(target_nul.as_ptr()),
        0,
        0,
        &mut blob,
        Some(&mut err_blob),
    );
    if let Err(e) = hr {
        let msg = if let Some(eb) = err_blob {
            let ptr = eb.GetBufferPointer() as *const u8;
            let len = eb.GetBufferSize();
            String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).to_string()
        } else {
            e.to_string()
        };
        anyhow::bail!("HLSL shader compilation failed: {}", msg);
    }
    blob.context("Shader blob is null")
}

#[cfg(test)]
mod tests {
    use super::*;
    use teleprompt_ipc::TransformPreset;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_SUBRESOURCE_DATA,
        D3D11_USAGE_STAGING,
    };

    #[test]
    fn gpu_shader_mirror_flip_and_rotation_pixels() {
        let mut renderer = D3dRenderer::new().unwrap();
        // 4x4 BGRA source texture with 4 distinct quadrant colors:
        // TL = Red (0,0,255,255), TR = Green (0,255,0,255)
        // BL = Blue (255,0,0,255), BR = White (255,255,255,255)
        let tl = [0u8, 0, 255, 255];
        let tr = [0u8, 255, 0, 255];
        let bl = [255u8, 0, 0, 255];
        let br = [255u8, 255, 255, 255];
        let mut pixels = Vec::with_capacity(4 * 4 * 4);
        for y in 0..4 {
            for x in 0..4 {
                let c = match (x < 2, y < 2) {
                    (true, true) => tl,
                    (false, true) => tr,
                    (true, false) => bl,
                    (false, false) => br,
                };
                pixels.extend_from_slice(&c);
            }
        }

        unsafe {
            let src_desc = D3D11_TEXTURE2D_DESC {
                Width: 4,
                Height: 4,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: 0,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let init = D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr() as *const c_void,
                SysMemPitch: 16,
                SysMemSlicePitch: 64,
            };
            let mut src_tex: Option<ID3D11Texture2D> = None;
            renderer.device.CreateTexture2D(&src_desc, Some(&init), Some(&mut src_tex)).unwrap();
            let src_tex = src_tex.unwrap();
            renderer.update_source_texture(&src_tex, 4, 4).unwrap();

            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: 4,
                Height: 4,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut rt_tex: Option<ID3D11Texture2D> = None;
            renderer.device.CreateTexture2D(&rt_desc, None, Some(&mut rt_tex)).unwrap();
            let rt_tex = rt_tex.unwrap();
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            renderer.device.CreateRenderTargetView(&rt_tex, None, Some(&mut rtv)).unwrap();
            let rtv = rtv.unwrap();

            let stage_desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..rt_desc
            };
            let mut stage_tex: Option<ID3D11Texture2D> = None;
            renderer.device.CreateTexture2D(&stage_desc, None, Some(&mut stage_tex)).unwrap();
            let stage_tex = stage_tex.unwrap();

            let mut read_quadrants = |cfg: &TransformConfig, black: bool| -> ([u8; 4], [u8; 4], [u8; 4], [u8; 4]) {
                renderer.render_to_rtv(&rtv, 4, 4, cfg, black).unwrap();
                renderer.context.CopyResource(&stage_tex, &rt_tex);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                renderer.context.Map(&stage_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
                let pitch = mapped.RowPitch as usize;
                let base = mapped.pData as *const u8;
                let px = |x: usize, y: usize| -> [u8; 4] {
                    let row = std::slice::from_raw_parts(base.add(y * pitch), 16);
                    [row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]
                };
                let res = (px(0, 0), px(3, 0), px(0, 3), px(3, 3));
                renderer.context.Unmap(&stage_tex, 0);
                res
            };

            let mut cfg = TransformConfig::default();
            cfg.apply_preset(TransformPreset::Normal);
            assert_eq!(read_quadrants(&cfg, false), (tl, tr, bl, br));

            cfg.apply_preset(TransformPreset::DesviewHorizontalMirror);
            assert_eq!(read_quadrants(&cfg, false), (tr, tl, br, bl));

            cfg.apply_preset(TransformPreset::VerticalFlip);
            assert_eq!(read_quadrants(&cfg, false), (bl, br, tl, tr));

            cfg.apply_preset(TransformPreset::Rotate90);
            assert_eq!(read_quadrants(&cfg, false), (bl, tl, br, tr));

            cfg.apply_preset(TransformPreset::Rotate180);
            assert_eq!(read_quadrants(&cfg, false), (br, bl, tr, tl));

            cfg.apply_preset(TransformPreset::Rotate270);
            assert_eq!(read_quadrants(&cfg, false), (tr, br, tl, bl));

            assert_eq!(read_quadrants(&cfg, true), ([0, 0, 0, 255], [0, 0, 0, 255], [0, 0, 0, 255], [0, 0, 0, 255]));
        }
    }
}
