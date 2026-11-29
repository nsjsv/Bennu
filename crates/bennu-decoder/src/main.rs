//! 由主程序起，标准输入（fd 0）是和它相连的 socket。见 `bennu_decoder::serve`。

fn main() {
    let mut arguments = std::env::args().skip(1);
    match arguments.next().as_deref() {
        #[cfg(not(feature = "red-team"))]
        None => bennu_decoder::serve::run(),
        #[cfg(feature = "red-team")]
        None => bennu_decoder::red_team::serve(),
        Some("--self-test") => match arguments.next() {
            Some(probe) => bennu_decoder::self_test::run(&probe),
            None => {
                eprintln!(
                    "usage: bennu-decoder --self-test <{}>",
                    bennu_decoder::self_test::PROBES.join("|")
                );
                std::process::exit(2);
            }
        },
        Some(other) => {
            eprintln!("bennu-decoder is started by Bennu; unknown argument {other:?}");
            std::process::exit(2);
        }
    }
}
