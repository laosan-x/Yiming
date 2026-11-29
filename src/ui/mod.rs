//! 界面层：每个主要界面对应一个模块，各自负责自己的 update 分支与 view。

use crate::app::App;

/// 窄窗口断点（内容区逻辑像素）：低于此值时，左右分栏改为上下堆叠。
pub const NARROW_BREAKPOINT: f32 = 900.0;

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
pub mod responsive;
pub mod shell;
pub mod widgets;

pub use responsive::LayoutTier;

/// 当前窗口的内容区宽度（逻辑像素）。
///
/// 用**生效侧栏状态**（Compact 档自动折叠，见 [`App::effective_nav_collapsed`]）
/// 估算「实际渲染出的内容宽」，供依赖真实几何的布局使用（如引导气泡宽度钳制）。
/// 注意：档位判定 [`tier`] 不用它 —— 折叠会让内容变宽、档位跳回 Cozy，
/// 导致 Compact 的状态栏精简 / 6px 间距 / 字号缩放永不触发（实测发现的回归）。
pub fn content_width(app: &App) -> f32 {
    responsive::content_width(app.win_w, app.effective_nav_collapsed())
}

/// 当前布局档位（Compact / Cozy / Roomy）。
///
/// 统一用**展开口径**（与 [`App::effective_nav_collapsed`] 的折叠判定同源）：
/// 档位只随窗口宽变化，不随侧栏折叠状态变化 —— 折叠是 Compact 档的
/// *结果*之一，不能反过来影响档位，否则同一窗口宽下各处档位信号不一致。
pub fn tier(app: &App) -> LayoutTier {
    responsive::tier(responsive::content_width(app.win_w, false))
}

/// 当前窗口是否处于「窄屏」状态（左右分栏应退化为上下堆叠）。
pub fn is_narrow(app: &App) -> bool {
    content_width(app) < NARROW_BREAKPOINT
}