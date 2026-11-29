//! Lucide 图标集 —— 零 SVG 渲染依赖的运行时光栅化（MIT 许可，字形来自 lucide）
//!
//! ## 为什么不用 iced 的 `svg` 控件
//!
//! 原 web 项目用 lucide 动态替换 `<i data-lucide>`；原生版初版直接内联 SVG
//! 源码交给 iced 的 `svg` 控件（resvg 栈）。代价是 `svg` feature 拖进
//! resvg / usvg 及其字体整形与 unicode 支撑栈（rustybuzz / fontdb /
//! unicode-bidi 等约 20 个 crate），而图标渲染实际只用到「路径描边」。
//!
//! 本模块改为自带的最小 SVG 解析器（仅覆盖 lucide 用到的子集：
//! `M L H V C S Q T A Z` + `circle / rect / line / polyline / polygon`），
//! 配合 tiny-skia 光栅化（iced 软件渲染回退本就依赖 tiny-skia，**零新增
//! 二进制**），直接产出 RGBA 纹理交给 `Image` 控件。颜色仍是运行时参数——
//! 同一图标随主题 / 强调色 / 悬停态即时变色，行为与旧实现一致。
//!
//! - 所有图标取自 lucide（线性风格、`viewBox 0 0 24 24`、`stroke-width 2`、
//!   round 端点），视觉与旧版保持一致；
//! - 光栅化按 (图标, 物理尺寸, 颜色) 缓存（2× 超采样，GPU 线性缩放回逻辑
//!   尺寸），解析每图标只做一次（`OnceLock`）；
//! - 解析失败一律回退 help-circle，绝不 panic。

use crate::message::Message;
use iced::widget::image::{FilterMethod, Handle, Image};
use iced::{Color, Element, Length};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// 各图标的完整 SVG（viewBox 0 0 24 24，线性风格；`dot` 为填充圆点）。
const ICONS: &[(&str, &str)] = &[
    ("home", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m3 9 9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M9 22V12h6v10"/></svg>"#),
    ("layers", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/></svg>"#),
    ("wand", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 4V2"/><path d="M15 16v-2"/><path d="M8 9h2"/><path d="M20 9h2"/><path d="M17.8 11.8 19 13"/><path d="M15 9h.01"/><path d="M17.8 6.2 19 5"/><path d="m3 21 9-9"/><path d="M12.2 6.2 11 5"/></svg>"#),
    ("playing-cards-fan", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.65 7.65a2 2 0 0 1 2.629-1.046l5.51 2.374a2 2 0 0 1 1.046 2.628l-3.957 9.184a2 2 0 0 1-2.628 1.046l-5.51-2.374a2 2 0 0 1-1.046-2.628z"/><path d="M18 7.777V4a2 2 0 0 0-2-2h-6a2 2 0 0 0-2 2v10a2 2 0 0 0 1.137 1.805"/><path d="m8 4.389-4.364.809a2 2 0 0 0-1.602 2.33l1.822 9.833a2 2 0 0 0 2.331 1.602l2.542-.47"/></svg>"#),
    ("square-user-round", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 21a6 6 0 0 0-12 0"/><circle cx="12" cy="11" r="4"/><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"#),
    ("contact-round", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 2v2"/><path d="M17.915 21a6 6 0 1 0-12 0"/><path d="M8 2v2"/><circle cx="12" cy="11" r="4"/><rect x="3" y="3" width="18" height="18" rx="2"/></svg>"#),
    ("scan-face", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><path d="M8 14s1.5 2 4 2 4-2 4-2"/><path d="M9 9h.01"/><path d="M15 9h.01"/></svg>"#),
    ("settings", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/></svg>"#),
    ("sliders-horizontal", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/></svg>"#),
    ("info", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg>"#),
    ("sparkles", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z"/><path d="M20 2v4"/><path d="M22 4h-4"/><circle cx="4" cy="20" r="2"/></svg>"#),
    ("square-sparkles", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 15H7"/><path d="M15.41 2.49a.6.6 0 011.18 0l.63 3.334a1.2 1.2 0 00.956.955l3.334.631a.6.6 0 010 1.18l-3.334.63a1.2 1.2 0 00-.955.956l-.631 3.334a.6.6 0 01-1.18 0l-.63-3.334a1.2 1.2 0 00-.956-.955L10.49 8.59a.6.6 0 010-1.18l3.334-.63a1.2 1.2 0 00.955-.956z"/><path d="M21 13v6a2 2 0 01-2 2H5a2 2 0 01-2-2V5a2 2 0 012-2h6"/><path d="M9 13v4"/></svg>"#),
    ("wand-2", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21.3 15.3-1.9 1.9a1 1 0 0 1-1.4 0l-8.5-8.5a1 1 0 0 1 0-1.4l1.9-1.9a1 1 0 0 1 1.4 0l8.5 8.5a1 1 0 0 1 0 1.4Z"/><path d="M13.5 5.5 5 14l-1 4 4-1 8.5-8.5"/><path d="M2.3 12.8 4 14l1.3-1.3"/><path d="M15 3.5 16.5 5"/><path d="M18.5 7.5 20 9"/></svg>"#),
    ("brush", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9.06 11.9 8.07-8.06a2.85 2.85 0 1 1 4.03 4.03l-8.06 8.08"/><path d="M7.07 14.94c-1.66 0-3 1.35-3 3.02 0 1.33-2.5 1.52-2 2.02 1.08 1.1 2.49 2.02 4 2.02 2.2 0 4-1.8 4-4.04a3.01 3.01 0 0 0-3-3.02z"/></svg>"#),
    ("eraser", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m7 21-4.3-4.3c-1-1-1-2.5 0-3.4l9.6-9.6c1-1 2.5-1 3.4 0l5.6 5.6c1 1 1 2.5 0 3.4L13 21"/><path d="M22 21H7"/><path d="m5 11 9 9"/></svg>"#),
    ("crop", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 2v14a2 2 0 0 0 2 2h14"/><path d="M18 22V8a2 2 0 0 0-2-2H2"/></svg>"#),
    ("pipette", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m2 22 1-1h3l9-9"/><path d="M3 21v-3l9-9"/><path d="m15 6 3.4-3.4a2.1 2.1 0 1 1 3 3L18 9l.4.4a2.1 2.1 0 1 1-3 3l-3.8-3.8a2.1 2.1 0 1 1 3-3l-2.4-2.4"/><path d="m19 9 1-1"/></svg>"#),
    ("move", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="5 9 2 12 5 15"/><polyline points="9 5 12 2 15 5"/><polyline points="15 19 12 22 9 19"/><polyline points="19 9 22 12 19 15"/><line x1="2" x2="22" y1="12" y2="12"/><line x1="12" x2="12" y1="2" y2="22"/></svg>"#),
    ("upload", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m17 8-5-5-5 5"/><path d="M12 3v12"/></svg>"#),
    ("image", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>"#),
    ("rotate-cw", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.64-6.36L21 8"/><path d="M21 3v5h-5"/></svg>"#),
    ("rotate-ccw", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 2.64-6.36L3 8"/><path d="M3 3v5h5"/></svg>"#),
    ("play", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 3 20 12 6 21 6 3"/></svg>"#),
    ("zap", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>"#),
    ("star", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/></svg>"#),
    ("activity", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>"#),
    ("arrow-right", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="m12 5 7 7-7 7"/></svg>"#),
    ("help-circle", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/></svg>"#),
    ("check", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>"#),
    ("chevron-right", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"#),
    ("chevron-left", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"#),
    ("dot", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="none"><circle cx="12" cy="12" r="10"/></svg>"#),
    ("cpu", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="16" height="16" x="4" y="4" rx="2"/><rect width="6" height="6" x="9" y="9" rx="1"/><path d="M15 2v2"/><path d="M15 20v2"/><path d="M2 15h2"/><path d="M2 9h2"/><path d="M20 15h2"/><path d="M20 9h2"/><path d="M9 2v2"/><path d="M9 20v2"/></svg>"#),
    ("puzzle", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19.439 7.85c-.049.322.059.648.289.878l1.568 1.568c.47.47.706 1.087.706 1.704s-.235 1.233-.706 1.704l-1.611 1.611a.98.98 0 0 1-.837.276c-.47-.07-.802-.48-.968-.925a2.501 2.501 0 1 0-3.214 3.214c.446.166.855.497.925.968a.979.979 0 0 1-.276.837l-1.61 1.61a2.404 2.404 0 0 1-1.705.707 2.402 2.402 0 0 1-1.704-.706l-1.568-1.568a1.026 1.026 0 0 0-.877-.29c-.493.074-.84.504-1.02.968a2.5 2.5 0 1 1-3.237-3.237c.464-.18.894-.527.967-1.02a1.026 1.026 0 0 0-.289-.877l-1.568-1.568A2.402 2.402 0 0 1 1.998 12c0-.617.236-1.234.706-1.704L4.23 8.77c.24-.24.581-.353.917-.303.515.077.877.528 1.073 1.01a2.5 2.5 0 1 0 3.259-3.259c-.482-.196-.933-.558-1.01-1.073-.05-.336.062-.676.303-.917l1.525-1.525A2.402 2.402 0 0 1 12 1.998c.617 0 1.234.236 1.704.706l1.568 1.568c.23.23.556.338.877.29.493-.074.84-.504 1.02-.968a2.5 2.5 0 1 1 3.237 3.237c-.464.18-.894.527-.967 1.02Z"/></svg>"#),
    ("cloud", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/></svg>"#),
    ("download", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/></svg>"#),
    ("lock", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>"#),
    ("history", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/></svg>"#),
    ("maximize", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/></svg>"#),
    ("bell", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/></svg>"#),
    ("minus", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></svg>"#),
    ("plus", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="M5 12h14"/></svg>"#),
    ("user", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="3.6"/><path d="M5 20c.8-3.6 3.6-5.4 7-5.4s6.2 1.8 7 5.4"/></svg>"#),
    ("file-text", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" x2="16" y1="13" y2="13"/><line x1="8" x2="13" y1="17" y2="17"/></svg>"#),
    ("award", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="9" r="4.6"/><path d="m9 12.8-1.6 8 4.6-2.7 4.6 2.7-1.6-8"/></svg>"#),
    ("graduation-cap", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m22 9.5-10-4.5-10 4.5 10 4.5 10-4.5z"/><path d="M6.5 11.7v4.6c0 1.4 2.5 2.7 5.5 2.7s5.5-1.3 5.5-2.7v-4.6"/></svg>"#),
    ("plane", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.8 19.2 16 11l3.5-3.5a2.12 2.12 0 0 0-3-3L13 8 4.8 6.2a.5.5 0 0 0-.5.8l4.2 4.2-2.3 3.5-2.4-.4a.5.5 0 0 0-.5.8L6 18l3.4 2.7a.5.5 0 0 0 .8-.5l-.4-2.4 3.5-2.3 4.2 4.2a.5.5 0 0 0 .8-.5z"/></svg>"#),
    ("globe", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a13.5 13.5 0 0 1 0 18 13.5 13.5 0 0 1 0-18z"/></svg>"#),
    ("credit-card", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="5" width="20" height="14" rx="2.5"/><circle cx="8" cy="11" r="1.8"/><path d="M5.8 15.6c.7-1.1 3.7-1.1 4.4 0"/><path d="M14 9.5h4.5M14 13h3"/></svg>"#),
    ("layout-grid", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/></svg>"#),
    ("undo-2", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5v0a5.5 5.5 0 0 1-5.5 5.5H11"/></svg>"#),
    ("image-plus", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7"/><line x1="16" x2="22" y1="5" y2="5"/><line x1="19" x2="19" y1="2" y2="8"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>"#),
    ("images", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 22H4a2 2 0 0 1-2-2V6"/><path d="m22 13-1.296-1.296a2.41 2.41 0 0 0-3.408 0L11 18"/><circle cx="12" cy="8" r="2"/><rect width="16" height="16" x="6" y="2" rx="2"/></svg>"#),
    ("camera", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/></svg>"#),
    ("chevron-down", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"#),
    ("loader-circle", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-6.219-8.56"/></svg>"#),
    // 自绘标题栏窗口控制（lucide 官方字形）与打赏入口
    ("coffee", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 2v2"/><path d="M14 2v2"/><path d="M16 8a1 1 0 0 1 1 1v8a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1h14a4 4 0 1 1 0 8h-1"/><path d="M6 2v2"/></svg>"#),
    ("x", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"#),
    ("square", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/></svg>"#),
    ("copy", r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>"#),
    // tb-restore（还原态叠层，含 <g transform>）自 v0.4.10 起不再内置：
    // 本模块的解析子集不支持 transform，该字形当前无引用，字形本体在 git
    // 历史中（需要时引入 transform 支持或改写为预变换坐标再收录）。
];

/// 回退图标（未命中名称时）：help-circle 问号圈
const FALLBACK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/></svg>"#;

/// 按名称取图标 SVG 源码；未命中时回退到 help-circle，保证不崩溃。
fn svg_for(name: &str) -> &'static str {
    for (n, s) in ICONS {
        if *n == name {
            return s;
        }
    }
    FALLBACK
}

/* ═════════════════ 解析：SVG 子集 → tiny_skia::Path ═════════════════ */

/// 一个图标的解析产物：几何路径 + 是否填充（dot 圆点是填充，其余为描边）
struct ParsedIcon {
    path: Path,
    filled: bool,
}

/// 从 SVG 源码解析几何。不支持的元素跳过；整体解析不出路径时返回 None。
fn parse_icon_svg(svg: &str) -> Option<ParsedIcon> {
    let filled = svg.contains(r#"fill="currentColor""#);
    let mut b = PathBuilder::new();
    let bytes = svg.as_bytes();
    let mut i = 0;
    while let Some(tag_start) = find(bytes, i, b'<') {
        let tag_end = find(bytes, tag_start, b'>')?;
        let tag = &svg[tag_start + 1..tag_end];
        let name = tag.split_whitespace().next().unwrap_or("");
        match name {
            "path" => {
                let d = attr(tag, "d")?;
                parse_path_data(d, &mut b)?;
            }
            "circle" => {
                let cx = attr(tag, "cx")?.parse().ok()?;
                let cy = attr(tag, "cy")?.parse().ok()?;
                let r = attr(tag, "r")?.parse().ok()?;
                push_circle(&mut b, cx, cy, r);
            }
            "rect" => {
                let x = attr(tag, "x").and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let y = attr(tag, "y").and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let w = attr(tag, "width")?.parse().ok()?;
                let h = attr(tag, "height")?.parse().ok()?;
                let rx = attr(tag, "rx").and_then(|v| v.parse().ok());
                let ry = attr(tag, "ry").and_then(|v| v.parse().ok());
                push_rect(&mut b, x, y, w, h, rx, ry)?;
            }
            "line" => {
                let (x1, y1, x2, y2) = (
                    attr(tag, "x1")?.parse().ok()?,
                    attr(tag, "y1")?.parse().ok()?,
                    attr(tag, "x2")?.parse().ok()?,
                    attr(tag, "y2")?.parse().ok()?,
                );
                b.move_to(x1, y1);
                b.line_to(x2, y2);
            }
            "polyline" | "polygon" => {
                let pts = attr(tag, "points")?;
                push_points(&mut b, pts, name == "polygon")?;
            }
            _ => {}
        }
        i = tag_end + 1;
    }
    let path = b.finish()?;
    Some(ParsedIcon { path, filled })
}

fn find(hay: &[u8], from: usize, needle: u8) -> Option<usize> {
    hay[from..].iter().position(|&c| c == needle).map(|p| p + from)
}

/// 从标签内取属性值（`name="value"`）
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=");
    let pos = tag.find(&needle)? + needle.len();
    let rest = &tag[pos..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let end = rest[1..].find(quote)? + 1;
    Some(&rest[1..end])
}

/// circle → 4 段三次贝塞尔（kappa = 0.5523）
fn push_circle(b: &mut PathBuilder, cx: f32, cy: f32, r: f32) {
    const K: f32 = 0.552_284_7;
    let k = r * K;
    b.move_to(cx + r, cy);
    b.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
    b.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
    b.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
    b.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    b.close();
}

/// rect（含可选圆角 rx/ry）→ 路径
fn push_rect(
    b: &mut PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rx: Option<f32>,
    ry: Option<f32>,
) -> Option<()> {
    const K: f32 = 0.552_284_7;
    if w <= 0.0 || h <= 0.0 {
        return Some(());
    }
    // SVG 规范：只给一个时另一个取同值；超出边长一半时钳制
    let (mut rx, mut ry) = match (rx, ry) {
        (Some(a), Some(b2)) => (a, b2),
        (Some(a), None) => (a, a),
        (None, Some(b2)) => (b2, b2),
        (None, None) => (0.0, 0.0),
    };
    rx = rx.min(w / 2.0).max(0.0);
    ry = ry.min(h / 2.0).max(0.0);
    if rx <= 0.0 || ry <= 0.0 {
        if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
            b.push_rect(rect);
            return Some(());
        }
        return None;
    }
    let kx = rx * K;
    let ky = ry * K;
    let (x2, y2) = (x + w, y + h);
    b.move_to(x + rx, y);
    b.line_to(x2 - rx, y);
    b.cubic_to(x2 - rx + kx, y, x2, y + ry - ky, x2, y + ry);
    b.line_to(x2, y2 - ry);
    b.cubic_to(x2, y2 - ry + ky, x2 - rx + kx, y2, x2 - rx, y2);
    b.line_to(x + rx, y2);
    b.cubic_to(x + rx - kx, y2, x, y2 - ry + ky, x, y2 - ry);
    b.line_to(x, y + ry);
    b.cubic_to(x, y + ry - ky, x + rx - kx, y, x + rx, y);
    b.close();
    Some(())
}

/// polyline / polygon 的 points 列表（数字对，容忍紧凑分隔）
fn push_points(b: &mut PathBuilder, pts: &str, close: bool) -> Option<()> {
    let mut p = NumParser::new(pts);
    let mut first = true;
    while let (Some(x), Some(y)) = (p.next_number(), p.next_number()) {
        if first {
            b.move_to(x, y);
            first = false;
        } else {
            b.line_to(x, y);
        }
    }
    if first {
        return None;
    }
    if close {
        b.close();
    }
    Some(())
}

/* ═════════════════ 路径数据（d 属性）解析 ═════════════════ */

/// SVG 数字扫描器：容忍空格 / 逗号 / 正负号 / 紧凑小数（`2.5.5`、`.01`）与指数
struct NumParser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> NumParser<'a> {
    fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), i: 0 }
    }

    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_ascii_whitespace()
            || self.i < self.s.len()
                && self.s[self.i] == b','
        {
            self.i += 1;
        }
    }

    fn next_number(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.i;        if self.i < self.s.len() && (self.s[self.i] == b'+' || self.s[self.i] == b'-') {
            self.i += 1;
        }
        let mut seen_digit = false;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            self.i += 1;
            seen_digit = true;
        }
        // 小数点（含 `.5` / `2.5.5` 的第二段）
        if self.i < self.s.len() && self.s[self.i] == b'.' {
            self.i += 1;
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                self.i += 1;
                seen_digit = true;
            }
        }
        // 指数
        if seen_digit
            && self.i < self.s.len()
            && (self.s[self.i] == b'e' || self.s[self.i] == b'E')
        {
            let save = self.i;
            self.i += 1;
            if self.i < self.s.len() && (self.s[self.i] == b'+' || self.s[self.i] == b'-') {
                self.i += 1;
            }
            if self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                    self.i += 1;
                }
            } else {
                self.i = save; // 不是合法指数，回退（'e' 可能是别的含义）
            }
        }
        if !seen_digit {
            self.i = start;
            return None;
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }

    /// 弧线旗标（large-arc / sweep）：SVG 允许 `011.18` 这类紧凑写法——
    /// 旗标必须**逐字符**读取（0 或 1），不能当普通数字吞掉后面的坐标
    fn next_flag(&mut self) -> Option<f32> {
        self.skip_sep();
        let c = *self.s.get(self.i)?;
        if c != b'0' && c != b'1' {
            return None;
        }
        self.i += 1;
        Some((c - b'0') as f32)
    }
}

/// 解析 `d` 属性到 PathBuilder。
/// 支持全部 SVG path 命令（M L H V C S Q T A Z 及小写相对形式）。
fn parse_path_data(d: &str, b: &mut PathBuilder) -> Option<()> {
    let mut p = NumParser::new(d);
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut last_cubic_ctrl: Option<(f32, f32)> = None;
    let mut last_quad_ctrl: Option<(f32, f32)> = None;
    let mut prev_cmd: Option<char> = None;

    loop {
        // 取下一个 token：命令字母，或数字（= 隐式重复上一命令）
        p.skip_sep();
        let Some(&c0) = p.s.get(p.i) else { break };
        let effective: char = if c0.is_ascii_alphabetic() {
            p.i += 1;
            c0 as char
        } else {
            // 数字 token：按规范重复上一命令——M 之后的后续坐标组是 L
            //（大小写跟随原 M），Z 之后接数字视为新的绝对 M，其余原样重复
            match prev_cmd {
                Some('M') => 'L',
                Some('m') => 'l',
                Some('z') | Some('Z') => 'M',
                Some(c) => c,
                None => break, // 以数字开头且无前置命令：非法
            }
        };
        let rel = effective.is_lowercase();
        let cmd_c = effective.to_ascii_uppercase();

        macro_rules! pt {
            () => {{
                let x = p.next_number()?;
                let y = p.next_number()?;
                (x, y)
            }};
        }
        macro_rules! abs_pt {
            ($q:expr) => {{
                if rel {
                    (cur.0 + $q.0, cur.1 + $q.1)
                } else {
                    $q
                }
            }};
        }

        match cmd_c {
            'M' => {
                let q = pt!();
                let q = abs_pt!(q);
                b.move_to(q.0, q.1);
                cur = q;
                start = q;
            }
            'L' => {
                let q = pt!();
                let q = abs_pt!(q);
                b.line_to(q.0, q.1);
                cur = q;
            }
            'H' => {
                let x = p.next_number()?;
                let x = if rel { cur.0 + x } else { x };
                b.line_to(x, cur.1);
                cur.0 = x;
            }
            'V' => {
                let y = p.next_number()?;
                let y = if rel { cur.1 + y } else { y };
                b.line_to(cur.0, y);
                cur.1 = y;
            }
            'C' => {
                let c1 = pt!();
                let c2 = pt!();
                let q = pt!();
                let (c1, c2, q) = (abs_pt!(c1), abs_pt!(c2), abs_pt!(q));
                b.cubic_to(c1.0, c1.1, c2.0, c2.1, q.0, q.1);
                last_cubic_ctrl = Some(c2);
                cur = q;
            }
            'S' => {
                let c2 = pt!();
                let q = pt!();
                let (c2, q) = (abs_pt!(c2), abs_pt!(q));
                // 反射上一个三次控制点
                let c1 = match last_cubic_ctrl {
                    Some(pc) => (2.0 * cur.0 - pc.0, 2.0 * cur.1 - pc.1),
                    None => cur,
                };
                b.cubic_to(c1.0, c1.1, c2.0, c2.1, q.0, q.1);
                last_cubic_ctrl = Some(c2);
                cur = q;
            }
            'Q' => {
                let c = pt!();
                let q = pt!();
                let (c, q) = (abs_pt!(c), abs_pt!(q));
                b.quad_to(c.0, c.1, q.0, q.1);
                last_quad_ctrl = Some(c);
                cur = q;
            }
            'T' => {
                let q = pt!();
                let q = abs_pt!(q);
                let c = match last_quad_ctrl {
                    Some(pc) => (2.0 * cur.0 - pc.0, 2.0 * cur.1 - pc.1),
                    None => cur,
                };
                b.quad_to(c.0, c.1, q.0, q.1);
                last_quad_ctrl = Some(c);
                cur = q;
            }
            'A' => {
                let rx = p.next_number()?;
                let ry = p.next_number()?;
                let rot = p.next_number()?;
                let la = p.next_flag()?; // large-arc-flag（逐字符解析）
                let sf = p.next_flag()?; // sweep-flag（逐字符解析）
                let q = pt!();
                let q = abs_pt!(q);
                let segs = arc_to_cubics(cur, rx, ry, rot, la != 0.0, sf != 0.0, q);
                for [c1, c2, to] in segs {
                    b.cubic_to(c1[0], c1[1], c2[0], c2[1], to[0], to[1]);
                }
                cur = q;
            }
            'Z' => {
                b.close();
                cur = start;
            }
            _ => return None,
        }

        // 隐式重复标记：M 后跟多组坐标时后续组按 L 处理（大小写跟随原 M）；
        // 非曲线命令要清掉平滑反射上下文（S/T 只反射「紧邻」的 C/Q 控制点）
        prev_cmd = if cmd_c == 'M' {
            Some(if rel { 'l' } else { 'L' })
        } else {
            Some(effective)
        };
        match cmd_c {
            'C' | 'S' | 'Q' | 'T' => {}
            _ => {
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
        }
    }
    Some(())
}

/// SVG 椭圆弧端点参数化 → 三次贝塞尔段（SVG 规范附录 A 的标准算法）。
/// 每段弧角不超过 90°，控制点按圆弧贝塞尔近似。
#[allow(clippy::too_many_arguments)]
fn arc_to_cubics(
    p0: (f32, f32),
    mut rx: f32,
    mut ry: f32,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    p1: (f32, f32),
) -> Vec<[[f32; 2]; 3]> {
    if rx.abs() < 1e-9 || ry.abs() < 1e-9 || (p0.0 - p1.0).abs() < 1e-9 && (p0.1 - p1.1).abs() < 1e-9
    {
        return vec![[[p0.0, p0.1], [p1.0, p1.1], [p1.0, p1.1]]];
    }
    rx = rx.abs();
    ry = ry.abs();
    let phi = x_rot_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();

    // 端点 → 中心坐标系
    let dx2 = (p0.0 - p1.0) / 2.0;
    let dy2 = (p0.1 - p1.1) / 2.0;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    // 半径过小时按规范放大
    let lambda = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let sign = if large_arc != sweep { 1.0 } else { -1.0 };
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let co = if den.abs() < 1e-12 {
        0.0
    } else {
        sign * ((rx * rx * ry * ry - den) / den).max(0.0).sqrt()
    };
    let cxp = co * rx * y1p / ry;
    let cyp = -co * ry * x1p / rx;
    let cx = cos_phi * cxp - sin_phi * cyp + (p0.0 + p1.0) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (p0.1 + p1.1) / 2.0;

    // 初始角与跨度角
    let ang = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let a = (dot / len).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            -a
        } else {
            a
        }
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let mut theta1 = ang(1.0, 0.0, ux, uy);
    let mut dtheta = ang(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f32::consts::TAU;
    }

    // 拆分为 ≤90° 的段
    let n = ((dtheta.abs() / (std::f32::consts::FRAC_PI_2)).ceil() as usize).max(1);
    let delta = dtheta / n as f32;
    let t = (4.0 / 3.0) * (delta / 4.0).tan();
    let mut out = Vec::with_capacity(n);
    let inv = |x: f32, y: f32| -> (f32, f32) {
        (
            cx + rx * (cos_phi * x - sin_phi * y),
            cy + ry * (sin_phi * x + cos_phi * y),
        )
    };
    let mut th = theta1;
    let _ = &mut theta1;
    for _ in 0..n {
        let th2 = th + delta;
        // 单位圆上的端点与切向控制点
        let (c1, c2, to) = {
            let e1 = (th.cos(), th.sin());
            let e2 = (th2.cos(), th2.sin());
            let c1u = (e1.0 - t * e1.1, e1.1 + t * e1.0);
            let c2u = (e2.0 + t * e2.1, e2.1 - t * e2.0);
            (inv(c1u.0, c1u.1), inv(c2u.0, c2u.1), inv(e2.0, e2.1))
        };
        out.push([
            [c1.0, c1.1],
            [c2.0, c2.1],
            [to.0, to.1],
        ]);
        th = th2;
    }
    out
}

/* ═════════════════ 光栅化与缓存 ═════════════════ */

/// 已解析图标的缓存（解析每图标只做一次）
static PARSED: OnceLock<HashMap<&'static str, Option<ParsedIcon>>> = OnceLock::new();

/// 解析全部图标（一次性；解析失败的记 None，运行时回退 FALLBACK）
fn parsed_map() -> &'static HashMap<&'static str, Option<ParsedIcon>> {
    PARSED.get_or_init(|| {
        ICONS
            .iter()
            .map(|(name, _)| (*name, parse_icon_svg(svg_for(name))))
            .collect()
    })
}

/// 纹理缓存键：(图标, 物理像素, 颜色)。主题 / 强调色 / 悬停态变化会自动
/// 产生新键；条目超限时整体清空（主题切换一次性风暴，代价可忽略）。
#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct CacheKey {
    icon: &'static str,
    phys: u32,
    color: [u8; 3],
}

static TEX_CACHE: OnceLock<Mutex<HashMap<CacheKey, Handle>>> = OnceLock::new();
const TEX_CACHE_CAP: usize = 512;

/// 2× 超采样光栅化：24 单位视口 → phys 物理像素，返回直通 alpha RGBA。
fn rasterize(icon: &ParsedIcon, phys: u32, color: [u8; 3]) -> Option<Vec<u8>> {
    if phys == 0 {
        return None;
    }
    let s = phys as f32 / 24.0;
    let mut pm = Pixmap::new(phys, phys)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], 255);
    paint.anti_alias = true;
    if icon.filled {
        pm.fill_path(
            &icon.path,
            &paint,
            FillRule::Winding,
            Transform::from_scale(s, s),
            None,
        );
    } else {
        let stroke = Stroke {
            width: 2.0 * s,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        // tiny-skia 的 stroke() 不带变换参数：先把路径缩放到设备坐标再描边
        let scaled = icon.path.clone().transform(Transform::from_scale(s, s))?;
        let stroked = scaled.stroke(&stroke, 1.0)?;
        pm.fill_path(&stroked, &paint, FillRule::Winding, Transform::identity(), None);
    }
    // tiny-skia 产出预乘 alpha，iced 的 Handle 需要直通 alpha → 反预乘
    let data = pm.data();
    let mut out = Vec::with_capacity(data.len());
    let (pxs, _rest) = data.as_chunks::<4>();
    for px in pxs {
        let a = px[3] as u16;
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            for c in &px[..3] {
                // 反预乘（四舍五入）；checked_div 仅为满足 lint，此处 a 必 > 0
                let v = ((*c as u16) * 255 + a / 2).checked_div(a).unwrap_or(255);
                out.push(v.min(255) as u8);
            }
            out.push(px[3]);
        }
    }
    Some(out)
}

/// 渲染一个 lucide 图标。
///
/// * `name`  —— 见 [`ICONS`] 的图标名（即 lucide 图标名）
/// * `size`  —— 显示尺寸（逻辑 px，正方形）；原字形多大就传多大
/// * `color` —— 描边 / 填充色，随主题 / 状态即时生效
pub fn icon<'a>(name: &'static str, size: f32, color: Color) -> Element<'a, Message> {
    // 2× 超采样：GPU 线性缩放回逻辑尺寸，1x~2.5x DPI 下均清晰
    let phys = ((size * 2.0).round() as u32).max(4);
    let rgb = [
        (color.r * 255.0).round().clamp(0.0, 255.0) as u8,
        (color.g * 255.0).round().clamp(0.0, 255.0) as u8,
        (color.b * 255.0).round().clamp(0.0, 255.0) as u8,
    ];
    let key = CacheKey {
        icon: if ICONS.iter().any(|(n, _)| *n == name) {
            name
        } else {
            "help-circle" // 未知名回退，保证键名命中缓存
        },
        phys,
        color: rgb,
    };
    let cache = TEX_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = cache.lock().unwrap_or_else(|p| p.into_inner());
    if map.len() >= TEX_CACHE_CAP {
        map.clear();
    }
    let handle = if let Some(h) = map.get(&key) {
        h.clone()
    } else {
        let parsed = parsed_map()
            .get(&key.icon)
            .and_then(|o| o.as_ref())
            .or_else(|| parsed_map().get("help-circle").and_then(|o| o.as_ref()));
        let h = match parsed.and_then(|p| rasterize(p, key.phys, key.color)) {
            Some(bytes) => Handle::from_rgba(key.phys, key.phys, bytes),
            None => Handle::from_rgba(1, 1, vec![0, 0, 0, 0]), // 兜底空白，不崩溃
        };
        map.insert(key, h.clone());
        h
    };
    drop(map);
    Image::new(handle)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .filter_method(FilterMethod::Linear) // 2× 纹理 → 逻辑尺寸的双线性缩放
        .into()
}

/* ═════════════════ 测试 ═════════════════ */

#[cfg(test)]
mod tests {
    use super::*;

    /// 全部内置图标必须能解析出几何路径（dot 之外都是描边）
    #[test]
    fn all_builtin_icons_parse() {
        for (name, _) in ICONS {
            let parsed = parse_icon_svg(svg_for(name));
            assert!(
                parsed.is_some(),
                "图标 {name} 解析失败——SVG 用到了解析子集之外的语法"
            );
            assert_eq!(parsed.unwrap().filled, *name == "dot");
        }
    }

    /// 未知名回退到 help-circle，不 panic
    #[test]
    fn unknown_name_falls_back() {
        assert_eq!(svg_for("__nope__"), FALLBACK);
        assert!(parse_icon_svg(svg_for("__nope__")).is_some());
    }

    /// 光栅化产物必须是合法 RGBA（直通 alpha：任意通道 ≤ alpha）
    #[test]
    fn rasterize_produces_straight_alpha() {
        let parsed = parse_icon_svg(svg_for("home")).unwrap();
        let bytes = rasterize(&parsed, 48, [255, 0, 0]).expect("光栅化失败");
        assert_eq!(bytes.len(), 48 * 48 * 4);
        let opaque = bytes.as_chunks::<4>().0.iter().filter(|px| px[3] == 255).count();
        assert!(opaque > 30, "home 图标应有可见实心笔迹，实际全不透明像素 {opaque}");
        for px in bytes.as_chunks::<4>().0 {
            // 直通 alpha 的不变量：透明像素全零（实心通道不受 alpha 钳制，
            // 如半透明红色 (255,0,0,128) 的 R > A 是合法的）
            if px[3] == 0 {
                assert!(px[0] == 0 && px[1] == 0 && px[2] == 0);
            }
        }
    }

    /// 生成对比检视图：全部图标在亮 / 暗两色底上各排一版。
    /// 产物写到 target/icon-contact-sheet.png，人工目检用（不参与断言）。
    #[test]
    fn generate_contact_sheet_for_manual_review() {
        let names: Vec<&str> = ICONS.iter().map(|(n, _)| *n).collect();
        let cell = 40usize;
        let cols = 8;
        let rows = names.len().div_ceil(cols);
        for (label, bg, fg) in [
            ("light", [255u8, 255, 255, 255], [31u8, 41, 55, 255]),
            ("dark", [17u8, 24, 39, 255], [229u8, 231, 235, 255]),
        ] {
            let mut img = image::RgbaImage::from_pixel(
                (cols * cell) as u32,
                (rows * cell) as u32,
                image::Rgba(bg),
            );
            for (idx, name) in names.iter().enumerate() {
                let Some(parsed) = parse_icon_svg(svg_for(name)) else { continue };
                let rgb = [fg[0], fg[1], fg[2]];
                let Some(bytes) = rasterize(&parsed, 32, rgb) else { continue };
                let ox = (idx % cols) * cell + (cell - 32) / 2;
                let oy = (idx / cols) * cell + (cell - 32) / 2;
                for y in 0..32 {
                    for x in 0..32 {
                        let src = (y * 32 + x) * 4;
                        let a = bytes[src + 3] as u32;
                        // 简单 alpha 合成到背景上
                        let px = img.get_pixel_mut((ox + x) as u32, (oy + y) as u32);
                        for c in 0..3 {
                            px.0[c] = ((bytes[src + c] as u32 * a
                                + px.0[c] as u32 * (255 - a))
                                / 255) as u8;
                        }
                    }
                }
            }
            let out = format!(
                "{}\\icon-contact-sheet-{label}.png",
                std::env::var("CARGO_TARGET_TMPDIR").unwrap_or_else(|_| "target".into())
            );
            img.save(&out).expect("检视图应可写出");
            println!("检视图: {}", std::fs::canonicalize(&out).unwrap().display());
        }
    }
}