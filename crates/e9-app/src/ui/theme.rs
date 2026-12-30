//! 统一视觉主题令牌：Orca 风格的「暖纸 / 浅石」克制极简色板。
//!
//! 设计原则：
//! - 壳层（顶栏、侧边栏、底栏）采用低对比暖石灰 `#F6F6F4`，内容画布采用 `#FAFAFA / #FFFFFF`；
//! - 分隔线全部使用 `1px` 暖灰细线 `#E7E6E2`，弱化卡片边框存在感；
//! - 文字使用深炭黑 `#1F1F1D` 与暖灰 `#6B6A66 / #8E8C86`，柔和耐看；
//! - 语义色（绿/琥珀/红/石板灰）高度克制，仅以低饱和浅底或 6px 状态点表达，绝不喧宾夺主。

/// 壳层背景（顶栏 / 侧边栏 / 底部状态栏）。
pub const SHELL_BG: u32 = 0xf6f6f4;
/// 主画布暖纸底色。
pub const CANVAS_BG: u32 = 0xfafaf8;
/// 纯净卡片/工作区白底。
pub const SURFACE_WHITE: u32 = 0xffffff;
/// 轻度灰底（次级区块、输入框、静默徽标）。
pub const SUB_SURFACE: u32 = 0xf0efec;
/// 选中态/激活态微暖灰底（页签、列表选中行）。
pub const ACTIVE_SURFACE: u32 = 0xe8e7e3;

/// 极细暖灰分隔线。
pub const BORDER_SUBTLE: u32 = 0xe7e6e2;
/// 悬停/强调边框。
pub const BORDER_STRONG: u32 = 0xd4d2cc;

/// 主文字（深炭墨）。
pub const TEXT_PRIMARY: u32 = 0x1f1f1d;
/// 次级文字（暖深灰）。
pub const TEXT_SECONDARY: u32 = 0x575652;
/// 弱化文字（元数据/说明）。
pub const TEXT_MUTED: u32 = 0x8a8882;

/// 克制在线绿（鼠尾草绿）。
pub const SAGE_DOT: u32 = 0x2f855a;
pub const SAGE_DARK: u32 = 0x22543d;
pub const SAGE_SOFT: u32 = 0xf2f7f4;
pub const SAGE_BORDER: u32 = 0xc9dfd1;

/// 克制警示琥珀（赭石暖黄）。
pub const OCHRE_DOT: u32 = 0xb7791f;
pub const OCHRE_DARK: u32 = 0x7c4a12;
pub const OCHRE_SOFT: u32 = 0xfdf9f0;
pub const OCHRE_BORDER: u32 = 0xe8d7b0;

/// 克制危险红（暗绯红）。
pub const CRIMSON_DOT: u32 = 0xb91c1c;
pub const CRIMSON_DARK: u32 = 0x7f1d1d;
pub const CRIMSON_SOFT: u32 = 0xfdf4f4;
pub const CRIMSON_BORDER: u32 = 0xe8c4c4;

/// 克制中性强调（深石板灰，替代高饱和蓝紫）。
pub const SLATE_DOT: u32 = 0x52525b;
pub const SLATE_DARK: u32 = 0x3f3f46;
pub const SLATE_SOFT: u32 = 0xf2f2f0;
pub const SLATE_BORDER: u32 = 0xdad9d4;
