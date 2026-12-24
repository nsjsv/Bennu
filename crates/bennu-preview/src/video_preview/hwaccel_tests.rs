use super::*;

/// 这台机器探出来用什么解、要多久（`cargo test this_machine_decodes -- --ignored --nocapture`）。
#[test]
#[ignore = "看真机器时手动跑"]
fn this_machine_decodes_with() {
    println!("画屏幕的卡：{:?}", VideoCard::painting_the_screen());
    let started = Instant::now();
    println!("{:?}，探了 {:?}", detect(), started.elapsed());
}
