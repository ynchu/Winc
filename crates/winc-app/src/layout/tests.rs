//! `layout` 的测试：折行时标点的处理。

use super::*;

/// 结束标点不放在行首，开始括号不留在行尾；每个字符按 1 个单位宽计算。
#[test]
fn wrapped_text_keeps_punctuation_with_its_neighbours() {
    for (text, width, lines) in [
        ("你好，世界。", 2.0, &["你", "好，", "世", "界。"][..]),
        ("运行（测试）完成", 3.0, &["运行", "（测", "试）完", "成"]),
        (
            "已开启「Python」插件",
            9.0,
            &["已开启", "「Python」插", "件"],
        ),
    ] {
        let wrapped = wrap::wrap_text(text, width, |s| s.chars().count() as f32);
        assert_eq!(wrapped, lines, "{text}");
    }
}

#[test]
fn a_hidden_sidebar_leaves_the_editor_at_the_island_margin() {
    use crate::theme::{ISLAND_MARGIN, STATUS_HEIGHT};

    let l = Layout::compute(
        800.0,
        600.0,
        300.0,
        0.0,
        (0.0, 0.0),
        40.0,
        STATUS_HEIGHT,
        0.0,
    );

    assert_eq!(l.editor.x, ISLAND_MARGIN);
    assert_eq!(l.editor.right(), l.window.right() - ISLAND_MARGIN);
}

#[test]
fn hit_takes_the_first_region_under_the_point() {
    let regions = [
        (Rect::new(0.0, 0.0, 10.0, 10.0), 'a'),
        (Rect::new(5.0, 5.0, 10.0, 10.0), 'b'),
    ];
    assert_eq!(hit(&regions, 7.0, 7.0), Some('a'));
    assert_eq!(hit(&regions, 12.0, 12.0), Some('b'));
    assert_eq!(hit(&regions, 30.0, 30.0), None);
}
