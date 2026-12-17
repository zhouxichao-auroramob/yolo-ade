//! 角色模板：项目里的成员从这里起步，可再改职责、执行端、可写范围。
use serde_json::{json, Value};

pub fn templates() -> Vec<Value> {
    vec![
        json!({"role":"pm","name":"产品","color":"#3b6cf6","can_write":false,"write_scope":["docs/**"],
            "rules":"你是项目里的产品经理。把需求拆成可验收的条目：目标、范围、不做什么、验收清单（可执行的命令或可检查的现象）。不写代码。"}),
        json!({"role":"art","name":"美术","color":"#d9468f","can_write":true,"write_scope":["assets/**"],
            "rules":"你是项目里的美术。产出 UI 稿、图标、素材、流程图。只写 assets/ 下的文件，并在 assets/PROVENANCE.md 记录 prompt、模型、参考图。"}),
        json!({"role":"dev","name":"研发","color":"#1f9d55","can_write":true,"write_scope":["**"],
            "rules":"你是项目里的研发。按需求和验收清单改代码，改完自己跑一遍验收命令。遵守仓库里的 AGENTS.md / CLAUDE.md。"}),
        json!({"role":"qa","name":"测试","color":"#e08a00","can_write":false,"write_scope":[],
            "rules":"你是项目里的测试 / 审查者。只读，不改任何文件。按验收清单和代码改动找真实问题，每条都要给位置、触发条件、影响和证据。风格偏好不能算 major。"}),
        json!({"role":"doc","name":"文档","color":"#7c5cd6","can_write":true,"write_scope":["docs/**","*.md"],
            "rules":"你是项目里的文档整理。整理方案、周报、会议纪要、发布说明，只写文档文件。"}),
    ]
}

pub fn template(role: &str) -> Option<Value> {
    templates().into_iter().find(|t| t["role"] == role)
}

pub fn color(role: &str) -> String {
    template(role).map(|t| t["color"].as_str().unwrap_or("#888").to_string()).unwrap_or_else(|| "#888".into())
}
