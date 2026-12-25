//! 把读音库里常用区汉字（U+4E00–U+9FFF）的全部读音编成两张小表：每个字一个 u16，指向一段读音文字。
//! 直接链读音库要多几百 KB（带声调的写法、扩展区的几万个生僻字），每个程序各一份。

use std::collections::HashMap;
use std::fmt::Write;
use std::path::PathBuf;

use pinyin::ToPinyinMulti;

/// 读音库把少用的音放在前面的字：分组用第一个音，「长沙」该和「重庆」一样在 C 组。
const COMMON_READINGS: [(char, &str); 2] = [('长', "chang"), ('厦', "xia")];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // 第 0 段是空的，给没有读音的码位。
    let mut readings = String::from("\n");
    let mut starts = Vec::new();
    let mut known = HashMap::from([(String::new(), 0_u16)]);
    for character in '\u{4E00}'..='\u{9FFF}' {
        let line = readings_of(character).join(" ");
        let start = *known.entry(line).or_insert_with_key(|line| {
            let start = u16::try_from(readings.len()).expect("the readings fit 64 KB");
            readings.push_str(line);
            readings.push('\n');
            start
        });
        starts.push(start);
    }
    let mut source = format!("static READINGS: &str = {readings:?};\n");
    writeln!(
        source,
        "static READING_STARTS: [u16; {}] = {starts:?};",
        starts.len()
    )
    .expect("writing to a string cannot fail");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out.join("pinyin_readings.rs"), source).expect("OUT_DIR is writable");
}

/// 不分声调的读音，「ü」写成 `v`，「ê」写成 `e`。
fn readings_of(character: char) -> Vec<String> {
    let mut readings: Vec<String> = Vec::new();
    for reading in character.to_pinyin_multi().into_iter().flatten() {
        let reading = reading.plain().replace('ü', "v").replace('ê', "e");
        if !readings.contains(&reading) {
            readings.push(reading);
        }
    }
    if let Some((_, common)) = COMMON_READINGS.iter().find(|(of, _)| *of == character) {
        let at = readings
            .iter()
            .position(|reading| reading == common)
            .expect("the common reading is one of the character's readings");
        readings.swap(0, at);
    }
    readings
}
