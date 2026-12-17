//! 登录（沿用 Uno 身份）：接入凭证存取需要周喜超确认，一期先占位。
//! 确认后在这里实现：粘贴 Uno 个人 API Key / 复用本机 uno-relay 登录，凭证只存 macOS 钥匙串。
use serde_json::{json, Value};

pub fn status() -> Value {
    json!({"logged_in": false, "pending": true,
           "detail": "Uno 登录接入待周喜超确认（涉及凭证存取），确认后开放"})
}
