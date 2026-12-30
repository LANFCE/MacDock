//! D3D11 暂存纹理只保证每行的像素可读。行间的填充和末行之后的空间都不属于图像。

use tiny_skia::Pixmap;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11Texture2D, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
};

struct Mapping<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);

impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        // SAFETY: 仅在 Map 成功后创建，借用到同一上下文和纹理，子资源编号与 Map 一致。
        unsafe { self.0.Unmap(self.1, 0) };
    }
}

/// # Safety
/// staging 必须是 context 所属设备上、宽高均不小于 target 的可读 BGRA8 暂存纹理。
/// 调用者需独占其映射期间的访问。
pub(super) unsafe fn read_staging(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    target: &mut Pixmap,
) -> Option<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: 由调用者保证格式和设备；mapped 在调用期间保持可写。
    unsafe { context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.ok()?;
    let guard = Mapping(context, staging);
    // SAFETY: 映射保持到逐行拷贝结束。目标是独立分配的 CPU 图像。
    let (any_alpha, any_colour) = unsafe { copy_rows(&mapped, target) }?;
    drop(guard);
    normalize_alpha(target.data_mut(), any_alpha, any_colour);
    Some(())
}

fn span(row: usize, pitch: usize, height: usize) -> Option<usize> {
    if row == 0 || pitch < row {
        return None;
    }
    let n = pitch.checked_mul(height.checked_sub(1)?)?.checked_add(row)?;
    (n <= isize::MAX as usize).then_some(n)
}

/// # Safety
/// 对合法布局，源必须在每个行首提供完整、已初始化的 BGRA 像素；不得与目标重叠。
unsafe fn copy_rows(mapped: &D3D11_MAPPED_SUBRESOURCE, target: &mut Pixmap) -> Option<(bool, bool)> {
    let row = (target.width() as usize).checked_mul(4)?;
    let pitch = mapped.RowPitch as usize;
    let len = span(row, pitch, target.height() as usize)?;
    let src = std::ptr::NonNull::new(mapped.pData.cast::<u8>())?;
    (src.as_ptr() as usize).checked_add(len)?;

    let (mut any_alpha, mut any_colour) = (false, false);
    for (y, dst) in target.data_mut().chunks_exact_mut(row).enumerate() {
        // SAFETY: span 已确认最后一行终点不溢出。每次只借用有效像素，不构造含填充的切片。
        let pixels = unsafe { std::slice::from_raw_parts(src.as_ptr().add(y * pitch), row) };
        dst.copy_from_slice(pixels);
        any_alpha |= pixels.chunks_exact(4).any(|p| p[3] != 0);
        any_colour |= pixels.iter().any(|&b| b != 0);
    }
    Some((any_alpha, any_colour))
}

fn normalize_alpha(dst: &mut [u8], any_alpha: bool, any_colour: bool) {
    // 兼容只提供 RGB 的窗口，并保留透明覆盖层与原有纯黑遮罩行为。
    if any_alpha && !crate::gfx::has_rgb(dst) {
        dst.chunks_exact_mut(4).for_each(|p| p[3] = p[3].min(150));
    }
    if !any_alpha && any_colour {
        dst.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_only_initialized_pixels_without_a_final_padding_row() {
        use std::mem::MaybeUninit;
        let mut input = [MaybeUninit::<u8>::uninit(); 20];
        let pixels = [1, 2, 3, 4, 8, 9, 10, 11, 20, 21, 22, 23, 30, 31, 32, 33];
        for (i, value) in pixels.iter().copied().enumerate() {
            input[if i < 8 { i } else { i + 4 }].write(value);
        }
        let mapped = D3D11_MAPPED_SUBRESOURCE { pData: input.as_mut_ptr().cast(), RowPitch: 12, ..Default::default() };
        let mut target = Pixmap::new(2, 2).unwrap();
        // SAFETY: 两个独立的 8 字节有效区，四字节填充不初始化，末行后无尾部空间。
        assert_eq!(unsafe { copy_rows(&mapped, &mut target) }, Some((true, true)));
        assert_eq!(target.data(), &pixels);
    }

    #[test]
    fn rejects_null_short_and_overflowing_layouts() {
        assert_eq!(span(8, 12, 2), Some(20));
        assert_eq!(span(8, 7, 2), None);
        assert_eq!(span(0, 8, 2), None);
        assert_eq!(span(8, 12, 0), None);
        assert_eq!(span(8, usize::MAX, 3), None);
        assert_eq!(span(8, isize::MAX as usize, 2), None);
        let mapped = D3D11_MAPPED_SUBRESOURCE { RowPitch: 8, ..Default::default() };
        // SAFETY: 空指针会在借用像素前返回 None。
        assert!(unsafe { copy_rows(&mapped, &mut Pixmap::new(2, 2).unwrap()) }.is_none());
    }

    #[test]
    fn keeps_existing_alpha_rules() {
        for (mut bgra, expected) in
            [([0, 0, 0, 0], 0), ([0, 0, 0, 255], 150), ([0, 0, 0, 50], 50), ([1, 2, 3, 0], 255), ([1, 2, 3, 70], 70)]
        {
            let alpha = bgra[3] != 0;
            let colour = bgra.iter().any(|&b| b != 0);
            normalize_alpha(&mut bgra, alpha, colour);
            assert_eq!(bgra[3], expected);
        }
    }

    /// 用已知图案而非窗口内容检查 GPU 输出。奇数宽度用于暴露行距错误。
    #[test]
    #[ignore = "requires a hardware D3D11 device"]
    fn staging_readback_live() {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        };
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
        let (device, context) = crate::gfx::new_d3d().expect("hardware D3D11");
        let (width, height) = (31u32, 13u32);
        let pixels: Vec<u8> =
            (0..width * height).flat_map(|i| [(i % width) as u8, (i / width) as u8, i as u8, 255]).collect();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let initial =
            D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 };
        let mut texture = None;
        // SAFETY: 初始数据覆盖唯一子资源，pixels 在 API 返回前存活。
        unsafe { device.CreateTexture2D(&desc, Some(&initial), Some(&mut texture)) }.unwrap();
        let texture = texture.unwrap();
        let mut target = Pixmap::new(width, height).unwrap();
        for _ in 0..64 {
            target.data_mut().fill(0);
            // SAFETY: 测试仅在当前线程操作该暂存纹理，目标尺寸与描述符一致。
            unsafe { read_staging(&context, &texture, &mut target) }.unwrap();
            assert_eq!(target.data(), pixels);
        }
    }
}
