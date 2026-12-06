use crate::Renderer;
use crate::core::renderer::{Headless, Renderer as _};
use crate::core::{
    Color, Font, Pixels, Point, Rectangle, Size, Transformation, Vector,
};
use crate::graphics::mesh::{self, Renderer as _};
use crate::graphics::{Mesh, Viewport, color};

use std::pin::pin;
use std::task::{Context, Poll, Waker};

const SIZE: u32 = 64;
const SQUARE: f32 = 8.0;

/// 一个白方块，裁剪框就是它自己（每个画布图形都带自己的裁剪框）。
fn square(at: Point) -> Mesh {
    let corners = [(0.0, 0.0), (SQUARE, 0.0), (SQUARE, SQUARE), (0.0, SQUARE)];

    Mesh::Solid {
        buffers: mesh::Indexed {
            vertices: corners
                .map(|(x, y)| mesh::SolidVertex2D {
                    position: [at.x + x, at.y + y],
                    color: color::pack(Color::WHITE),
                })
                .to_vec(),
            indices: vec![0, 1, 2, 0, 2, 3],
        },
        transformation: Transformation::IDENTITY,
        clip_bounds: Rectangle::new(at, Size::new(SQUARE, SQUARE)),
    }
}

fn draw_frame(renderer: &mut Renderer, squares: &[Point]) -> Vec<u8> {
    let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));

    renderer.reset(bounds);
    for &at in squares {
        renderer.draw_mesh(square(at));
    }

    renderer.screenshot(
        &Viewport::with_physical_size(Size::new(SIZE, SIZE), 1.0),
        Color::BLACK,
    )
}

fn is_white_at(pixels: &[u8], at: Point) -> bool {
    let center = at + Vector::new(SQUARE / 2.0, SQUARE / 2.0);
    let offset = (center.y as usize * SIZE as usize + center.x as usize) * 4;

    pixels[offset] > 127
}

/// 每个网格设自己的裁剪框，与画布一样；各后端解析多重采样的方式不同，`WGPU_BACKEND=gl`、`vulkan`
/// 各跑一次。要打开显卡，双显卡机器上枚举设备会唤醒独显，所以默认不跑，只放进核显设备节点再跑。
#[test]
#[ignore = "opens a GPU; run once per WGPU_BACKEND with -- --ignored"]
fn every_mesh_shows_where_this_frame_draws_it_and_nowhere_else() {
    let headless = pin!(<Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(16.0),
        None
    ));
    // 原生后端找显卡、建设备都当场做完，不用执行器。
    let Poll::Ready(Some(mut renderer)) =
        headless.poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("no GPU adapter for the backends in WGPU_BACKEND");
    };

    let before = [Point::new(8.0, 40.0), Point::new(40.0, 40.0)];
    let scrolled = before.map(|at| Point::new(at.x, at.y - 32.0));

    let first = draw_frame(&mut renderer, &before);
    assert!(before.iter().all(|&at| is_white_at(&first, at)));

    // 滚动后：方块在新位置，旧位置不留残影。
    let second = draw_frame(&mut renderer, &scrolled);
    assert!(scrolled.iter().all(|&at| is_white_at(&second, at)));
    assert!(before.iter().all(|&at| !is_white_at(&second, at)));
}
