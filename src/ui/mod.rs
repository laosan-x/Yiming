//! 界面层：每个主要界面对应一个模块，各自负责自己的 update 分支与 view。

use crate::app::App;
use crate::theme::{NAV_W, NAV_W_COLLAPSED};

/// 窄窗口断点（逻辑像素）：内容区宽度低于此值时，左右分栏改为上下堆叠。
pub const NARROW_BREAKPOINT: f32 = 900.0;

/// 外壳左右留白 + 侧栏与内容区之间的间距（`shell` 的 BODY_PAD 与 gap 合计）。
const SHELL_CHROME_W: f32 = 40.0;

/// 当前窗口的内容区估算宽度（逻辑像素）。
///
/// iced 拿不到容器实测宽，只能用窗口宽减去侧栏与外壳留白来估算；
/// 首页（[`page_home::view`]）已有同样口径的计算，这里统一收拢，
/// 让各功能页共用同一套断点判断。
pub fn content_width(app: &App) -> f32 {
    let nav_w = if app.nav_collapsed { NAV_W_COLLAPSED } else { NAV_W };
    (app.win_w - nav_w - SHELL_CHROME_W).max(0.0)
}

/// 当前窗口是否处于「窄屏」状态（左右分栏应退化为上下堆叠）。
pub fn is_narrow(app: &App) -> bool {
    content_width(app) < NARROW_BREAKPOINT
}

pub mod canvas_view;
pub mod dialog_sponsor;
pub mod dialog_update;
pub mod guide;
pub mod icons;
pub mod page_about;
pub mod page_home;
pub mod page_idphoto;
pub mod page_settings;
pub mod page_work;
pub mod shell;
pub mod widgets;