//! 输入的测试：浮层的焦点和快捷键、右键菜单、输入法接管的按键。

use super::*;

pub(super) mod menus;

#[test]
fn a_key_taken_by_the_input_method_is_no_shortcut_while_composing() {
    use crate::keymap::{KeyCode, Mods, Stroke};
    use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

    let dir = sample_folder("ime-shortcut");
    let mut app = app_with(&dir, false);
    app.pointer.modifiers = ModifiersState::CONTROL;
    let stroke = |app: &App| {
        app.stroke_of(
            &Key::Named(NamedKey::Process),
            "",
            PhysicalKey::Code(winit::keyboard::KeyCode::Comma),
            KeyLocation::Standard,
        )
    };
    let comma = Stroke {
        key: KeyCode::Char(','),
        mods: Mods::CTRL,
    };

    assert_eq!(stroke(&app), Some(comma));
    app.ime.preedit = "ni".to_owned();
    assert_eq!(stroke(&app), None);
    app.ime.preedit.clear();
    app.ime.field_preedit = "ni".to_owned();
    assert_eq!(stroke(&app), None);
    app.ime.field_preedit.clear();
    assert_eq!(stroke(&app), Some(comma));

    let _ = std::fs::remove_dir_all(&dir);
}

/// 按钮在松开时才执行：按下不触发，按住后移出按钮再松开则取消。
#[test]
fn a_button_acts_when_released_over_it() {
    let dir = sample_folder("button-release");
    let mut app = app_with(&dir, false);
    paint(&mut app);
    let button = app.layout.sidebar_button;
    let (x, y) = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    let shown = app.panels.sidebar.visible;

    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.panels.sidebar.visible, shown, "按下时不触发");
    app.on_mouse_up(MouseButton::Left);
    assert_ne!(app.panels.sidebar.visible, shown, "在按钮上松开才触发");

    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(x, y + 200.0);
    app.on_mouse_up(MouseButton::Left);
    assert_ne!(app.panels.sidebar.visible, shown, "移出按钮后松开：取消");
}

/// 打开长文档并绘制一帧：光标的输入、命中测试都在实际布局上进行。
fn document() -> App {
    let mut app = blank_app(false);
    app.new_file();
    app.run(Command::Insert("hello world\n".repeat(400)));
    app.editor.active_mut().unwrap().selection = winc_core::Selection::point(0);
    app.editor.active_mut().unwrap().scroll_line = 0.0;
    paint(&mut app);
    app
}

/// 第一帧绘制之前，顶栏的设置按钮也应列入客户区，不能只靠上一帧的 `hits`。
#[test]
fn caption_controls_include_the_settings_button_before_the_first_frame() {
    let mut app = document();
    app.window.controls = true;
    app.relayout();
    assert!(app.layout.settings.w > 0.0, "应用绘制标题栏时应有设置按钮");
    assert!(
        app.caption_controls().contains(&app.layout.settings),
        "第一帧之前设置按钮也应列入客户区"
    );
}

/// 终端面板在右侧时，标题栏给顶栏的设置按钮让出位置，收起按钮不被盖住。
#[test]
fn terminal_header_leaves_room_for_the_settings_button() {
    let mut app = document();
    app.window.controls = true;
    app.config.terminal_enabled = Some(true);
    app.terminal.primary.open = true;
    app.terminal
        .tabs
        .push(crate::app::terminal::TermTab::new(1, app.terminal_size()));
    app.config.terminal_right = Some(true);
    app.relayout();
    paint(&mut app);

    assert!(app.layout.settings.w > 0.0, "应用绘制标题栏时应有设置按钮");
    let hide = app
        .hits
        .terminal
        .iter()
        .find(|(_, hit)| *hit == crate::app::terminal::HeaderHit::Hide)
        .expect("终端标题栏应有收起按钮")
        .0;
    assert!(
        hide.right() <= app.layout.settings.x,
        "收起按钮 {hide:?} 与设置按钮 {:?} 重叠",
        app.layout.settings
    );
}
