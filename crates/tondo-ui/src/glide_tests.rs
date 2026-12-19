//! 自己算位置的滚动的手感（[`super::Glide`]）：滚轮平滑走完一格、触控板跟手、松手滑一段、停下就不走了。

use std::time::{Duration, Instant};

use tondo::ScrollDelta;

use super::{Glide, WHEEL_STEP};

fn walk(glide: &mut Glide) -> f64 {
    let mut total = 0.0;
    for _ in 0..240 {
        total += glide.step(1.0 / 60.0);
        if !glide.moving() {
            break;
        }
    }
    total
}

#[test]
fn a_wheel_step_glides_the_whole_way() {
    let mut glide = Glide::default();
    glide.wheel(ScrollDelta::Steps(1.0), WHEEL_STEP, 1.0, Instant::now());
    let first = glide.step(1.0 / 60.0);
    assert!(first > 0.0 && first < WHEEL_STEP, "第一帧只走一截");
    let rest = walk(&mut glide);
    assert!((first + rest - WHEEL_STEP).abs() < 0.01, "走完正好一格");
}

#[test]
fn a_flick_follows_the_fingers_then_coasts() {
    let mut glide = Glide::default();
    let start = Instant::now();
    for frame in 0..4 {
        let now = start + Duration::from_millis(16 * frame);
        // 两倍缩放下 20 物理像素是 10 逻辑像素。
        glide.wheel(ScrollDelta::Pixels(20.0), WHEEL_STEP, 2.0, now);
        assert_eq!(glide.step(1.0 / 60.0), 10.0, "跟手");
    }
    glide.wheel(ScrollDelta::Released, WHEEL_STEP, 2.0, start);
    assert!(walk(&mut glide) > 10.0, "松手接着滑一段");
}

#[test]
fn stopping_drops_the_rest_of_the_way() {
    let mut glide = Glide::default();
    glide.wheel(ScrollDelta::Steps(3.0), WHEEL_STEP, 1.0, Instant::now());
    glide.step(1.0 / 60.0);
    glide.stop();
    assert!(!glide.moving());
    assert_eq!(glide.step(1.0 / 60.0), 0.0);
}
