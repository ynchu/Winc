//! 经 XDG 桌面门户的 `org.freedesktop.portal.Settings` 读取 GNOME 的窗口按钮排布（`button-layout`
//! 的解析见上级模块）：建窗口之前读出一次，此后跟随设置的变化。
//!
//! 门户不可用、没有该设置（非 GNOME 桌面）时没有结果，调用方使用默认排布。

use std::sync::Mutex;

use zbus::proxy::SignalStream;
use zbus::{Connection, OwnedVariant, Proxy, Variant};

use crate::app::WindowControls;
use crate::portal::next_signal;

/// 设置所在的命名空间。
const NAMESPACE: &str = "org.gnome.desktop.wm.preferences";
/// 设置项：标题栏两端各放哪些按钮、按什么顺序（`minimize`、`maximize`、`close`）。
const KEY: &str = "button-layout";

/// 最近一次读到的排布，尚未读到或门户没有该设置时为 `None`。
static ANSWER: Mutex<Option<WindowControls>> = Mutex::new(None);

/// 在后台读取桌面的窗口按钮排布并等待它变化，每次读到都以该排布调用 `changed`；建窗口之前调用一次。
///
/// 设置存在时先调用一次 `changed`，与之后变化时一样。
pub fn watch(changed: impl Fn(WindowControls) + Send + 'static) {
    std::thread::spawn(move || {
        let Ok((settings, mut changes)) = zbus::block_on(subscribe()) else {
            return;
        };
        // 读取失败说明门户不可用或没有该设置，此后也不会有变化通知，线程连同连接一起结束。
        let Ok(layout) = zbus::block_on(read(&settings)) else {
            return;
        };
        if let Some(layout) = layout {
            publish(layout.clone());
            changed(layout);
        }
        while let Some(message) = zbus::block_on(next_signal(&mut changes)) {
            let body = message.body();
            let Ok((_, _, value)) = body.deserialize::<(&str, &str, Variant<'_>)>() else {
                continue;
            };
            if let Some(layout) = layout_of(&value) {
                publish(layout.clone());
                changed(layout);
            }
        }
    });
}

/// 已经读到的桌面窗口按钮排布，尚未读到或取不到时返回 `None`，不等待门户回答。
///
/// 后台线程先记下排布再通知各窗口，因此在通知之前建的窗口随后收到通知，之后建的窗口在这里取得。
pub fn current() -> Option<WindowControls> {
    ANSWER.lock().ok()?.clone()
}

/// 记下门户读到的排布，供之后建的窗口使用。
fn publish(layout: WindowControls) {
    if let Ok(mut answer) = ANSWER.lock() {
        *answer = Some(layout);
    }
}

/// 连接会话总线，订阅该设置的变化；在读取之前调用。
async fn subscribe() -> zbus::Result<(Proxy<'static>, SignalStream<'static>)> {
    let connection = Connection::session().await?;
    let settings = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    let changes = settings
        .receive_signal_with_args("SettingChanged", &[(0, NAMESPACE), (1, KEY)])
        .await?;
    Ok((settings, changes))
}

/// 读取门户当前的排布：门户不可用或没有该设置时返回错误，设置值认不出按钮时返回 `Ok(None)`。
async fn read(settings: &Proxy<'_>) -> zbus::Result<Option<WindowControls>> {
    let value: OwnedVariant = settings.call("Read", &(NAMESPACE, KEY)).await?;
    Ok(layout_of(&value))
}

/// 门户的回答 `value`（可以套着变体）对应的排布；不是字符串时返回 `None`。
fn layout_of(value: &Variant<'_>) -> Option<WindowControls> {
    match value {
        Variant::Variant(inner) => layout_of(inner),
        Variant::Str(text) => super::layout_of(text),
        _ => None,
    }
}
