//! GPU 上传边界与顶点坐标。测试不创建 D3D 设备或真实窗口。
use super::*;

#[test]
fn mesh_capacity_matches_the_allocated_buffer() {
    assert_eq!(size_of::<Vertex>(), 16);
    assert_eq!(CONSTANT_BYTES, 48);
    assert_eq!(vertex_count(2).unwrap(), 4);
    for rows in 2..=MAX_ROWS {
        let count = vertex_count(rows).unwrap();
        assert_eq!(count as usize, rows * 2);
        assert!(count as usize * size_of::<Vertex>() <= VERTEX_BYTES as usize);
    }
    for rows in [0, 1, MAX_ROWS + 1, usize::MAX] {
        assert_eq!(vertex_count(rows).unwrap_err().code(), E_INVALIDARG);
    }
}

#[test]
fn discarded_mappings_must_be_aligned_nonempty_and_in_bounds() {
    let mut data = [MaybeUninit::<VertexPair>::uninit(); MAX_ROWS];
    let ptr = data.as_mut_ptr();
    assert!(valid_mapping(ptr, MAX_ROWS, VERTEX_BYTES));
    assert!(!valid_mapping(ptr, MAX_ROWS, VERTEX_BYTES - 1));
    assert!(!valid_mapping(ptr, 0, VERTEX_BYTES));
    assert!(!valid_mapping(ptr, usize::MAX, VERTEX_BYTES));
    let offset = ptr.cast::<u8>().wrapping_add(1).cast::<MaybeUninit<VertexPair>>();
    assert!(!valid_mapping(offset, 1, VERTEX_BYTES));
    assert!(!valid_mapping::<Constants>(std::ptr::null_mut(), 1, CONSTANT_BYTES));
}

#[test]
fn vertex_layout_retains_margin_and_axis_in_both_directions() {
    let rows = [(10., 30., 20.), (5., 35., 25.), (15., 40., 50.)];
    let sentinel = [[-99.; 4]; 2];
    for vertical in [false, true] {
        let mut output = [MaybeUninit::new(sentinel); 4];
        fill_vertices(&mut output[..3], &rows, (5., 10.), (0.25, 0.5), vertical);
        // SAFETY: 所有槽位在调用前都已初始化，包括末尾的越界哨兵。
        let values = output.map(|item| unsafe { item.assume_init() });
        assert_eq!(values[3], sentinel);
        if vertical {
            assert_eq!(values[0], [[15., 0., -0.25, -0.5], [15., 20., -0.25, 1.5]]);
            assert_eq!(values[1], [[20., -5., 0.5, -0.5], [20., 25., 0.5, 1.5]]);
            assert_eq!(values[2], [[45., 5., 1.25, -0.5], [45., 30., 1.25, 1.5]]);
        } else {
            assert_eq!(values[0], [[5., 10., -0.25, -0.5], [25., 10., 1.25, -0.5]]);
            assert_eq!(values[1], [[0., 15., -0.25, 0.5], [30., 15., 1.25, 0.5]]);
            assert_eq!(values[2], [[10., 40., -0.25, 1.5], [35., 40., 1.25, 1.5]]);
        }
    }
}
