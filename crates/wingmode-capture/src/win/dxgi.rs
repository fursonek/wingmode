//! DXGI Desktop Duplication: one duplication per monitor, frames with dirty rectangles.

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput,
    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::core::Interface;
use wingmode_core::{Error, Frame, MonitorId, MonitorInfo, Rect, Result, ScreenSource};

use super::GdiCapture;

/// How long [`DxgiCapture::latest`] waits for the first frame of a new duplication.
const FIRST_FRAME: Duration = Duration::from_millis(500);

fn err(context: &str, e: windows::core::Error) -> Error {
    Error::Capture(format!("{context}: {e}"))
}

struct Output {
    adapter: IDXGIAdapter1,
    output: IDXGIOutput,
    info: MonitorInfo,
    /// Shown at 90, 180 or 270 degrees.
    turned: bool,
}

/// Enumerates every output attached to the desktop, in adapter then output order.
fn outputs() -> Result<Vec<Output>> {
    // SAFETY: COM calls on freshly created DXGI objects; every out value is owned by Rust.
    unsafe {
        let factory: IDXGIFactory1 =
            CreateDXGIFactory1().map_err(|e| err("CreateDXGIFactory1", e))?;
        let mut found = Vec::new();
        let mut next_id = 0u32;
        for ai in 0.. {
            let adapter = match factory.EnumAdapters1(ai) {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(err("EnumAdapters1", e)),
            };
            for oi in 0.. {
                let output = match adapter.EnumOutputs(oi) {
                    Ok(o) => o,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(err("EnumOutputs", e)),
                };
                let desc = output
                    .GetDesc()
                    .map_err(|e| err("IDXGIOutput::GetDesc", e))?;
                if !desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                let r = desc.DesktopCoordinates;
                let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
                let _ = GetDpiForMonitor(desc.Monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
                let name_len = desc.DeviceName.iter().position(|&c| c == 0).unwrap_or(32);
                let info = MonitorInfo {
                    id: MonitorId(next_id),
                    name: String::from_utf16_lossy(&desc.DeviceName[..name_len]),
                    bounds: Rect::from_ltrb(r.left, r.top, r.right, r.bottom),
                    scale: dpi_x as f32 / 96.0,
                    primary: r.left == 0 && r.top == 0,
                };
                next_id += 1;
                found.push(Output {
                    adapter: adapter.clone(),
                    output,
                    info,
                    turned: !matches!(
                        desc.Rotation,
                        DXGI_MODE_ROTATION_UNSPECIFIED | DXGI_MODE_ROTATION_IDENTITY
                    ),
                });
            }
        }
        Ok(found)
    }
}

/// Every monitor attached to the desktop. Bounds are physical pixels when the process is
/// Per-Monitor V2 DPI aware.
pub fn monitors() -> Result<Vec<MonitorInfo>> {
    Ok(outputs()?.into_iter().map(|o| o.info).collect())
}

/// Releases the acquired frame when dropped, so every early return releases it.
struct Acquired<'a>(&'a IDXGIOutputDuplication);

impl Drop for Acquired<'_> {
    fn drop(&mut self) {
        // SAFETY: only constructed after a successful AcquireNextFrame on this duplication.
        let _ = unsafe { self.0.ReleaseFrame() };
    }
}

/// Desktop Duplication of one monitor.
pub struct DxgiCapture {
    info: MonitorInfo,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    staging: Option<(ID3D11Texture2D, u32, u32, DXGI_FORMAT)>,
    meta: Vec<u8>,
    last: Option<Frame>,
    seq: u64,
    last_cost: Option<Duration>,
}

impl DxgiCapture {
    /// The primary monitor.
    pub fn primary() -> Result<Self> {
        let out = outputs()?
            .into_iter()
            .find(|o| o.info.primary)
            .ok_or_else(|| Error::Capture("no primary monitor found".into()))?;
        Self::open(out)
    }

    pub fn monitor(id: MonitorId) -> Result<Self> {
        let out = outputs()?
            .into_iter()
            .find(|o| o.info.id == id)
            .ok_or_else(|| Error::Capture(format!("no monitor with id {}", id.0)))?;
        Self::open(out)
    }

    fn open(out: Output) -> Result<Self> {
        // A turned monitor is duplicated unturned; GDI gives it as people see it.
        if out.turned {
            return Err(Error::Capture(format!("{} is turned", out.info.name)));
        }
        // SAFETY: COM calls with owned arguments; out-pointers point at locals.
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &out.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| err("D3D11CreateDevice", e))?;
            let device: ID3D11Device = device
                .ok_or_else(|| Error::Capture("D3D11CreateDevice returned no device".into()))?;
            let context = context
                .ok_or_else(|| Error::Capture("D3D11CreateDevice returned no context".into()))?;
            let output1: IDXGIOutput1 = out.output.cast().map_err(|e| err("IDXGIOutput1", e))?;
            let dup = output1.DuplicateOutput(&device).map_err(|e| {
                err(
                    "DuplicateOutput (another app may be duplicating, or the secure desktop is up)",
                    e,
                )
            })?;
            Ok(Self {
                info: out.info,
                device,
                context,
                dup,
                staging: None,
                meta: Vec::new(),
                last: None,
                seq: 0,
                last_cost: None,
            })
        }
    }

    /// Recreates the duplication after `DXGI_ERROR_ACCESS_LOST` (mode change, lock screen,
    /// secure desktop). The last frame is dropped: it shows the screen before all that.
    fn reopen(&mut self) -> Result<()> {
        let out = outputs()?
            .into_iter()
            .find(|o| o.info.name == self.info.name)
            .ok_or_else(|| Error::Capture(format!("monitor {} disappeared", self.info.name)))?;
        let seq = self.seq;
        *self = Self::open(out)?;
        self.seq = seq;
        Ok(())
    }

    fn staging(&mut self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
        if let Some((tex, w, h, fmt)) = &self.staging
            && *w == desc.Width
            && *h == desc.Height
            && *fmt == desc.Format
        {
            return Ok(tex.clone());
        }
        let mut sd = *desc;
        sd.Usage = D3D11_USAGE_STAGING;
        sd.BindFlags = 0;
        sd.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        sd.MiscFlags = 0;
        sd.MipLevels = 1;
        sd.ArraySize = 1;
        let mut tex = None;
        // SAFETY: `sd` is a valid description; the out-pointer is a local.
        unsafe { self.device.CreateTexture2D(&sd, None, Some(&mut tex)) }
            .map_err(|e| err("CreateTexture2D (staging)", e))?;
        let tex = tex.ok_or_else(|| Error::Capture("no staging texture".into()))?;
        self.staging = Some((tex.clone(), desc.Width, desc.Height, desc.Format));
        Ok(tex)
    }

    /// Copies the staging texture into a tightly packed BGRA buffer.
    fn read_staging(&self, tex: &ID3D11Texture2D, w: u32, h: u32) -> Result<Vec<u8>> {
        let row = w as usize * 4;
        let mut data = vec![0u8; row * h as usize];
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the staging texture is CPU-readable; while mapped, `pData` points at
        // `RowPitch * h` readable bytes, and we copy `row <= RowPitch` bytes per row.
        unsafe {
            self.context
                .Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| err("Map", e))?;
            let src = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            if src.is_null() || pitch < row {
                self.context.Unmap(tex, 0);
                return Err(Error::Capture(format!(
                    "unexpected staging pitch {pitch} for row width {row}"
                )));
            }
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping(
                    src.add(y * pitch),
                    data.as_mut_ptr().add(y * row),
                    row,
                );
            }
            self.context.Unmap(tex, 0);
        }
        Ok(data)
    }

    /// Reads only the clamped dirty regions from a staging texture that still holds the previous
    /// frame, updating a clone of `prev` instead of copying the entire monitor across PCIe.
    fn read_staging_regions(
        &self,
        tex: &ID3D11Texture2D,
        w: u32,
        h: u32,
        prev: &[u8],
        regions: &[(u32, u32, u32, u32)],
    ) -> Result<Vec<u8>> {
        let row = w as usize * 4;
        let expected = row * h as usize;
        if prev.len() != expected {
            return self.read_staging(tex, w, h);
        }
        let mut data = prev.to_vec();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: staging texture is CPU-readable; every `(x0, y0, x1, y1)` in `regions` is
        // already clamped inside `0..w` x `0..h`, and `pitch >= row`.
        unsafe {
            self.context
                .Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| err("Map", e))?;
            let src = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            if src.is_null() || pitch < row {
                self.context.Unmap(tex, 0);
                return Err(Error::Capture(format!(
                    "unexpected staging pitch {pitch} for row width {row}"
                )));
            }
            for &(x0, y0, x1, y1) in regions {
                let byte_off = x0 as usize * 4;
                let span = (x1 - x0) as usize * 4;
                for y in y0 as usize..y1 as usize {
                    std::ptr::copy_nonoverlapping(
                        src.add(y * pitch + byte_off),
                        data.as_mut_ptr().add(y * row + byte_off),
                        span,
                    );
                }
            }
            self.context.Unmap(tex, 0);
        }
        Ok(data)
    }

    /// The regions that changed since the last frame, or `None` when DXGI could not say
    /// (then only a full copy is safe: a partial one would keep stale pixels).
    fn dirty_rects(&mut self, info: &DXGI_OUTDUPL_FRAME_INFO) -> Option<Vec<Rect>> {
        let size = info.TotalMetadataBufferSize as usize;
        if size == 0 {
            return None;
        }
        if self.meta.len() < size {
            self.meta.resize(size, 0);
        }
        let mut rects = Vec::new();
        let mut required = 0u32;
        // SAFETY: `meta` holds `size` bytes, enough for the metadata DXGI reported; the
        // buffer is reinterpreted only as the element type each call writes, read back in
        // whole elements, and `Vec<u8>` alignment is satisfied by reading unaligned.
        unsafe {
            let ptr = self.meta.as_mut_ptr();
            if self
                .dup
                .GetFrameMoveRects(size as u32, ptr.cast(), &mut required)
                .is_ok()
            {
                let n = required as usize / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
                for i in 0..n {
                    let m: DXGI_OUTDUPL_MOVE_RECT =
                        std::ptr::read_unaligned(ptr.cast::<DXGI_OUTDUPL_MOVE_RECT>().add(i));
                    let r = m.DestinationRect;
                    rects.push(Rect::from_ltrb(r.left, r.top, r.right, r.bottom));
                }
            } else {
                return None;
            }
            if self
                .dup
                .GetFrameDirtyRects(size as u32, ptr.cast(), &mut required)
                .is_ok()
            {
                let n = required as usize / std::mem::size_of::<RECT>();
                for i in 0..n {
                    let r: RECT = std::ptr::read_unaligned(ptr.cast::<RECT>().add(i));
                    rects.push(Rect::from_ltrb(r.left, r.top, r.right, r.bottom));
                }
            } else {
                return None;
            }
        }
        Some(rects)
    }

    fn acquire(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        // SAFETY: out-pointers are locals that live across the call.
        match unsafe { self.dup.AcquireNextFrame(ms, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                tracing::debug!("desktop duplication lost; recreating");
                self.reopen()?;
                return Ok(None);
            }
            Err(e) => return Err(err("AcquireNextFrame", e)),
        }
        let acquired_at = Instant::now();
        let dup = self.dup.clone();
        let _release = Acquired(&dup);
        tracing::debug!(
            present = info.LastPresentTime,
            accumulated = info.AccumulatedFrames,
            have_last = self.last.is_some(),
            "frame acquired"
        );
        // A frame with no present carries only pointer updates, and its texture is not a
        // desktop image (the very first frame after `DuplicateOutput` is often all black).
        if info.LastPresentTime == 0 {
            return Ok(None);
        }
        let known_dirty = if self.last.is_some() {
            self.dirty_rects(&info)
        } else {
            None
        };
        let dirty = known_dirty.clone().unwrap_or_default();
        let resource =
            resource.ok_or_else(|| Error::Capture("AcquireNextFrame gave no resource".into()))?;
        let tex: ID3D11Texture2D = resource.cast().map_err(|e| err("ID3D11Texture2D", e))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a local out value.
        unsafe { tex.GetDesc(&mut desc) };
        let had_matching_staging = self.staging.as_ref().is_some_and(|(_, sw, sh, sf)| {
            *sw == desc.Width && *sh == desc.Height && *sf == desc.Format
        });
        let staging = self.staging(&desc)?;
        let clamped: Vec<(u32, u32, u32, u32)> = dirty
            .iter()
            .filter_map(|r| clamp_rect(*r, desc.Width, desc.Height))
            .collect();
        let total_px = u64::from(desc.Width) * u64::from(desc.Height);
        let dirty_px: u64 = clamped
            .iter()
            .map(|&(x0, y0, x1, y1)| u64::from(x1 - x0) * u64::from(y1 - y0))
            .sum();
        let use_partial = had_matching_staging
            && known_dirty.is_some()
            && self.last.is_some()
            && !clamped.is_empty()
            && clamped.len() <= 16
            && dirty_px.saturating_mul(10) < total_px.saturating_mul(6);
        let data = if use_partial && let Some(prev) = self.last.as_ref() {
            for &(x0, y0, x1, y1) in &clamped {
                let src_box = D3D11_BOX {
                    left: x0,
                    top: y0,
                    front: 0,
                    right: x1,
                    bottom: y1,
                    back: 1,
                };
                // SAFETY: both textures belong to `self.device`, share format/size, and `src_box`
                // is clamped to `0..Width` x `0..Height`.
                unsafe {
                    self.context.CopySubresourceRegion(
                        &staging,
                        0,
                        x0,
                        y0,
                        0,
                        &tex,
                        0,
                        Some(&src_box),
                    );
                }
            }
            self.read_staging_regions(&staging, desc.Width, desc.Height, &prev.data, &clamped)
        } else {
            // SAFETY: both textures belong to `self.device` and have the same size and format.
            unsafe { self.context.CopyResource(&staging, &tex) };
            self.read_staging(&staging, desc.Width, desc.Height)
        };
        let data = match data {
            Ok(d) => d,
            Err(e) => {
                // This frame's changes were never read: the next frame must be a full copy.
                self.last = None;
                return Err(e);
            }
        };
        self.seq += 1;
        let frame = Frame {
            monitor: self.info.clone(),
            seq: self.seq,
            captured_at: Instant::now(),
            width: desc.Width,
            height: desc.Height,
            data: Arc::from(data),
            dirty,
        };
        self.last_cost = Some(acquired_at.elapsed());
        self.last = Some(frame.clone());
        Ok(Some(frame))
    }

    /// Time from `AcquireNextFrame` returning to the newest frame's pixels being in memory.
    pub fn last_frame_cost(&self) -> Option<Duration> {
        self.last_cost
    }

    /// Time to read the staging texture back into memory, the dominant cost of a frame.
    /// Works on a still screen, where no new frames arrive. Needs one frame captured first.
    pub fn bench_readback(&mut self) -> Result<Duration> {
        let (tex, w, h, _) = self
            .staging
            .clone()
            .ok_or_else(|| Error::Capture("capture one frame before benchmarking".into()))?;
        let t = Instant::now();
        let data = self.read_staging(&tex, w, h)?;
        let elapsed = t.elapsed();
        std::hint::black_box(data);
        Ok(elapsed)
    }
}

impl ScreenSource for DxgiCapture {
    fn monitor(&self) -> &MonitorInfo {
        &self.info
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        self.acquire(timeout)
    }

    fn latest(&mut self) -> Result<Frame> {
        if let Some(f) = self.acquire(Duration::ZERO)? {
            return Ok(f);
        }
        if let Some(f) = &self.last {
            return Ok(f.clone());
        }
        // A new duplication starts with the whole picture, unless nothing at all moves.
        let deadline = Instant::now() + FIRST_FRAME;
        while Instant::now() < deadline {
            if let Some(f) = self.acquire(Duration::from_millis(50))? {
                return Ok(f);
            }
        }
        tracing::debug!("no first frame; copying the still screen with GDI");
        GdiCapture::for_monitor(self.info.clone())?.latest()
    }
}

/// Clamps a dirty rect to `(x0, y0, x1, y1)` within `0..w` x `0..h`.
fn clamp_rect(r: Rect, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let x0 = r.x.clamp(0, w as i32) as u32;
    let y0 = r.y.clamp(0, h as i32) as u32;
    let x1 = (r.x + r.w).clamp(0, w as i32) as u32;
    let y1 = (r.y + r.h).clamp(0, h as i32) as u32;
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_rect_bounds_dirty_regions() {
        assert_eq!(
            clamp_rect(Rect::new(-10, 5, 60, 20), 100, 100),
            Some((0, 5, 50, 25))
        );
        assert_eq!(clamp_rect(Rect::new(120, 10, 20, 20), 100, 100), None);
        assert_eq!(clamp_rect(Rect::new(10, 10, 0, 20), 100, 100), None);
    }

    #[test]
    #[ignore = "needs a real desktop"]
    fn captures_a_non_black_primary_frame() {
        crate::ensure_dpi_awareness();
        let mut cap = DxgiCapture::primary().unwrap();
        let f = cap.latest().unwrap();
        assert_eq!(f.data.len(), (f.width * f.height * 4) as usize);
        assert!(
            f.data
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] | p[1] | p[2] != 0),
            "frame is black"
        );
    }
}
