//! 验证码与随机码通用生成工具类 (CodeUtil)
//!
//! 提供基于 CSPRNG 的 6 位 OTP 验证码、自定义长度数字码、混合随机码与大写无混淆恢复码生成能力。

use rand::RngExt;

use crate::common::consts::auth::OTP_CODE_LENGTH;

/// 企业级通用验证码与随机码生成工具类 (CodeUtil)
pub struct CodeUtil;

impl CodeUtil {
    /// 生成标准 6 位数字 OTP 验证码 (例如: `"049281"`, `"819204"`)
    #[must_use]
    pub fn generate_otp() -> String {
        Self::generate_numeric(OTP_CODE_LENGTH)
    }

    /// 生成指定长度 `len` 的纯数字随机验证码 (前导零自动补齐；`len == 0` 返回空串)
    #[must_use]
    pub fn generate_numeric(len: usize) -> String {
        let mut rng = rand::rng();
        (0..len).map(|_| (b'0' + rng.random_range(0..10u8)) as char).collect()
    }

    /// 生成指定长度 `len` 的字母数字混合随机串 (排除易混淆字符 0/O, 1/I/l；`len == 0` 返回空串)
    #[must_use]
    pub fn generate_alphanumeric(len: usize) -> String {
        const CHARSET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz";
        Self::sample_charset(len, CHARSET)
    }

    /// 生成指定长度 `len` 的纯大写无混淆字母数字随机串（均匀分布，供 2FA 备用恢复码使用）
    #[must_use]
    pub fn generate_upper_unambiguous(len: usize) -> String {
        const UPPER_CHARSET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
        Self::sample_charset(len, UPPER_CHARSET)
    }

    fn sample_charset(len: usize, charset: &[u8]) -> String {
        let mut rng = rand::rng();
        (0..len)
            .map(|_| charset[rng.random_range(0..charset.len())] as char)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_otp() {
        for _ in 0..100 {
            let otp = CodeUtil::generate_otp();
            assert_eq!(otp.len(), 6);
            assert!(otp.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn test_generate_numeric_custom_length() {
        assert!(CodeUtil::generate_numeric(0).is_empty());
        let code_4 = CodeUtil::generate_numeric(4);
        assert_eq!(code_4.len(), 4);
        assert!(code_4.chars().all(|c| c.is_ascii_digit()));

        let code_8 = CodeUtil::generate_numeric(8);
        assert_eq!(code_8.len(), 8);
        assert!(code_8.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn test_generate_alphanumeric_and_upper() {
        let code = CodeUtil::generate_alphanumeric(10);
        assert_eq!(code.len(), 10);
        assert!(code.chars().all(|c| c.is_ascii_alphanumeric()));

        let upper = CodeUtil::generate_upper_unambiguous(10);
        assert_eq!(upper.len(), 10);
        assert!(upper.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        assert!(!upper.contains(['0', 'O', '1', 'I', 'L']));
    }
}
