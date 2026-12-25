//! 条目图标角上的小标：左下是剪切、复制（还没粘贴），右下是链接（图标画的是链接指向的东西）。两个角
//! 分开，同时有也不互相挡。主程序三种视图和文件选择窗口共用，缩略图和类型图标上一样。



const BADGE_AREA_RATIO: f32 = 0.42;
const BADGE_MIN_SIZE: f32 = 10.0;
const BADGE_MAX_SIZE: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryBadge {
    Cut,
    Copied,
    Link,
}

impl EntryBadge {

}

/// 角标的边长：随图标区缩放，小图标上也认得出、大图标上不喧宾夺主；不超过图标区一半，两个角上的标
/// 同时有也不互相挡（列表 18、多栏 16 的图标上最小边长会让两个叠在一起）。
pub fn entry_badge_size(icon_area_size: f32) -> f32 {
    (icon_area_size * BADGE_AREA_RATIO)
        .clamp(BADGE_MIN_SIZE, BADGE_MAX_SIZE)
        .min(icon_area_size / 2.0)
}

