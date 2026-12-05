//! Winc P0 M7 — 真实 winc-syntax DFA 高亮样例。
//! 本文件由 include_str! 编进 libwinc_ohos.so，逐行走 dfa::highlight。

use std::collections::HashMap;

/// 帧统计：跨行块注释验证 LineState 逐行传递。
/// 覆盖 Keyword/Builtin/Type/String/Number/Function/Comment 等类别。
pub struct FrameStats {
    pub frames: u64,
    pub avg_ms: f32,
    dropped: bool,
}

impl FrameStats {
    pub fn new() -> Self {
        Self { frames: 0, avg_ms: 0.0, dropped: false }
    }

    pub fn record(&mut self, ms: f32) {
        self.frames += 1;
        self.avg_ms += (ms - self.avg_ms) / self.frames as f32;
    }
}

const GREETING: &str = "hello, 鸿蒙 PC";
static LANGS: usize = 78;

fn main() {
    let mut stats = FrameStats::new();
    let mut cache: HashMap<u32, String> = HashMap::new();
    cache.insert(0xC678DD, "keyword".to_string());
    for i in 0..120 {
        stats.record(16.7 + (i % 7) as f32 * 0.3);
    }
    println!("{GREETING} langs={LANGS} frames={}", stats.frames);
    assert!(!stats.dropped, "no frame dropped");
}
