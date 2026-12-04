---
inclusion: always
---
# 目录结构

```
ui/src/            Vue 前端（views/ components/ stores/ i18n/ api/ styles/）
src-tauri/src/     lib.rs（Tauri 入口） core/（引擎与存储） 
fixtures/          虚构订单 OpenAPI、CSV/JSON 数据集、cURL 样例
.kiro/specs/apistein-v2/   requirements.md design.md tasks.md
docs/              方案、原型、Kiro 开发记录、试用说明
```
新增 FR 相关代码时，在 `tasks.md` 对应任务旁标注 FR 编号和通过的验证命令。
