//! 检查更新：向 GitHub Releases API 查最新 tag，与当前编译版本比较。
//!
//! 只做「检查 + 提示」，不自动下载替换 exe（替换正在运行的 exe 需要外部脚本，
//! 且杀软容易误报）。发现新版时在设置页「关于」里点 GitHub 地址去下载。

use crate::weather::https_get;

/// 仓库主页（设置页「GitHub 地址」点击打开）
pub const REPO_URL: &str = "https://github.com/ClutchBear/workbuddy-whale-girl";
/// 当前编译版本（来自 Cargo.toml）
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// 自动检查间隔：24 小时
pub const CHECK_MS: i64 = 24 * 3600_000;

/// 查最新 Release 的 tag（去掉前导 v）；失败返回错误描述
pub fn check_latest() -> Result<String, String> {
    let body = https_get(
        "api.github.com",
        "/repos/ClutchBear/workbuddy-whale-girl/releases/latest",
    )
    .ok_or_else(|| "网络不可用".to_string())?;
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| "返回内容解析失败".to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "没找到版本号".to_string())?;
    Ok(tag.trim_start_matches('v').trim().to_string())
}

/// latest 是否比 current 新（按数字段逐段比较；解析失败返回 false）
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parse(s: &str) -> Vec<u64> {
        s.trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse::<u64>().ok())
            .collect()
    }
    let (a, b) = (parse(latest), parse(current));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn newer_compares_numeric_segments() {
        assert!(is_newer("0.4.10", "0.4.9"));
        assert!(is_newer("0.5.0", "0.4.9"));
        assert!(is_newer("1.0", "0.4.9"));
        assert!(!is_newer("0.4.9", "0.4.9"));
        assert!(!is_newer("0.4.8", "0.4.9"));
        assert!(!is_newer("garbage", "0.4.9"));
    }
}
