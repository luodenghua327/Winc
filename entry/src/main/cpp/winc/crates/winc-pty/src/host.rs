//! 主程序这边：把按键和粘贴编码成写给伪终端的字节（[`input`]），启动辅助进程并收发消息
//! （[`client`]）。

pub mod client;
pub mod input;
// ohos 的进程内终端后端；`all(test, unix)` 让类 Unix 平台的 `cargo test` 也编译并运行其中的
// 单元测试（本机 Windows 不参与，行规程真值靠真机矩阵）。
#[cfg(any(target_env = "ohos", all(test, unix)))]
pub mod ohos;
