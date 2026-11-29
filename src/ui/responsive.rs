//! 响应式档位：窗口逻辑宽 → 内容宽 → 布局档位 的**唯一事实源**。
//!
//! 页面只读档位（`LayoutTier`），不再各自用魔法数估算断点；所有判定都是
//! 纯函数，可 headless 单测。
//!
//! 口径说明：iced 的 `resize_events` 已经把物理像素折算成**逻辑像素**
//! （系统缩放 / DPI 已包含在内），所以这里一律基于逻辑宽判定，**绝不**
//! 再乘一次 scale factor。断点基于「内容区宽」而不是窗口宽 —— 用**展开
//! 口径**（侧栏按展开算）判定档位：折叠是 Compact 档的结果之一，不能反
//! 过来参与档位判定，否则折叠让内容变宽、档位跳回 Cozy，Compact 的
//! 状态栏精简 / 间距收缩 / 字号缩放将永不触发。

use crate::theme::{BODY_GAP, BODY_PAD, NAV_PAD_X, NAV_W, NAV_W_COLLAPSED};

/// 布局档位。每档明确四类变化：侧栏折叠、状态栏显示项、间距、字号缩放。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutTier {
    /// 内容宽 < 520：侧栏自动折叠、状态栏隐藏低优先级项、6px 间距、
    /// 字号 ×0.94、首页单列 + 紧凑拖放区。
    Compact,
    /// 520 ≤ 内容宽 < 740：完整状态栏、正常间距、首页单列。
    Cozy,
    /// ≥ 740：双列首页 + 全部元素（原 900 设计基准）。
    Roomy,
}

/// 首页双列断点（参考原 CSS `--content-w < 740px` 时退化单列）。
pub const GRID_BREAKPOINT: f32 = 740.0;
/// Compact 上限：低于此内容宽启用最紧凑档。
pub const COMPACT_BREAKPOINT: f32 = 520.0;

/// 内容区逻辑宽（唯一口径）：
///
/// `窗口宽 − 侧栏外宽（NAV_W/COLLAPSED + 2×NAV_PAD_X）− 外壳左右 padding
/// （2×BODY_PAD）− 侧栏与内容间 gap（BODY_GAP）`。
///
/// 旧代码各处估算值（257/105/40 …）与本口径相差 5~10px，导致同一窗口
/// 宽度下不同模块的断点切换时机不一致 —— 所有估算一律收敛到这里。
pub fn content_width(win_w: f32, nav_collapsed: bool) -> f32 {
    let nav = if nav_collapsed { NAV_W_COLLAPSED } else { NAV_W } + 2.0 * NAV_PAD_X;
    (win_w - nav - 2.0 * BODY_PAD - BODY_GAP).max(0.0)
}

/// 证件照空状态拖放框宽度：默认保持原设计 460，窄内容区才按可用宽收缩。
///
/// 页面内容列左右各有 24px 内边距，故从内容宽里扣 48；返回的是**可见虚线框**
/// 的宽度，按钮也必须用同值 Fixed，否则 Button 会从 Fill 子节点继承
/// `width = Fill`，导致框贴左、按钮却铺满整列。
pub fn idphoto_drop_width(win_w: f32, nav_collapsed: bool) -> f32 {
    460.0f32.min((content_width(win_w, nav_collapsed) - 48.0).max(0.0))
}

/// 按内容区宽判定档位。
pub fn tier(content_w: f32) -> LayoutTier {
    if content_w < COMPACT_BREAKPOINT {
        LayoutTier::Compact
    } else if content_w < GRID_BREAKPOINT {
        LayoutTier::Cozy
    } else {
        LayoutTier::Roomy
    }
}

/// 字号缩放系数：Compact 下整体略缩文字；**不缩图标几何尺寸**，
/// 保持图标栅格清晰与点击区不变。
pub fn type_scale(t: LayoutTier) -> f32 {
    match t {
        LayoutTier::Compact => 0.94,
        LayoutTier::Cozy | LayoutTier::Roomy => 1.0,
    }
}

/// 浮层卡片宽（消息中心 / 打赏 / 更新）：不超过首选宽，也不超出窗口可用宽。
///
/// 可用宽 = 窗口宽 − 外壳左右留白（2×BODY_PAD）− 停靠边距 12；
/// 下限 160 只是防止极端开发窗口把卡片压成 0，正常 min 1024 不触发。
pub fn overlay_width(win_w: f32, preferred: f32) -> f32 {
    let available = (win_w - 2.0 * BODY_PAD - 12.0).max(0.0);
    preferred.min(available).max(160.0)
}

/// 浮层卡片可用最大高：扣自绘标题栏 32、外壳上下留白、停靠上 / 下边距。
/// 内容超出时由调用方套 `scrollable`，避免底部内容被窗口边缘切断。
pub fn overlay_max_height(win_h: f32) -> f32 {
    (win_h - 32.0 - 2.0 * BODY_PAD - 10.0 - 12.0).max(160.0)
}

/// 极短窗口：侧栏弹性间隔 + 底部按钮 + 页脚之和会超过 body 高度，
/// 铃铛与版本信息被裁。此时去掉弹性间隔、隐藏页脚并允许侧栏滚动。
pub fn is_short_window(win_h: f32) -> bool {
    win_h < 500.0
}

/// 按档位截断长文本并补省略号。
///
/// 替代 CSS 的 `text-overflow:ellipsis`：iced 拿不到 font metrics，
/// 用字符数近似（中文 1 char ≈ 1 字宽，误差可接受）。Roomy 不截断
/// （卡片宽度足够），Cozy/Compact 逐档收紧；截断必须在 char 边界，
/// 避免把代理对切开。
pub fn ellipsize(s: &str, t: LayoutTier) -> String {
    let max = match t {
        LayoutTier::Roomy => usize::MAX,
        LayoutTier::Cozy => 12,
        LayoutTier::Compact => 8,
    };
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 内容宽矩阵：5 种典型窗口宽 × 侧栏展开 / 折叠。
    /// 口径：展开 = win_w − 250，折叠 = win_w − 110。
    #[test]
    fn content_width_matrix() {
        // (win_w, 折叠?, 期望)
        let cases: &[(f32, bool, f32)] = &[
            (1024.0, false, 774.0),
            (1024.0, true, 914.0),
            (1280.0, false, 1030.0),
            (1366.0, false, 1116.0),
            (1440.0, false, 1190.0),
            (1440.0, true, 1330.0),
            (1920.0, false, 1670.0),
            (1920.0, true, 1810.0),
        ];
        for &(win_w, collapsed, want) in cases {
            assert_eq!(content_width(win_w, collapsed), want, "win_w={win_w}");
        }
        // 窗口极窄时钳到 0，不允许负值
        assert_eq!(content_width(100.0, false), 0.0);
    }

    /// 拖放框宽度：常规窗口保持原设计 460，不随列拉伸；窄窗口收缩防溢出。
    #[test]
    fn idphoto_drop_width_keeps_design_width() {
        assert_eq!(idphoto_drop_width(1440.0, false), 460.0);
        assert_eq!(idphoto_drop_width(1280.0, false), 460.0);
        assert_eq!(idphoto_drop_width(740.0, true), 460.0);
        // 600 逻辑宽、侧栏折叠：内容宽 490 − 48 = 442
        assert_eq!(idphoto_drop_width(600.0, true), 442.0);
    }

    /// 档位边界：520 / 740 两侧各取一点，断言档位精确值。
    #[test]
    fn tier_matrix() {
        assert_eq!(tier(519.0), LayoutTier::Compact);
        assert_eq!(tier(520.0), LayoutTier::Cozy);
        assert_eq!(tier(739.0), LayoutTier::Cozy);
        assert_eq!(tier(740.0), LayoutTier::Roomy);
        // 典型机器的组合（对应验收矩阵）
        // 1080p @200% → 逻辑 960×540，展开内容 710 → Cozy（首页单列）
        assert_eq!(tier(content_width(960.0, false)), LayoutTier::Cozy);
        // 1080p @150% → 逻辑 1280，展开内容 1030 → Roomy（双列）
        assert_eq!(tier(content_width(1280.0, false)), LayoutTier::Roomy);
        // 1366×768 @100% → 内容 1116 → Roomy
        assert_eq!(tier(content_width(1366.0, false)), LayoutTier::Roomy);
    }

    /// 浮层边界：正常窗口取首选宽，窄窗口按可用宽收缩，极窄有下限。
    #[test]
    fn overlay_width_clamps_to_available_space() {
        assert_eq!(overlay_width(1440.0, 360.0), 360.0);
        assert_eq!(overlay_width(500.0, 360.0), 360.0);
        assert_eq!(overlay_width(320.0, 360.0), 288.0);
        assert_eq!(overlay_width(200.0, 360.0), 168.0);
        // 极端开发窗口：保底 160，不缩成 0
        assert_eq!(overlay_width(100.0, 360.0), 160.0);
        // 更新弹窗首选 440：小窗也要让位
        assert_eq!(overlay_width(400.0, 440.0), 368.0);
    }

    #[test]
    fn overlay_max_height_keeps_footer_inside_window() {
        assert_eq!(overlay_max_height(900.0), 826.0);
        assert_eq!(overlay_max_height(520.0), 446.0);
        assert_eq!(overlay_max_height(450.0), 376.0);
        // 极矮窗口有下限，避免高度归零
        assert_eq!(overlay_max_height(200.0), 160.0);
    }

    #[test]
    fn short_window_threshold() {
        assert!(!is_short_window(520.0));
        assert!(!is_short_window(500.0));
        assert!(is_short_window(499.0));
        assert!(is_short_window(450.0));
    }

    #[test]
    fn type_scale_only_shrinks_compact() {
        assert!((type_scale(LayoutTier::Compact) - 0.94).abs() < 1e-6);
        assert_eq!(type_scale(LayoutTier::Cozy), 1.0);
        assert_eq!(type_scale(LayoutTier::Roomy), 1.0);
    }

    #[test]
    fn ellipsize_cuts_on_char_boundary_with_ellipsis() {
        let s = "35×45mm · 机器校验蓝底";
        // Compact：前 8 char（"35×45mm "）+ …
        let out = ellipsize(s, LayoutTier::Compact);
        assert_eq!(out, "35×45mm …");
        // Cozy：前 12 char（"35×45mm · 机器"）+ …
        let out = ellipsize(s, LayoutTier::Cozy);
        assert_eq!(out, "35×45mm · 机器…");
        // Roomy：原样返回，不复制
        assert_eq!(ellipsize(s, LayoutTier::Roomy), s);
        // 不超长：原样返回
        assert_eq!(ellipsize("简历 / 入职 / 社保", LayoutTier::Cozy), "简历 / 入职 / 社保");
        // 空串与单字符安全
        assert_eq!(ellipsize("", LayoutTier::Compact), "");
        assert_eq!(ellipsize("a", LayoutTier::Compact), "a");
    }
}
